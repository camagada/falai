//! The worker process: the only place transcribe.cpp native code runs. Owns
//! the model, session and stream, and serves [`Request`]s until the parent
//! closes its stdin.
//!
//! A dedicated thread reads stdin so the parent's writes never block, and
//! the worker exits the moment the parent goes away, even if hung.

use super::protocol::{
    read_message, write_message, DeviceInfo, DeviceSelector, LoadedInfo, Request, Response,
};
use super::{CPU_ONLY_FLAG, LOG_LEVEL_ENV};
use log::{debug, error, warn, LevelFilter, Log, Metadata, Record};
use std::fs::File;
use std::io::{self, BufReader, Write};
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use transcribe_cpp::{
    Backend, BackendMask, Capabilities, DeviceType, ErrorKind, Feature, Model, ModelOptions,
    RunOptions, Session, Stream, StreamText, StreamUpdate, TimestampKind, Transcript,
};

/// Prefix on worker log lines so the parent can tell them apart from raw
/// native output (e.g. a `GGML_ASSERT` message right before an abort).
pub(super) const LOG_LINE_PREFIX: &str = "\u{1}";

/// A request as handed from the stdin reader to the main loop.
struct Incoming {
    request: Request,
    pcm: Vec<f32>,
}

pub fn run() -> i32 {
    // The worker owns the per-run engine scratch, so it needs the same glibc
    // tuning as the app (#1792). Before anything allocates.
    crate::memory::init_allocator();
    #[cfg(unix)]
    ignore_app_signals();
    #[cfg(target_os = "linux")]
    set_process_name();
    // Take the real stdout for the protocol before any native code runs, and
    // point fd 1 at stderr: ggml writes to stdout in places, and any stray
    // byte there would corrupt the protocol stream.
    let protocol_out = match take_stdout_for_protocol() {
        Ok(file) => file,
        Err(e) => {
            eprintln!("transcribe worker: failed to claim stdout: {e}");
            return 2;
        }
    };
    init_logger();

    let (requests_tx, requests) = mpsc::channel();
    if let Err(e) = thread::Builder::new()
        .name("transcribe-worker-in".into())
        .spawn(move || read_requests(requests_tx))
    {
        error!("Failed to start the request reader: {}", e);
        return 2;
    }

    transcribe_cpp::init_logging();
    // Registering a GPU backend runs its driver code, so this is where a
    // broken driver crashes or hangs, before the hello is answered.
    let cpu_only = std::env::args_os().any(|arg| arg == CPU_ONLY_FLAG);
    inject_fault("init", !cpu_only);
    let init = if cpu_only {
        transcribe_cpp::init_backends_with(None::<&Path>, BackendMask::CPU)
    } else {
        transcribe_cpp::init_backends_default()
    };
    // Init only fails when no compute device registered at all, which no
    // other worker could fix either: the hello reports it.
    let init_error = init
        .err()
        .map(|e| format!("Failed to initialize transcribe.cpp backends: {e}"));
    debug!(
        "transcribe.cpp allowed backends: {:#x}",
        transcribe_cpp::allowed_backends().bits()
    );

    let mut output = protocol_out;
    let mut session: Option<(LoadedSession, LoadedInfo)> = None;

    while let Ok(Incoming { request, pcm }) = requests.recv() {
        let finished_run = matches!(request, Request::Run { .. });
        let response = match request {
            Request::Hello { list_devices } => match &init_error {
                Some(message) => Response::Error(message.clone()),
                None => Response::Hello {
                    devices: list_devices.then(|| {
                        inject_fault("list", !cpu_only);
                        transcribe_cpp::devices()
                            .iter()
                            .map(DeviceInfo::from_device)
                            .collect()
                    }),
                },
            },
            Request::Load {
                path,
                backend,
                device,
                vad_path,
                para_path,
            } => {
                // Free any previous model first to avoid holding two at once.
                session = None;
                match load(
                    &path,
                    backend,
                    device,
                    vad_path.as_deref(),
                    para_path.as_deref(),
                ) {
                    Ok(loaded) => {
                        let info = loaded.1.clone();
                        session = Some(loaded);
                        Response::Loaded(info)
                    }
                    Err(e) => Response::Error(e),
                }
            }
            Request::Run { options } => match session.as_mut() {
                Some((LoadedSession::Cpp(session), info)) => {
                    if inject_fault("run", info.on_gpu) {
                        injected_backend_error()
                    } else {
                        match session.run(&pcm, &options) {
                            Ok(transcript) => Response::Transcript(transcript),
                            Err(e) => run_error(e),
                        }
                    }
                }
                Some((LoadedSession::TinyAsr(models), _info)) => {
                    match run_tinyasr(models, &pcm, &options) {
                        Ok(transcript) => Response::Transcript(transcript),
                        Err(e) => Response::Error(e),
                    }
                }
                None => not_loaded(),
            },
            Request::StreamBegin { run, stream } => match session.as_mut() {
                Some((LoadedSession::Cpp(session), info)) => match session.stream(&run, &stream) {
                    Ok(stream) => {
                        if write_message(&mut output, &Response::Ok, None).is_err() {
                            return 1;
                        }
                        let on_gpu = info.on_gpu;
                        if let Err(e) =
                            serve_stream(ActiveStream::Cpp(stream), &requests, &mut output, on_gpu)
                        {
                            error!("Protocol write failed during stream: {}", e);
                            return 1;
                        }
                        crate::memory::trim_freed_memory();
                        continue;
                    }
                    Err(e) => run_error(e),
                },
                Some((LoadedSession::TinyAsr(models), _info)) => {
                    match begin_tinyasr_stream(models, &run) {
                        Ok(stream) => {
                            if write_message(&mut output, &Response::Ok, None).is_err() {
                                return 1;
                            }
                            if let Err(e) = serve_stream(
                                ActiveStream::TinyAsr(stream),
                                &requests,
                                &mut output,
                                false,
                            ) {
                                error!("Protocol write failed during stream: {}", e);
                                return 1;
                            }
                            crate::memory::trim_freed_memory();
                            continue;
                        }
                        Err(e) => Response::Error(e),
                    }
                }
                None => not_loaded(),
            },
            Request::Feed | Request::Finalize { .. } | Request::StreamReset => {
                Response::Error("no active stream".to_string())
            }
        };
        if let Err(e) = write_message(&mut output, &response, None) {
            error!("Protocol write failed: {}", e);
            return 1;
        }
        // After the reply, so it never delays the transcript.
        if finished_run {
            drop(pcm);
            crate::memory::trim_freed_memory();
        }
    }
    // Unreachable in practice: the reader exits the process on EOF.
    0
}

