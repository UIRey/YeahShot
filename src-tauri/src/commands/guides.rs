//! The owner label includes the session generation. Keep HWNDs and their
//! destructors on the UI thread and never hold application locks across Win32.
use super::*;

#[cfg(windows)]
thread_local! {
    static GUIDES: std::cell::RefCell<HashMap<String, (crate::guide::Guide, usize)>> =
        std::cell::RefCell::new(HashMap::new());
}

fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        cfg!(windows) && std::env::var("YEAHSHOT_NATIVE_GUIDES").as_deref() == Ok("1")
    })
}

pub(super) fn remove(app: &AppHandle, label: &str) {
    #[cfg(windows)]
    if enabled() {
        let key = label.to_owned();
        let _ = app.run_on_main_thread(move || {
            GUIDES.with(|map| {
                map.borrow_mut().remove(&key);
            });
        });
    }
}

pub(super) fn refresh_gif(app: &AppHandle) {
    #[cfg(windows)]
    if enabled() {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let state = handle.state::<AppState>();
            let Some(key) = state.active_gif_hud_label.read().clone() else {
                return;
            };
            let phase = state.gif_rec.read().as_ref().map(|s| s.phase);
            let color = match phase {
                Some(GifRecPhase::Recording) => 1,
                Some(GifRecPhase::Paused) => 2,
                Some(GifRecPhase::Done) => 3,
                _ => 0,
            };
            GUIDES.with(|map| {
                if let Some((guide, previous)) = map.borrow_mut().get_mut(&key) {
                    if *previous != color {
                        guide.paint(color);
                        *previous = color;
                    }
                }
            });
        });
    }
}

pub(super) async fn open(
    app: &AppHandle,
    owner: &str,
    (x, y, w, h): (i32, i32, u32, u32),
    pan: bool,
) -> Result<(), String> {
    let gif = owner.starts_with("gif-");
    #[cfg(windows)]
    if enabled() {
        let handle = app.clone();
        let key = owner.to_owned();
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let state = handle.state::<AppState>();
            let current = if gif {
                &state.active_gif_hud_label
            } else {
                &state.active_stitch_hud_label
            };
            if current.read().as_deref() != Some(&key) {
                let _ = tx.send(Err("取景会话已结束".to_string()));
                return;
            }
            let area = windows::Win32::Foundation::RECT {
                left: x,
                top: y,
                right: x + w as i32,
                bottom: y + h as i32,
            };
            match crate::guide::Guide::create(area, true) {
                Ok(guide) => {
                    let color = if pan { 3 } else { 0 };
                    guide.paint(color);
                    if current.read().as_deref() != Some(&key) || tx.is_closed() {
                        let _ = tx.send(Err("取景会话已结束".to_string()));
                        return;
                    }
                    GUIDES.with(|map| map.borrow_mut().insert(key.clone(), (guide, color)));
                    if tx.send(Ok(true)).is_err() {
                        GUIDES.with(|map| map.borrow_mut().remove(&key));
                    }
                }
                Err(e) => {
                    tracing::warn!("Native guide unavailable: {e}");
                    let _ = tx.send(Ok(false));
                }
            }
        })
        .map_err(|e| e.to_string())?;
        if rx.await.map_err(|e| e.to_string())?? {
            return Ok(());
        }
    }
    let label = owner.replace("-hud-", "-frame-");
    let (page, title) = if gif {
        ("gif_frame.html", "YeahShot GIF Frame")
    } else {
        ("stitch_frame.html", "YeahShot Stitch Frame")
    };
    let frame = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(page.into()))
        .title(title)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(false)
        .visible(false)
        .inner_size((w + 20) as f64, (h + 20) as f64)
        .build()
        .map_err(|e| format!("创建取景框失败: {e}"))?;
    disable_dwm_window_chrome(&frame);
    frame
        .set_position(PhysicalPosition::new(x - 10, y - 10))
        .and_then(|_| frame.set_size(PhysicalSize::new(w + 20, h + 20)))
        .and_then(|_| frame.set_ignore_cursor_events(true))
        .and_then(|_| frame.show())
        .map_err(|e| format!("显示取景框失败: {e}"))
}
