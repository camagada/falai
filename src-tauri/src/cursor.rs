//! Recording cursor indicator ("microphone on pointer while speaking").
//!
//! Replaces the mouse pointer with a microphone cursor while the user is
//! actively speaking/recording and restores the normal pointer immediately once
//! speaking stops (before transcription completes), on cancellation, errors,
//! or app exit.
//!
//! - Linux X11: replaces standard system cursors globally via `XFixes` +
//!   `Xcursor` (`libX11.so.6`, `libXfixes.so.3`, `libXcursor.so.1` loaded via
//!   `x11-dl`), capturing original cursor handles so restoration returns the
//!   user's exact theme cursors.
//! - Linux Wayland / fallback: because Wayland isolates global cursor themes
//!   per compositor surface, displays a non-focusable, click-through
//!   `cursor_badge` window near the pointer when cursor coordinates are
//!   available.
//! - Windows: swaps system cursors via `SetSystemCursor` and restores them with
//!   `SystemParametersInfoW(SPI_SETCURSORS, ...)`.

use log::debug;
#[cfg(target_os = "windows")]
use log::warn;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::AppHandle;

#[cfg(target_os = "linux")]
use tauri::{Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

const CURSOR_SIZE: usize = 32;
const CURSOR_HOTSPOT: usize = 16;

#[cfg(target_os = "linux")]
const CURSOR_BADGE_LABEL: &str = "cursor_badge";
#[cfg(target_os = "linux")]
const CURSOR_BADGE_WIDTH: f64 = 48.0;
#[cfg(target_os = "linux")]
const CURSOR_BADGE_HEIGHT: f64 = 32.0;
#[cfg(target_os = "linux")]
const CURSOR_BADGE_OFFSET: i32 = 16;

static CURSOR_GENERATION: AtomicU64 = AtomicU64::new(0);
static CURSOR_ACTIVE_SESSION: AtomicU64 = AtomicU64::new(0);
static CURSOR_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct CursorBackendState {
    #[cfg(target_os = "linux")]
    x11: Option<X11CursorSession>,
    #[cfg(target_os = "linux")]
    badge_active: bool,
    #[cfg(target_os = "windows")]
    windows_active: bool,
}

static CURSOR_BACKEND: Mutex<CursorBackendState> = Mutex::new(CursorBackendState {
    #[cfg(target_os = "linux")]
    x11: None,
    #[cfg(target_os = "linux")]
    badge_active: false,
    #[cfg(target_os = "windows")]
    windows_active: false,
});

/// Determines whether a restore request targeting `expected_session` should
/// proceed given the currently active cursor session (`active_session`).
/// `expected_session == None` represents an unconditional restore (explicit stop,
/// cancellation, app exit, or setting disabled).
pub(crate) fn should_restore_for_session(
    active_session: Option<u64>,
    expected_session: Option<u64>,
) -> bool {
    match (active_session, expected_session) {
        (_, None) => true,
        (None, Some(_)) => false,
        (Some(active), Some(expected)) => active == expected,
    }
}

/// Renders the 32x32 ARGB microphone cursor icon matching the approved design
/// (`#2c2b29` fill, `#ef4444` 2px ring, `#fbfbfb` microphone silhouette).
/// Pixels are premultiplied ARGB (`0xAARRGGBB`) suitable for `XcursorImage` and
/// Windows `HICON`/`HCURSOR`.
#[cfg(any(target_os = "linux", target_os = "windows", test))]
pub(crate) fn render_mic_cursor_argb() -> Vec<u32> {
    let mut pixels = vec![0u32; CURSOR_SIZE * CURSOR_SIZE];

    let blend = |dst: u32, r: u8, g: u8, b: u8, alpha: f32| -> u32 {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.0 {
            return dst;
        }
        let da = ((dst >> 24) & 0xff) as f32 / 255.0;
        let dr = ((dst >> 16) & 0xff) as f32;
        let dg = ((dst >> 8) & 0xff) as f32;
        let db = (dst & 0xff) as f32;

        let out_a = a + da * (1.0 - a);
        let out_r = (r as f32 * a + dr * (1.0 - a)).round().clamp(0.0, 255.0) as u32;
        let out_g = (g as f32 * a + dg * (1.0 - a)).round().clamp(0.0, 255.0) as u32;
        let out_b = (b as f32 * a + db * (1.0 - a)).round().clamp(0.0, 255.0) as u32;
        let out_a_u8 = (out_a * 255.0).round().clamp(0.0, 255.0) as u32;
        (out_a_u8 << 24) | (out_r << 16) | (out_g << 8) | out_b
    };

    let dist_segment = |px: f32, py: f32, x1: f32, y1: f32, x2: f32, y2: f32| -> f32 {
        let vx = x2 - x1;
        let vy = y2 - y1;
        let wx = px - x1;
        let wy = py - y1;
        let len_sq = vx * vx + vy * vy;
        let t = if len_sq > 0.0 {
            (wx * vx + wy * vy) / len_sq
        } else {
            0.0
        }
        .clamp(0.0, 1.0);
        let cx = x1 + t * vx;
        let cy = y1 + t * vy;
        ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
    };

    for y in 0..CURSOR_SIZE {
        for x in 0..CURSOR_SIZE {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let mut argb = 0u32;

            // Outer badge circle: center (16, 16), radius 14, fill #2c2b29, border #ef4444 (2px)
            let d_center = ((px - 16.0).powi(2) + (py - 16.0).powi(2)).sqrt();
            let fill_alpha = (14.5 - d_center).clamp(0.0, 1.0);
            argb = blend(argb, 0x2c, 0x2b, 0x29, fill_alpha);

            let ring_dist = (d_center - 13.5).abs();
            let ring_alpha = (1.2 - ring_dist).clamp(0.0, 1.0);
            argb = blend(argb, 0xef, 0x44, 0x44, ring_alpha);

            // Microphone capsule: x=13..19, y=7..18, rx=3 -> segment from (16,10) to (16,15) radius 3
            let d_capsule = dist_segment(px, py, 16.0, 10.0, 16.0, 15.0) - 3.0;
            let cap_alpha = (0.75 - d_capsule).clamp(0.0, 1.0);
            argb = blend(argb, 0xfb, 0xfb, 0xfb, cap_alpha);

            // Lower U-arc: center (16, 15), radius 6, lower semicircle (py >= 15), stroke ~2px
            let d_arc = if py >= 15.0 {
                (d_center_arc(px, py, 16.0, 15.0) - 6.0).abs()
            } else {
                let d_left = ((px - 10.0).powi(2) + (py - 15.0).powi(2)).sqrt();
                let d_right = ((px - 22.0).powi(2) + (py - 15.0).powi(2)).sqrt();
                d_left.min(d_right)
            };
            let arc_alpha = (1.1 - d_arc).clamp(0.0, 1.0);
            argb = blend(argb, 0xfb, 0xfb, 0xfb, arc_alpha);

            // Stem: (16, 21) -> (16, 25), stroke ~2px
            let d_stem = dist_segment(px, py, 16.0, 21.0, 16.0, 25.0);
            let stem_alpha = (1.1 - d_stem).clamp(0.0, 1.0);
            argb = blend(argb, 0xfb, 0xfb, 0xfb, stem_alpha);

            // Base: (12.5, 25) -> (19.5, 25), stroke ~2px
            let d_base = dist_segment(px, py, 12.5, 25.0, 19.5, 25.0);
            let base_alpha = (1.1 - d_base).clamp(0.0, 1.0);
            argb = blend(argb, 0xfb, 0xfb, 0xfb, base_alpha);

            pixels[y * CURSOR_SIZE + x] = argb;
        }
    }

    pixels
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
#[inline]
fn d_center_arc(px: f32, py: f32, cx: f32, cy: f32) -> f32 {
    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
}

/// Activates the microphone cursor indicator for `session_id` if enabled.
pub fn show_recording_cursor(app: &AppHandle, session_id: u64) {
    CURSOR_ACTIVE_SESSION.store(session_id, Ordering::SeqCst);
    CURSOR_ACTIVE.store(true, Ordering::SeqCst);
    let generation = CURSOR_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;

    #[cfg(target_os = "linux")]
    {
        let app_clone = app.clone();
        let _ = app.run_on_main_thread(move || {
            if CURSOR_GENERATION.load(Ordering::SeqCst) != generation
                || !CURSOR_ACTIVE.load(Ordering::SeqCst)
            {
                return;
            }
            activate_linux_cursor(&app_clone, generation);
        });
    }

    #[cfg(target_os = "windows")]
    {
        let _ = (app, generation);
        if let Err(err) = activate_windows_cursor() {
            debug!("Could not set Windows recording cursor: {err}");
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (app, generation);
    }
}

/// Restores the pointer to normal immediately. If `expected_session` is `Some(id)`,
/// restoration is skipped when a newer recording session already owns the cursor.
pub fn restore_cursor(app: &AppHandle, expected_session: Option<u64>) {
    let active_session = if CURSOR_ACTIVE.load(Ordering::SeqCst) {
        Some(CURSOR_ACTIVE_SESSION.load(Ordering::SeqCst))
    } else {
        None
    };

    if !should_restore_for_session(active_session, expected_session) {
        return;
    }

    CURSOR_ACTIVE.store(false, Ordering::SeqCst);
    CURSOR_ACTIVE_SESSION.store(0, Ordering::SeqCst);
    CURSOR_GENERATION.fetch_add(1, Ordering::SeqCst);

    #[cfg(target_os = "linux")]
    {
        let app_clone = app.clone();
        if let Err(err) = app.run_on_main_thread(move || {
            restore_linux_cursor(&app_clone);
        }) {
            debug!("run_on_main_thread failed during cursor restore ({err}); restoring inline");
            restore_linux_cursor_sync();
        }
    }

    #[cfg(target_os = "windows")]
    {
        let _ = app;
        restore_windows_cursor();
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = app;
    }
}

/// Synchronously restores any active system cursor override on app shutdown or
/// panic without requiring a running event loop.
pub fn restore_cursor_on_exit() {
    CURSOR_ACTIVE.store(false, Ordering::SeqCst);
    CURSOR_ACTIVE_SESSION.store(0, Ordering::SeqCst);
    CURSOR_GENERATION.fetch_add(1, Ordering::SeqCst);

    #[cfg(target_os = "linux")]
    restore_linux_cursor_sync();

    #[cfg(target_os = "windows")]
    restore_windows_cursor();
}

// ============================================================================
// Linux (X11 XFixes/Xcursor + Wayland floating mini-badge fallback)
// ============================================================================

#[cfg(target_os = "linux")]
const X11_CURSOR_NAMES: &[&str] = &[
    "left_ptr",
    "default",
    "xterm",
    "text",
    "ibeam",
    "hand2",
    "pointer",
    "arrow",
    "watch",
    "crosshair",
];

#[cfg(target_os = "linux")]
struct X11CursorSession {
    xlib: x11_dl::xlib::Xlib,
    xfixes: x11_dl::xfixes::Xlib,
    display: *mut x11_dl::xlib::Display,
    mic_cursor: x11_dl::xlib::Cursor,
    originals: Vec<(&'static str, x11_dl::xlib::Cursor)>,
}

// `X11CursorSession` is only ever accessed while holding `CURSOR_BACKEND` mutex.
#[cfg(target_os = "linux")]
unsafe impl Send for X11CursorSession {}

#[cfg(target_os = "linux")]
impl X11CursorSession {
    fn activate() -> Result<Self, String> {
        use std::ffi::CString;

        let xlib = x11_dl::xlib::Xlib::open().map_err(|e| format!("Xlib load failed: {e}"))?;
        let xfixes =
            x11_dl::xfixes::Xlib::open().map_err(|e| format!("Xfixes load failed: {e}"))?;
        let xcursor =
            x11_dl::xcursor::Xcursor::open().map_err(|e| format!("Xcursor load failed: {e}"))?;

        unsafe {
            let display = (xlib.XOpenDisplay)(std::ptr::null());
            if display.is_null() {
                return Err("XOpenDisplay returned null".to_string());
            }

            let mut event_base = 0;
            let mut error_base = 0;
            if (xfixes.XFixesQueryExtension)(display, &mut event_base, &mut error_base) == 0 {
                (xlib.XCloseDisplay)(display);
                return Err("XFixes extension not available".to_string());
            }

            let mut major = 2;
            let mut minor = 0;
            if (xfixes.XFixesQueryVersion)(display, &mut major, &mut minor) == 0 || major < 2 {
                (xlib.XCloseDisplay)(display);
                return Err(format!("XFixes version {major}.{minor} < 2.0"));
            }

            let img = (xcursor.XcursorImageCreate)(CURSOR_SIZE as i32, CURSOR_SIZE as i32);
            if img.is_null() {
                (xlib.XCloseDisplay)(display);
                return Err("XcursorImageCreate returned null".to_string());
            }

            let rgba = render_mic_cursor_argb();
            (*img).xhot = CURSOR_HOTSPOT as u32;
            (*img).yhot = CURSOR_HOTSPOT as u32;
            (*img).delay = 0;
            std::ptr::copy_nonoverlapping(rgba.as_ptr(), (*img).pixels, rgba.len());

            let mic_cursor = (xcursor.XcursorImageLoadCursor)(display, img);
            (xcursor.XcursorImageDestroy)(img);
            if mic_cursor == 0 {
                (xlib.XCloseDisplay)(display);
                return Err("XcursorImageLoadCursor returned 0".to_string());
            }

            let mut originals = Vec::with_capacity(X11_CURSOR_NAMES.len());
            let mut fallback_left_ptr: x11_dl::xlib::Cursor = 0;

            for &name in X11_CURSOR_NAMES {
                if let Ok(c_name) = CString::new(name) {
                    let orig = (xcursor.XcursorLibraryLoadCursor)(display, c_name.as_ptr());
                    if name == "left_ptr" && orig != 0 {
                        fallback_left_ptr = orig;
                    }
                    originals.push((name, orig));
                }
            }

            // Fill any missing alias cursor handle with a sane theme fallback so
            // restoring never leaves a replaced cursor name stuck on mic_cursor.
            let mut fallback_xterm: Option<x11_dl::xlib::Cursor> = None;
            let mut fallback_hand2: Option<x11_dl::xlib::Cursor> = None;

            for (name, orig) in &mut originals {
                if *orig == 0 {
                    *orig = match *name {
                        "text" | "ibeam" => *fallback_xterm.get_or_insert_with(|| {
                            CString::new("xterm")
                                .ok()
                                .map(|c| (xcursor.XcursorLibraryLoadCursor)(display, c.as_ptr()))
                                .unwrap_or(0)
                        }),
                        "pointer" => *fallback_hand2.get_or_insert_with(|| {
                            CString::new("hand2")
                                .ok()
                                .map(|c| (xcursor.XcursorLibraryLoadCursor)(display, c.as_ptr()))
                                .unwrap_or(0)
                        }),
                        _ => fallback_left_ptr,
                    };
                }
            }

            // Replace system cursors after capturing originals.
            for (name, _) in &originals {
                if let Ok(c_name) = CString::new(*name) {
                    (xfixes.XFixesChangeCursorByName)(display, mic_cursor, c_name.as_ptr());
                }
            }
            (xlib.XFlush)(display);

            Ok(Self {
                xlib,
                xfixes,
                display,
                mic_cursor,
                originals,
            })
        }
    }

    fn restore_all(self) {
        use std::collections::HashSet;
        use std::ffi::CString;

        unsafe {
            let mut to_free = HashSet::new();
            for (name, orig) in self.originals {
                if orig != 0 {
                    if let Ok(c_name) = CString::new(name) {
                        (self.xfixes.XFixesChangeCursorByName)(self.display, orig, c_name.as_ptr());
                    }
                    to_free.insert(orig);
                }
            }
            (self.xlib.XFlush)(self.display);

            for cursor in to_free {
                (self.xlib.XFreeCursor)(self.display, cursor);
            }
            if self.mic_cursor != 0 {
                (self.xlib.XFreeCursor)(self.display, self.mic_cursor);
            }
            (self.xlib.XFlush)(self.display);
            (self.xlib.XCloseDisplay)(self.display);
        }
    }
}

#[cfg(target_os = "linux")]
fn ensure_cursor_badge_window(app: &AppHandle) -> Option<tauri::webview::WebviewWindow> {
    if let Some(win) = app.get_webview_window(CURSOR_BADGE_LABEL) {
        return Some(win);
    }

    let mut builder = WebviewWindowBuilder::new(
        app,
        CURSOR_BADGE_LABEL,
        WebviewUrl::App("src/cursor-badge/index.html".into()),
    )
    .title("Cursor Mic")
    .inner_size(CURSOR_BADGE_WIDTH, CURSOR_BADGE_HEIGHT)
    .shadow(false)
    .maximizable(false)
    .minimizable(false)
    .closable(false)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .transparent(true)
    .focusable(false)
    .focused(false)
    .visible(false);

    if let Some(data_dir) = crate::portable::data_dir() {
        builder = builder.data_directory(data_dir.join("webview"));
    }

    match builder.build() {
        Ok(window) => {
            let _ = window.set_ignore_cursor_events(true);
            if let Ok(gtk_window) = window.gtk_window() {
                use gtk::prelude::GtkWindowExt;
                gtk_window.set_focus_on_map(false);
            }
            Some(window)
        }
        Err(err) => {
            debug!("Failed to create cursor_badge window: {err}");
            None
        }
    }
}

#[cfg(target_os = "linux")]
fn activate_linux_cursor(app: &AppHandle, generation: u64) {
    // Restore any prior state first so repeated starts stay balanced.
    restore_linux_cursor(app);

    let prefer_x11 = !crate::utils::is_wayland() && std::env::var_os("DISPLAY").is_some();
    if prefer_x11 {
        match X11CursorSession::activate() {
            Ok(session) => {
                if let Ok(mut state) = CURSOR_BACKEND.lock() {
                    state.x11 = Some(session);
                } else {
                    session.restore_all();
                }
                debug!("Activated X11 recording microphone cursor");
                return;
            }
            Err(err) => {
                debug!("X11 cursor replacement unavailable ({err}); trying floating badge");
            }
        }
    }

    // Wayland / X11 fallback: show non-focusable floating mini-badge near cursor
    // if global pointer coordinates are available.
    let Ok(pos) = app.cursor_position() else {
        debug!(
            "Pointer coordinates unavailable (Wayland compositor isolation); skipping cursor badge"
        );
        return;
    };

    let Some(badge_win) = ensure_cursor_badge_window(app) else {
        return;
    };

    let _ = badge_win.set_ignore_cursor_events(true);
    let _ = badge_win.set_position(PhysicalPosition::new(
        pos.x.round() as i32 + CURSOR_BADGE_OFFSET,
        pos.y.round() as i32 + CURSOR_BADGE_OFFSET,
    ));
    let _ = badge_win.show();

    if let Ok(mut state) = CURSOR_BACKEND.lock() {
        state.badge_active = true;
    }

    let app_clone = app.clone();
    std::thread::Builder::new()
        .name("cursor-badge-tracker".into())
        .spawn(move || {
            while CURSOR_GENERATION.load(Ordering::SeqCst) == generation
                && CURSOR_ACTIVE.load(Ordering::SeqCst)
            {
                if let Ok(pos) = app_clone.cursor_position() {
                    if let Some(win) = app_clone.get_webview_window(CURSOR_BADGE_LABEL) {
                        let _ = win.set_position(PhysicalPosition::new(
                            pos.x.round() as i32 + CURSOR_BADGE_OFFSET,
                            pos.y.round() as i32 + CURSOR_BADGE_OFFSET,
                        ));
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(33));
            }
        })
        .ok();
}

#[cfg(target_os = "linux")]
fn restore_linux_cursor(app: &AppHandle) {
    let badge_was_active = {
        let mut guard = CURSOR_BACKEND.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(session) = guard.x11.take() {
            session.restore_all();
            debug!("Restored X11 system cursors");
        }
        let was_active = guard.badge_active;
        guard.badge_active = false;
        was_active
    };

    if badge_was_active {
        if let Some(win) = app.get_webview_window(CURSOR_BADGE_LABEL) {
            let _ = win.hide();
        }
    }
}

#[cfg(target_os = "linux")]
fn restore_linux_cursor_sync() {
    let mut guard = CURSOR_BACKEND.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(session) = guard.x11.take() {
        session.restore_all();
        debug!("Synchronously restored X11 system cursors");
    }
    guard.badge_active = false;
}

// ============================================================================
// Windows (SetSystemCursor + SPI_SETCURSORS)
// ============================================================================

#[cfg(target_os = "windows")]
fn activate_windows_cursor() -> Result<(), String> {
    use windows::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HBITMAP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CopyIcon, CreateIconIndirect, DestroyIcon, SetSystemCursor, HCURSOR, ICONINFO,
        OCR_APPSTARTING, OCR_HAND, OCR_IBEAM, OCR_NORMAL, OCR_WAIT,
    };

    unsafe {
        let argb = render_mic_cursor_argb();
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: CURSOR_SIZE as i32,
                biHeight: -(CURSOR_SIZE as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbm_color = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .map_err(|e| format!("CreateDIBSection failed: {e}"))?;
        if hbm_color.is_invalid() || bits.is_null() {
            return Err("CreateDIBSection returned null".to_string());
        }
        std::ptr::copy_nonoverlapping(argb.as_ptr(), bits.cast::<u32>(), argb.len());

        let mask_bytes = vec![0u8; (CURSOR_SIZE * CURSOR_SIZE) / 8];
        let hbm_mask = CreateBitmap(
            CURSOR_SIZE as i32,
            CURSOR_SIZE as i32,
            1,
            1,
            Some(mask_bytes.as_ptr().cast()),
        );
        if hbm_mask.is_invalid() {
            let _ = DeleteObject(hbm_color.into());
            return Err("CreateBitmap failed".to_string());
        }

        let icon_info = ICONINFO {
            fIcon: false.into(),
            xHotspot: CURSOR_HOTSPOT as u32,
            yHotspot: CURSOR_HOTSPOT as u32,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let base_cursor = CreateIconIndirect(&icon_info);
        let _ = DeleteObject(HBITMAP::from(hbm_color).into());
        let _ = DeleteObject(HBITMAP::from(hbm_mask).into());

        let base_cursor = base_cursor.map_err(|e| format!("CreateIconIndirect failed: {e}"))?;

        for id in [OCR_NORMAL, OCR_IBEAM, OCR_HAND, OCR_WAIT, OCR_APPSTARTING] {
            if let Ok(copy) = CopyIcon(base_cursor) {
                if let Err(err) = SetSystemCursor(HCURSOR(copy.0), id) {
                    let _ = DestroyIcon(copy);
                    warn!("SetSystemCursor({:?}) failed: {err}", id);
                }
            }
        }
        let _ = DestroyIcon(base_cursor);

        if let Ok(mut state) = CURSOR_BACKEND.lock() {
            state.windows_active = true;
        }
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn restore_windows_cursor() {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPIF_SENDCHANGE, SPI_SETCURSORS,
    };

    let should_restore = {
        let mut guard = CURSOR_BACKEND.lock().unwrap_or_else(|e| e.into_inner());
        let active = guard.windows_active;
        guard.windows_active = false;
        active
    };

    if should_restore {
        unsafe {
            let _ = SystemParametersInfoW(SPI_SETCURSORS, 0, None, SPIF_SENDCHANGE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{render_mic_cursor_argb, should_restore_for_session, CURSOR_SIZE};

    #[test]
    fn restore_guard_respects_active_session_ownership() {
        // Explicit unconditional restore always runs.
        assert!(should_restore_for_session(Some(5), None));
        assert!(should_restore_for_session(None, None));

        // Session-scoped restore only matches the owning session.
        assert!(should_restore_for_session(Some(5), Some(5)));
        assert!(!should_restore_for_session(Some(6), Some(5)));
        assert!(!should_restore_for_session(None, Some(5)));
    }

    #[test]
    fn mic_cursor_bitmap_has_expected_dimensions_and_colors() {
        let pixels = render_mic_cursor_argb();
        assert_eq!(pixels.len(), CURSOR_SIZE * CURSOR_SIZE);

        // Corners should be transparent.
        assert_eq!(pixels[0], 0);
        assert_eq!(pixels[CURSOR_SIZE - 1], 0);

        // Center (16, 12) lies inside the white microphone capsule (#fbfbfb).
        let cap_pixel = pixels[12 * CURSOR_SIZE + 16];
        assert_eq!((cap_pixel >> 24) & 0xff, 0xff);
        assert!((cap_pixel >> 16) & 0xff > 0xf0);
        assert!((cap_pixel >> 8) & 0xff > 0xf0);
        assert!(cap_pixel & 0xff > 0xf0);

        // Outer ring around (16, 2) / (16, 3) should contain the red accent (#ef4444).
        let ring_pixel = pixels[2 * CURSOR_SIZE + 16];
        let r = (ring_pixel >> 16) & 0xff;
        let g = (ring_pixel >> 8) & 0xff;
        assert!(
            r > g + 40,
            "expected red ring pixel, got {ring_pixel:#010x}"
        );
    }
}