/// The stdin reader. Forwards requests to the main loop, and ends the
/// process when the parent closes stdin (unload, quit, or the parent died).
/// Cancels never reach the worker: the parent kills it instead. `_exit`
/// skips C++ static destructors, so a model still alive at that point can't
/// trip ggml-metal's teardown asserts, and the OS reclaims its CPU and GPU
/// memory.
fn read_requests(requests: mpsc::Sender<Incoming>) -> ! {
    let mut input = BufReader::new(io::stdin().lock());
    loop {
        match read_message::<Request>(&mut input) {
            Ok(Some((request, pcm))) => {
                if requests.send(Incoming { request, pcm }).is_err() {
                    exit_now(1);
                }
            }
            Ok(None) => exit_now(0),
            Err(e) => {
                error!("Protocol read failed: {}", e);
                exit_now(1);
            }
        }
    }
}

fn exit_now(code: i32) -> ! {
    let _ = io::stderr().flush();
    // SAFETY: `_exit` only ends the process; nothing runs afterwards.
    unsafe { libc::_exit(code) }
}

/// Serve requests against an active stream until it is finalized or reset.
fn serve_stream(
    mut stream: ActiveStream<'_>,
    requests: &mpsc::Receiver<Incoming>,
    output: &mut impl Write,
    on_gpu: bool,
) -> io::Result<()> {
    while let Ok(Incoming { request, pcm }) = requests.recv() {
        let (response, done) = match request {
            Request::Feed => {
                if inject_fault("feed", on_gpu) {
                    write_message(output, &injected_backend_error(), None)?;
                    continue;
                }
                match &mut stream {
                    ActiveStream::Cpp(s) => match s.feed(&pcm) {
                        Ok(update) => {
                            let text = (update.committed_changed || update.tentative_changed)
                                .then(|| s.text());
                            (Response::Fed { update, text }, false)
                        }
                        Err(e) => (run_error(e), false),
                    },
                    ActiveStream::TinyAsr(s) => {
                        let (update, text) = s.feed(&pcm);
                        (Response::Fed { update, text }, false)
                    }
                }
            }
            Request::Finalize { want_language } => {
                if inject_fault("finalize", on_gpu) {
                    write_message(output, &injected_backend_error(), None)?;
                    break;
                }
                match &mut stream {
                    ActiveStream::Cpp(s) => match s.finalize() {
                        Ok(update) => {
                            let language = if want_language {
                                s.snapshot().language
                            } else {
                                None
                            };
                            let text = s.text();
                            (
                                Response::Finalized {
                                    update,
                                    text,
                                    language,
                                },
                                true,
                            )
                        }
                        // Finalize ends the stream even when it fails.
                        Err(e) => (run_error(e), true),
                    },
                    ActiveStream::TinyAsr(s) => {
                        let (update, text, language) = s.finalize(want_language);
                        (
                            Response::Finalized {
                                update,
                                text,
                                language,
                            },
                            true,
                        )
                    }
                }
            }
            Request::StreamReset => {
                if let ActiveStream::Cpp(s) = &mut stream {
                    s.reset();
                }
                (Response::Ok, true)
            }
            _ => (
                Response::Error("a stream is active; finalize or reset it first".to_string()),
                false,
            ),
        };
        write_message(output, &response, None)?;
        if done {
            break;
        }
    }
    Ok(())
}

