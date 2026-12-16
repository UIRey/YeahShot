use crate::{capture, commands::AppState};
use parking_lot::Mutex;
use std::{collections::HashMap, sync::LazyLock};
use tauri::{Emitter, Manager, WebviewWindow};
struct Backdrop {
    data: Vec<u8>,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    scale: f32,
}
static CACHE: LazyLock<Mutex<HashMap<String, Backdrop>>> = LazyLock::new(Default::default);
pub fn release(label: &str) {
    CACHE.lock().remove(label);
}
fn quarter(w: u32, h: u32) -> (u32, u32) {
    (w.div_ceil(4), h.div_ceil(4))
}
pub fn prepare(win: &WebviewWindow) {
    if win.is_visible().unwrap_or(true) {
        return;
    }
    let state = win.state::<AppState>();
    if *state.runtime_glass_tier.read() != "L2" {
        release(win.label());
        let _ = win.emit_to(win.label(), "glass-ready", ());
        return;
    }
    let current = state.active_frame.read().clone();
    let backdrop = if let Some(frame) = current {
        let (w, h) = quarter(frame.width, frame.height);
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for row in frame.rgba.chunks_exact(frame.width as usize * 4).step_by(4) {
            for pixel in row.chunks_exact(4).step_by(4) {
                data.extend_from_slice(pixel)
            }
        }
        Backdrop {
            data,
            x: frame.origin_x,
            y: frame.origin_y,
            w: frame.width,
            h: frame.height,
            scale: frame.primary_scale,
        }
    } else {
        // Avoid allocating a full desktop frame and enumerating windows for a small menu.
        #[cfg(windows)]
        {
            use windows::Win32::UI::WindowsAndMessaging::*;
            let (x, y, w, h) = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                )
            };
            if w <= 0 || h <= 0 {
                return;
            }
            let (w, h) = (w as u32, h as u32);
            let Ok(data) = capture::backdrop_pixels(x, y, w, h) else {
                return;
            };
            Backdrop {
                data,
                x,
                y,
                w,
                h,
                scale: win.scale_factor().unwrap_or(1.) as f32,
            }
        }
        #[cfg(not(windows))]
        return;
    };
    CACHE.lock().insert(win.label().into(), backdrop);
    let _ = win.emit_to(win.label(), "glass-ready", ());
}
pub fn response(label: &str) -> Option<tauri::http::Response<Vec<u8>>> {
    let cache = CACHE.lock();
    let b = cache.get(label)?;
    let (w, h) = quarter(b.w, b.h);
    tauri::http::Response::builder()
        .header("Content-Type", "application/octet-stream")
        .header("Cache-Control", "no-store")
        .header("Access-Control-Allow-Origin", "*")
        .header("Access-Control-Expose-Headers", "*")
        .header("X-Desk-Origin-X", b.x.to_string())
        .header("X-Desk-Origin-Y", b.y.to_string())
        .header("X-Desk-Width", b.w)
        .header("X-Desk-Height", b.h)
        .header("X-Img-Width", w)
        .header("X-Img-Height", h)
        .header("X-Scale-Factor", b.scale.to_string())
        .body(b.data.clone())
        .ok()
}
#[test]
fn dimensions_and_release() {
    assert_eq!(quarter(1920, 1080), (480, 270));
    assert_eq!(quarter(5, 7), (2, 2));
    CACHE.lock().insert(
        "test".into(),
        Backdrop {
            data: vec![0; 16],
            x: -10,
            y: 0,
            w: 5,
            h: 7,
            scale: 1.,
        },
    );
    assert_eq!(
        response("test").unwrap().headers()["X-Desk-Origin-X"],
        "-10"
    );
    release("test");
    assert!(response("test").is_none())
}
