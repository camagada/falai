use crate::audio_toolkit::audio::output_device_name;
use crate::settings::SoundTheme;
use crate::settings::{self, AppSettings};
use log::{debug, error, warn};
use rodio::cpal::traits::HostTrait;
use rodio::DeviceSinkBuilder;
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::path::{Path, PathBuf};
use std::thread;
use tauri::{AppHandle, Manager};

pub enum SoundType {
    Start,
    Stop,
    Error,
}

fn resolve_sound_path(
    app: &AppHandle,
    settings: &AppSettings,
    sound_type: SoundType,
) -> Option<PathBuf> {
    let sound_file = get_sound_path(settings, sound_type);
    let base_dir = get_sound_base_dir(settings);
    match base_dir {
        tauri::path::BaseDirectory::AppData => {
            crate::portable::resolve_app_data(app, &sound_file).ok()
        }
        _ => app.path().resolve(&sound_file, base_dir).ok(),
    }
}

fn get_sound_path(settings: &AppSettings, sound_type: SoundType) -> String {
    match (settings.sound_theme, sound_type) {
        (SoundTheme::Custom, SoundType::Start) => "custom_start.wav".to_string(),
        (SoundTheme::Custom, SoundType::Stop) => "custom_stop.wav".to_string(),
        (_, SoundType::Start) => settings.sound_theme.to_start_path(),
        (_, SoundType::Stop) => settings.sound_theme.to_stop_path(),
        (_, SoundType::Error) => String::new(),
    }
}

fn get_sound_base_dir(settings: &AppSettings) -> tauri::path::BaseDirectory {
    match settings.sound_theme {
        SoundTheme::Custom => tauri::path::BaseDirectory::AppData,
        _ => tauri::path::BaseDirectory::Resource,
    }
}

pub fn play_feedback_sound(app: &AppHandle, sound_type: SoundType) {
    let settings = settings::get_settings(app);
    if !settings.audio_feedback {
        return;
    }
    if matches!(sound_type, SoundType::Error) {
        play_error_sound_async(app);
        return;
    }
    if let Some(path) = resolve_sound_path(app, &settings, sound_type) {
        play_sound_async(app, path);
    }
}

pub fn play_feedback_sound_blocking(app: &AppHandle, sound_type: SoundType) {
    let settings = settings::get_settings(app);
    if !settings.audio_feedback {
        return;
    }
    if matches!(sound_type, SoundType::Error) {
        if let Err(e) = play_error_tone(app) {
            error!("Failed to play error feedback sound: {}", e);
        }
        return;
    }
    if let Some(path) = resolve_sound_path(app, &settings, sound_type) {
        play_sound_blocking(app, &path);
    }
}

pub fn play_test_sound(app: &AppHandle, sound_type: SoundType) {
    let settings = settings::get_settings(app);
    if matches!(sound_type, SoundType::Error) {
        if let Err(e) = play_error_tone(app) {
            error!("Failed to play error test sound: {}", e);
        }
        return;
    }
    if let Some(path) = resolve_sound_path(app, &settings, sound_type) {
        play_sound_blocking(app, &path);
    }
}

fn play_error_sound_async(app: &AppHandle) {
    let app_handle = app.clone();
    thread::spawn(move || {
        if let Err(e) = play_error_tone(&app_handle) {
            error!("Failed to play error feedback sound: {}", e);
        }
    });
}

fn play_error_tone(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let settings = settings::get_settings(app);
    let wav_bytes = build_error_tone_wav();
    play_audio_reader(
        BufReader::new(Cursor::new(wav_bytes)),
        settings.selected_output_device,
        settings.audio_feedback_volume,
    )
}