fn not_loaded() -> Response {
    Response::Error("no model loaded".to_string())
}

/// A failed run, feed or finalize. A backend error (a lost GPU device, a
/// failed graph compute) can leave this process's backend unusable for
/// every later run, so it gets its own response and the parent replaces
/// the worker.
fn run_error(e: transcribe_cpp::Error) -> Response {
    if e.kind() == ErrorKind::Backend {
        Response::BackendError(e.to_string())
    } else {
        Response::Error(e.to_string())
    }
}

fn injected_backend_error() -> Response {
    Response::BackendError("injected backend error".to_string())
}

enum LoadedSession {
    Cpp(Session),
    TinyAsr(tinyasr::Models),
}

enum ActiveStream<'a> {
    Cpp(Stream<'a>),
    TinyAsr(TinyAsrStream<'a>),
}

struct TinyAsrStream<'a> {
    session: tinyasr::Session<'a>,
    language: String,
    committed: Vec<tinyasr::Word>,
    tentative: Vec<tinyasr::Word>,
    revision: i32,
    input_received_ms: i64,
}

impl<'a> TinyAsrStream<'a> {
    fn snapshot_parts(&self) -> (String, String, String) {
        let committed_text = format_tinyasr_words(self.committed.iter());
        let full_text = format_tinyasr_words(self.committed.iter().chain(self.tentative.iter()));
        let tentative_text = full_text
            .strip_prefix(&committed_text)
            .map(str::to_string)
            .unwrap_or_else(|| format_tinyasr_words(self.tentative.iter()));
        (full_text, committed_text, tentative_text)
    }

    fn apply_events(&mut self, events: Vec<tinyasr::Event>) {
        for event in events {
            match event {
                tinyasr::Event::Commit(words) => {
                    self.committed.extend(words);
                    self.tentative.clear();
                }
                tinyasr::Event::Replace(words) => {
                    self.committed = words;
                    self.tentative.clear();
                }
                tinyasr::Event::Partial { open, tail } => {
                    self.tentative = open;
                    self.tentative.extend(tail);
                }
                tinyasr::Event::Eou { .. } => {}
            }
        }
    }

    fn feed(&mut self, pcm: &[f32]) -> (StreamUpdate, Option<StreamText>) {
        self.input_received_ms += (pcm.len() as i64 * 1000) / tinyasr::SAMPLE_RATE as i64;
        let (_, prev_committed, prev_tentative) = self.snapshot_parts();
        let events = self.session.push(pcm);
        self.apply_events(events);
        let (full, committed, tentative) = self.snapshot_parts();
        let committed_changed = committed != prev_committed;
        let tentative_changed = tentative != prev_tentative;
        let result_changed = committed_changed || tentative_changed;
        if result_changed {
            self.revision += 1;
        }
        let update = StreamUpdate {
            result_changed,
            is_final: false,
            revision: self.revision,
            input_received_ms: self.input_received_ms,
            audio_committed_ms: self.input_received_ms,
            buffered_ms: 0,
            committed_changed,
            tentative_changed,
        };
        let text = result_changed.then_some(StreamText {
            full,
            committed,
            tentative,
        });
        (update, text)
    }

    fn finalize(&mut self, want_language: bool) -> (StreamUpdate, StreamText, Option<String>) {
        let (_, prev_committed, prev_tentative) = self.snapshot_parts();
        let events = self.session.finish();
        self.apply_events(events);
        self.tentative.clear();
        let (full, committed, tentative) = self.snapshot_parts();
        let committed_changed = committed != prev_committed;
        let tentative_changed = tentative != prev_tentative;
        let result_changed = committed_changed || tentative_changed;
        if result_changed {
            self.revision += 1;
        }
        let update = StreamUpdate {
            result_changed,
            is_final: true,
            revision: self.revision,
            input_received_ms: self.input_received_ms,
            audio_committed_ms: self.input_received_ms,
            buffered_ms: 0,
            committed_changed,
            tentative_changed,
        };
        let text = StreamText {
            full,
            committed,
            tentative,
        };
        let language = want_language.then(|| self.language.clone());
        (update, text, language)
    }
}

pub(crate) fn is_tinyasr_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tzf"))
}

pub(crate) fn format_tinyasr_words<'a>(
    words: impl IntoIterator<Item = &'a tinyasr::Word>,
) -> String {
    let mut out = String::new();
    for w in words {
        if w.text.is_empty() {
            continue;
        }
        if !out.is_empty()
            && !w.join
            && !out.ends_with(['\n', ' ', '\t'])
            && !w.text.starts_with(['\n', ' ', '\t'])
        {
            out.push(' ');
        }
        out.push_str(&w.text);
    }
    out
}

fn resolve_tinyasr_language(
    models: &tinyasr::Models,
    requested: Option<&str>,
) -> Result<String, String> {
    let langs = models.langs();
    if let Some(raw) = requested {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto") {
            if let Some(matched) = langs.iter().copied().find(|code| {
                let norm = |s: &str| s.to_ascii_lowercase().replace('_', "-");
                let a = norm(code);
                let b = norm(trimmed);
                a == b
                    || a.split('-').next() == Some(b.as_str())
                    || (b == "nb" && a.split('-').next() == Some("no"))
                    || (b == "fil" && a.split('-').next() == Some("tl"))
            }) {
                return Ok(matched.to_string());
            }
            return Ok(trimmed.to_string());
        }
    }
    if let [only] = langs.as_slice() {
        return Ok((*only).to_string());
    }
    Err(format!(
        "tinyasr model requires an explicit language (supported: {})",
        langs.join(", ")
    ))
}