/// Synthesize a short, two-tone descending error chime as a 16-bit mono WAV
/// so error feedback works reliably regardless of sound theme or custom files.
fn build_error_tone_wav() -> Vec<u8> {
    const SAMPLE_RATE: u32 = 22_050;
    const TONE_SAMPLES: usize = (SAMPLE_RATE as usize * 110) / 1000;
    const GAP_SAMPLES: usize = (SAMPLE_RATE as usize * 25) / 1000;
    let total_samples = TONE_SAMPLES * 2 + GAP_SAMPLES;
    let data_size = (total_samples * 2) as u32;

    let mut wav = Vec::with_capacity(44 + data_size as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_size).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_size.to_le_bytes());

    let push_tone = |buf: &mut Vec<u8>, freq_hz: f32| {
        let fade = (SAMPLE_RATE as usize * 12) / 1000;
        for i in 0..TONE_SAMPLES {
            let env = if i < fade {
                i as f32 / fade as f32
            } else if i >= TONE_SAMPLES - fade {
                (TONE_SAMPLES - i) as f32 / fade as f32
            } else {
                1.0
            };
            let phase = 2.0 * std::f32::consts::PI * freq_hz * (i as f32) / (SAMPLE_RATE as f32);
            let sample = (phase.sin() * env * 0.35 * i16::MAX as f32) as i16;
            buf.extend_from_slice(&sample.to_le_bytes());
        }
    };

    push_tone(&mut wav, 440.0);
    wav.resize(wav.len() + GAP_SAMPLES * 2, 0);
    push_tone(&mut wav, 311.13);
    wav
}

fn play_sound_async(app: &AppHandle, path: PathBuf) {
    let app_handle = app.clone();
    thread::spawn(move || {
        if let Err(e) = play_sound_at_path(&app_handle, path.as_path()) {
            error!("Failed to play sound '{}': {}", path.display(), e);
        }
    });
}

fn play_sound_blocking(app: &AppHandle, path: &Path) {
    if let Err(e) = play_sound_at_path(app, path) {
        error!("Failed to play sound '{}': {}", path.display(), e);
    }
}

fn play_sound_at_path(app: &AppHandle, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let settings = settings::get_settings(app);
    let volume = settings.audio_feedback_volume;
    let selected_device = settings.selected_output_device.clone();
    play_audio_file(path, selected_device, volume)
}

fn play_audio_file(
    path: &std::path::Path,
    selected_device: Option<String>,
    volume: f32,
) -> Result<(), Box<dyn std::error::Error>> {
    let file = File::open(path)?;
    play_audio_reader(BufReader::new(file), selected_device, volume)
}

fn play_audio_reader<R>(
    reader: R,
    selected_device: Option<String>,
    volume: f32,
) -> Result<(), Box<dyn std::error::Error>>
where
    R: std::io::Read + std::io::Seek + Send + Sync + 'static,
{
    let sink_builder = if let Some(device_name) = selected_device {
        if device_name == "Default" {
            debug!("Using default device");
            DeviceSinkBuilder::from_default_device()?
        } else {
            let host = crate::audio_toolkit::get_cpal_host();
            let found_device = host
                .output_devices()?
                .find(|device| output_device_name(device).as_deref() == Some(&device_name));

            match found_device {
                Some(device) => DeviceSinkBuilder::from_device(device)?,
                None => {
                    warn!("Device '{}' not found, using default device", device_name);
                    DeviceSinkBuilder::from_default_device()?
                }
            }
        }
    } else {
        debug!("Using default device");
        DeviceSinkBuilder::from_default_device()?
    };

    // rodio defaults to a fixed 2048-frame buffer, which some Bluetooth
    // outputs reject (#2524).
    let device_sink = sink_builder
        .with_buffer_size(rodio::cpal::BufferSize::Default)
        .open_stream()?;
    let mixer = device_sink.mixer();

    let player = rodio::play(mixer, reader)?;
    player.set_volume(volume);
    player.sleep_until_end();

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::build_error_tone_wav;

    #[test]
    fn error_tone_wav_has_valid_header_and_samples() {
        let wav = build_error_tone_wav();
        assert!(wav.len() > 44);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
        let data_size = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!(wav.len(), 44 + data_size);
    }
}