fn run_tinyasr(
    models: &tinyasr::Models,
    pcm: &[f32],
    options: &RunOptions,
) -> Result<Transcript, String> {
    let lang = resolve_tinyasr_language(models, options.language.as_deref())?;
    let mut transcription = tinyasr::Transcription::new(models, &lang, tinyasr::DEFAULT_BEAM)?;
    let phrase_refs: Vec<&str> = options
        .vocabulary
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if !phrase_refs.is_empty() {
        transcription.set_context_phrases(&phrase_refs, tinyasr::DEFAULT_CONTEXT_SCORE);
    }
    transcription.push(pcm);
    transcription.finish();
    let words: Vec<tinyasr::Word> = transcription.flatten().collect();
    let text = format_tinyasr_words(words.iter());
    Ok(Transcript {
        text: text.clone(),
        raw_text: text,
        language: Some(lang),
        ..Default::default()
    })
}

fn begin_tinyasr_stream<'a>(
    models: &'a tinyasr::Models,
    options: &RunOptions,
) -> Result<TinyAsrStream<'a>, String> {
    let lang = resolve_tinyasr_language(models, options.language.as_deref())?;
    let mut session = tinyasr::Session::new(models, &lang, tinyasr::Options::default())?;
    let phrase_refs: Vec<&str> = options
        .vocabulary
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if !phrase_refs.is_empty() {
        session.set_context_phrases(&phrase_refs, tinyasr::DEFAULT_CONTEXT_SCORE);
    }
    Ok(TinyAsrStream {
        session,
        language: lang,
        committed: Vec::new(),
        tentative: Vec::new(),
        revision: 0,
        input_received_ms: 0,
    })
}

fn load_tinyasr(
    path: &Path,
    vad_path: Option<&Path>,
    para_path: Option<&Path>,
) -> Result<(LoadedSession, LoadedInfo), String> {
    let vad = vad_path
        .ok_or_else(|| "tinyasr requires silero_vad.onnx (no VAD path provided)".to_string())?;
    if !vad.exists() {
        return Err(format!(
            "tinyasr requires silero_vad.onnx at '{}' (not found)",
            vad.display()
        ));
    }
    let mut models = tinyasr::Models::load_file(path, vad)
        .map_err(|e| format!("Failed to load tinyasr model: {e}"))?;
    if let Some(para) = para_path.filter(|p| p.exists()) {
        if let Err(e) = models.set_para_file(Some(para)) {
            warn!("Failed to load tinypar model '{}': {}", para.display(), e);
        }
    }
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 4);
    models.set_threads(threads);

    let languages: Vec<String> = models.langs().into_iter().map(str::to_string).collect();
    let info = LoadedInfo {
        arch: "tinyasr".to_string(),
        variant: "int4".to_string(),
        on_gpu: false,
        backend: "cpu".to_string(),
        device: "CPU".to_string(),
        device_uuid: None,
        capabilities: Capabilities {
            native_sample_rate: tinyasr::SAMPLE_RATE as i32,
            languages,
            translate_target_languages: Vec::new(),
            max_timestamp_kind: TimestampKind::Word,
            supports_language_detect: false,
            supports_translate: false,
            supports_streaming: true,
            supports_spec_decode: false,
            max_audio_ms: 0,
        },
        supports_initial_prompt: false,
        supports_long_form: true,
        supports_vocabulary: true,
    };
    Ok((LoadedSession::TinyAsr(models), info))
}

fn load(
    path: &Path,
    backend: Backend,
    selector: DeviceSelector,
    vad_path: Option<&Path>,
    para_path: Option<&Path>,
) -> Result<(LoadedSession, LoadedInfo), String> {
    if is_tinyasr_path(path) {
        return load_tinyasr(path, vad_path, para_path);
    }
    let device = match selector {
        DeviceSelector::Auto => None,
        DeviceSelector::Key(key) => {
            let found = transcribe_cpp::devices().into_iter().find(|d| {
                let info = DeviceInfo::from_device(d);
                info.is_gpu() && info.key == key
            });
            if found.is_none() {
                warn!(
                    "Stored transcribe GPU device '{}' is no longer available; using automatic device selection",
                    key
                );
            }
            found
        }
        DeviceSelector::Index(index) => {
            let device = transcribe_cpp::devices()
                .into_iter()
                .find(|d| d.index == Some(index))
                .ok_or_else(|| {
                    format!("No compute device with index {index} (see --list-devices)")
                })?;
            if matches!(device.device_type, DeviceType::Accel | DeviceType::Unknown) {
                return Err(format!(
                    "Device index {index} ({}) cannot host a model",
                    device.kind
                ));
            }
            Some(device)
        }
    };

    inject_fault("load", backend != Backend::Cpu);
    let model = Model::load_with(
        path,
        &ModelOptions {
            backend,
            device,
            ..Default::default()
        },
    )
    .map_err(|e| format!("Failed to load model: {e}"))?;
    let session = model
        .session()
        .map_err(|e| format!("Failed to create session: {e}"))?;
    let bound = model.device().ok().map(|d| DeviceInfo::from_device(&d));
    let backend_name = model.backend();
    let info = LoadedInfo {
        arch: model.arch(),
        variant: model.variant(),
        on_gpu: match &bound {
            Some(device) => device.is_gpu(),
            None => !backend_name.is_empty() && !backend_name.eq_ignore_ascii_case("cpu"),
        },
        backend: backend_name,
        device: bound
            .as_ref()
            .map(|d| d.label().to_string())
            .unwrap_or_else(|| "unknown".to_string()),
        device_uuid: bound.as_ref().and_then(|d| d.device_uuid.clone()),
        capabilities: model
            .capabilities()
            .map_err(|e| format!("Failed to read model capabilities: {e}"))?,
        supports_initial_prompt: model.supports(Feature::InitialPrompt),
        supports_long_form: model.supports(Feature::LongForm),
        supports_vocabulary: model.supports(Feature::Vocabulary),
    };
    Ok((LoadedSession::Cpp(session), info))
}

/// Debug-build fault injection for exercising crash/hang recovery:
/// `HANDY_WORKER_FAULT=<abort|segv|hang|backend>@<init|list|load|run|feed|finalize>`
/// (`abort` is what `GGML_ASSERT` ends in, `segv` a real invalid memory write,
/// `backend` a backend error such as a lost device, which returns true so the
/// caller answers with it; only at `run`, `feed` and `finalize`)
/// (`init` is backend registration, before the hello). With `HANDY_WORKER_FAULT_ONCE=<marker
/// path>` it fires only in the first worker to reach that stage (the marker
/// file records that it fired). With `HANDY_WORKER_FAULT_GPU_ONLY=1` it fires
/// only on a GPU (backend init and device listing count as GPU work unless
/// the worker is CPU-only), so recovery on CPU can succeed.
#[cfg(debug_assertions)]
fn inject_fault(stage: &str, on_gpu: bool) -> bool {
    let Ok(spec) = std::env::var("HANDY_WORKER_FAULT") else {
        return false;
    };
    let Some((kind, at)) = spec.split_once('@') else {
        return false;
    };
    if at != stage {
        return false;
    }
    if !on_gpu && std::env::var_os("HANDY_WORKER_FAULT_GPU_ONLY").is_some() {
        return false;
    }
    if let Some(marker) = std::env::var_os("HANDY_WORKER_FAULT_ONCE") {
        if std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker)
            .is_err()
        {
            return false;
        }
    }
    eprintln!("injected fault: {kind} at {stage}");
    match kind {
        "abort" => std::process::abort(),
        // SAFETY: deliberately crash the worker with a real invalid memory
        // write, as a faulting driver does: SIGSEGV on Unix, an access
        // violation on Windows (where raising SIGSEGV only exits with code
        // 3). On Unix, restore the default disposition first so Rust's
        // stack-overflow handler doesn't get involved.
        "segv" => unsafe {
            #[cfg(unix)]
            libc::signal(libc::SIGSEGV, libc::SIG_DFL);
            std::ptr::write_volatile(std::ptr::null_mut::<u32>(), 1);
            false
        },
        "hang" => loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        },
        "backend" => true,
        _ => false,
    }
}

#[cfg(not(debug_assertions))]
fn inject_fault(_stage: &str, _on_gpu: bool) -> bool {
    false
}

/// Logs go to stderr as `\x01LEVEL\ttarget\tmessage` lines; the parent
/// re-logs them at the same level.
struct StderrLogger;

impl Log for StderrLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string();
        let mut stderr = io::stderr().lock();
        for line in message.lines() {
            let _ = writeln!(
                stderr,
                "{LOG_LINE_PREFIX}{}\t{}\t{}",
                record.level(),
                record.target(),
                line
            );
        }
    }

    fn flush(&self) {
        let _ = io::stderr().flush();
    }
}

fn init_logger() {
    static LOGGER: StderrLogger = StderrLogger;
    let level = std::env::var(LOG_LEVEL_ENV)
        .ok()
        .and_then(|v| v.parse::<LevelFilter>().ok())
        .unwrap_or(LevelFilter::Info);
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(level);
    }
}

/// SIGUSR2 toggles transcription in the app (and WebKitGTK uses SIGUSR1).
/// Aimed at Handy by name, e.g. the README's `pkill -USR2 -n handy`, one
/// can reach this worker instead, and its default action would kill it.
#[cfg(unix)]
fn ignore_app_signals() {
    // SAFETY: setting a signal's disposition to SIG_IGN has no preconditions.
    unsafe {
        libc::signal(libc::SIGUSR1, libc::SIG_IGN);
        libc::signal(libc::SIGUSR2, libc::SIG_IGN);
    }
}

/// Started from /proc/self/exe, the kernel names this process "exe". Name it
/// as Handy's, but not `handy`: `pkill`/`killall` match names case-sensitively,
/// so `pkill -USR2 -n handy` keeps reaching the app, never this newer process.
#[cfg(target_os = "linux")]
fn set_process_name() {
    // SAFETY: PR_SET_NAME copies a NUL-terminated name of up to 16 bytes.
    unsafe {
        libc::prctl(libc::PR_SET_NAME, c"Handy-worker".as_ptr());
    }
}

#[cfg(unix)]
fn take_stdout_for_protocol() -> io::Result<File> {
    use std::os::fd::FromRawFd;
    // SAFETY: plain fd duplication; the new fd is owned by the returned File.
    unsafe {
        let fd = libc::dup(libc::STDOUT_FILENO);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        if libc::dup2(libc::STDERR_FILENO, libc::STDOUT_FILENO) < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_fd(fd))
    }
}

#[cfg(windows)]
fn take_stdout_for_protocol() -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    // Native code writes through the CRT's fd 1, so redirect that one. The
    // protocol uses the OS handle behind a CRT duplicate of the original.
    // SAFETY: CRT fd duplication; the duplicate's handle is owned by the File
    // for the rest of the process.
    unsafe {
        let fd = libc::dup(1);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        if libc::dup2(2, 1) < 0 {
            return Err(io::Error::last_os_error());
        }
        let handle = libc::get_osfhandle(fd);
        if handle == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(handle as _))
    }
}

#[cfg(test)]
mod tests {
    use super::{format_tinyasr_words, is_tinyasr_path};
    use std::path::Path;

    fn word(text: &str, join: bool) -> tinyasr::Word {
        tinyasr::Word {
            text: text.to_string(),
            start: 0.0,
            end: 0.0,
            join,
        }
    }

    #[test]
    fn tinyasr_path_detection_handles_case() {
        assert!(is_tinyasr_path(Path::new("/tmp/en-es-it-pt.tzf")));
        assert!(is_tinyasr_path(Path::new("model.TZF")));
        assert!(!is_tinyasr_path(Path::new("model.gguf")));
        assert!(!is_tinyasr_path(Path::new("model.tzf.gz")));
    }

    #[test]
    fn tinyasr_word_join_formats_spaces_and_newlines() {
        let words = [
            word("Hello", false),
            word("world!", false),
            word("\nNew", false),
            word("sub", false),
            word("word", true),
            word("你好", false),
            word("世界", true),
        ];
        assert_eq!(
            format_tinyasr_words(words.iter()),
            "Hello world!\nNew subword 你好世界"
        );
    }
}
