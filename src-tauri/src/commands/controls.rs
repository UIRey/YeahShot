use super::*;
use parking_lot::Mutex;
use tauri_plugin_global_shortcut::ShortcutState;

static KEYS: Mutex<[Option<Shortcut>; 3]> = Mutex::new([None; 3]);
static CLIP_VERSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static CLIPPED: AtomicBool = AtomicBool::new(false);
struct ReferenceState {
    percent: u8,
    was_on_top: bool,
}
static TRACE: Mutex<Option<ReferenceState>> = Mutex::new(None);
static ADDED_LAYER: AtomicBool = AtomicBool::new(false);
pub fn tracing() -> bool {
    TRACE.lock().is_some()
}
pub fn reset_keys() {
    *KEYS.lock() = [None; 3];
}
fn release(app: &AppHandle, i: usize) {
    let old = KEYS.lock()[i].take();
    if let Some(key) = old {
        let _ = app.global_shortcut().unregister(key);
    }
}
fn bind(app: &AppHandle, i: usize, value: &str) -> bool {
    release(app, i);
    let Ok(key) = value.trim().parse::<Shortcut>() else {
        return false;
    };
    let s = app.state::<AppState>().settings.read().hotkeys.clone();
    if [
        &s.screenshot_capture,
        &s.translate_capture,
        &s.color_picker,
        &s.repeat_translate,
        &s.clipboard_translate,
        &s.clipboard_history,
        &s.nested_capture,
        &s.board_toggle,
    ]
    .iter()
    .any(|s| s.trim().parse::<Shortcut>().ok() == Some(key))
        || KEYS.lock().contains(&Some(key))
    {
        return false;
    }
    let result = app
        .global_shortcut()
        .on_shortcut(key, move |app, sc, event| {
            if event.state != ShortcutState::Pressed || KEYS.lock()[i].as_ref() != Some(sc) {
                return;
            }
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                if i == 2 {
                    restore(&app);
                } else if i == 0 {
                    let _ = stop_gif_recording(app.clone(), app.state());
                } else {
                    toggle_gif_pause(app.clone(), app.state());
                }
            });
        });
    if result.is_ok() {
        KEYS.lock()[i] = Some(key);
        true
    } else {
        false
    }
}
pub fn gif_keys(app: &AppHandle, enable: bool) -> bool {
    if !enable {
        release(app, 0);
        release(app, 1);
        return false;
    }
    let s = app.state::<AppState>().settings.read().hotkeys.clone();
    let stop = bind(app, 0, &s.gif_stop);
    let pause = bind(app, 1, &s.gif_pause);
    let _ = app.emit(
        "gif-controls",
        [
            if stop { s.gif_stop } else { String::new() },
            if pause { s.gif_pause } else { String::new() },
        ],
    );
    stop
}
pub fn rebind(app: &AppHandle) {
    if app
        .state::<AppState>()
        .gif_rec
        .read()
        .as_ref()
        .is_some_and(|s| matches!(s.phase, GifRecPhase::Recording | GifRecPhase::Paused))
    {
        gif_keys(app, true);
    }
    if tracing() {
        restore(app);
    }
}
#[cfg(windows)]
fn opacity(win: &tauri::WebviewWindow, percent: u8) -> Result<(), String> {
    apply_opacity(
        windows::Win32::Foundation::HWND(win.hwnd().map_err(|e| e.to_string())?.0),
        percent,
    )
}
#[cfg(windows)]
pub(super) fn apply_opacity(
    hwnd: windows::Win32::Foundation::HWND,
    percent: u8,
) -> Result<(), String> {
    use windows::Win32::{Foundation::COLORREF, UI::WindowsAndMessaging::*};
    unsafe {
        let old = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let layer = WS_EX_LAYERED.0 as isize;
        if percent == 100 && ADDED_LAYER.swap(false, Ordering::AcqRel) {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, old & !layer);
            if !tracing() {
                windows::Win32::Graphics::Gdi::SetWindowRgn(hwnd, None, true);
            }
        } else if percent < 100 || old & layer != 0 {
            if old & layer == 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, old | layer);
                ADDED_LAYER.store(true, Ordering::Release);
            }
            SetLayeredWindowAttributes(
                hwnd,
                COLORREF(0),
                (percent.clamp(15, 100) as u32 * 255 / 100) as u8,
                LWA_ALPHA,
            )
            .map_err(|_| "当前窗口无法调整透明度".to_string())?;
        }
    }
    Ok(())
}
#[cfg(not(windows))]
fn opacity(_: &tauri::WebviewWindow, _: u8) -> Result<(), String> {
    Err("当前平台暂不支持".into())
}

pub fn restore(app: &AppHandle) {
    let previous = TRACE.lock().take();
    CLIP_VERSION.fetch_add(1, Ordering::AcqRel);
    release(app, 2);
    if let Some(win) = app.get_webview_window("settings") {
        // Clear both the layered window and its underlying frame. Windows can
        // restore the cached shape when WS_EX_LAYERED changes again.
        #[cfg(windows)]
        let clear_clip = || {
            use windows::Win32::{Foundation::HWND, Graphics::Gdi::SetWindowRgn};
            if let Ok(handle) = win.hwnd() {
                unsafe { SetWindowRgn(HWND(handle.0), None, true); }
            }
        };
        #[cfg(windows)]
        let clipped = CLIPPED.swap(false, Ordering::AcqRel);
        #[cfg(windows)]
        if clipped { clear_clip(); }
        let restored = previous.map(|previous| {
            let _ = win.set_ignore_cursor_events(false);
            let _ = win.set_always_on_top(previous.was_on_top);
            // Reset the layered surface before reapplying opacity. A retained
            // surface can otherwise bring back the material-only clip.
            #[cfg(windows)]
            if clipped {
                let _ = opacity(&win, 100);
                clear_clip();
                unsafe { let _ = windows::Win32::Graphics::Dwm::DwmFlush(); }
            }
            previous.percent
        });
        #[cfg(windows)]
        if clipped {
            unsafe { let _ = windows::Win32::Graphics::Dwm::DwmFlush(); }
            clear_clip();
        }
        if let Some(percent) = restored {
            let _ = win.emit("board-interactive", percent);
        }
    } else {
        ADDED_LAYER.store(false, Ordering::Release);
    }
}
#[tauri::command]
pub fn board_reference(
    window: tauri::WebviewWindow,
    percent: u8,
    through: bool,
) -> Result<String, String> {
    if window.label() != "settings" {
        return Err("请打开画板".into());
    }
    let app = window.app_handle();
    if tracing() {
        if !through { restore(app); }
        return Ok(String::new());
    }
    let percent = percent.clamp(15, 100);
    // WebView compositing applies the percentage to the actual artwork.
    // A second native alpha would dim the hint and multiply the artwork alpha.
    opacity(&window, 100)?;
    if !through {
        return Ok(String::new());
    }
    let key = app
        .state::<AppState>()
        .settings
        .read()
        .hotkeys
        .board_trace
        .clone();
    let was_on_top = window.is_always_on_top().map_err(|_| "无法读取画板置顶状态")?;
    *TRACE.lock() = Some(ReferenceState { percent, was_on_top });
    let bound = bind(app, 2, &key);
    if window
        .set_always_on_top(true)
        .and_then(|_| window.set_ignore_cursor_events(true))
        .is_err()
    {
        restore(app);
        return Err("无法开启穿透".into());
    }
    Ok(if bound { key } else { String::new() })
}

static FOCUS: Mutex<Option<String>> = Mutex::new(None);
pub fn view_item(app: &AppHandle, state: &AppState, id: String) {
    *FOCUS.lock() = Some(id);
    restore(app);
    crate::board::emit_board_updated(app, state);
    crate::board::open_board_window(app, true);
    let _ = app.emit_to("settings", "board-focus-ready", ());
}
#[tauri::command]
pub fn take_board_focus(window: tauri::WebviewWindow, ids: Vec<String>) -> Option<String> {
    if !matches!(window.label(), "settings" | "staged-tray") {
        return None;
    }
    let mut focus = FOCUS.lock();
    if focus.as_ref().is_some_and(|id| ids.contains(id)) {
        focus.take()
    } else {
        None
    }
}

#[tauri::command]
pub async fn clip_reference(
    window: tauri::WebviewWindow,
    rects: Vec<super::reference::ClipItem>,
) -> Result<(), String> {
    if window.label() != "settings"
        || !tracing()
        || rects.is_empty()
        || rects.len() > crate::board::MAX_BOARD_ITEMS + 1
    {
        return Ok(());
    }
    #[cfg(windows)]
    {
        use windows::Win32::{Foundation::HWND, Graphics::Gdi::SetWindowRgn};
        let ticket = CLIP_VERSION.fetch_add(1, Ordering::AcqRel) + 1;
        let valid = move || tracing() && CLIP_VERSION.load(Ordering::Acquire) == ticket;
        let size = window.inner_size().map_err(|_| "无法读取画板尺寸")?;
        let app = window.app_handle().clone();
        let result = tokio::task::spawn_blocking(move || {
            let state = app.state::<AppState>();
            let private = state.settings.read().incognito_mode;
            super::reference::collect(
                state.board_for(private),
                private,
                (size.width, size.height),
                rects,
                valid,
            )
        })
        .await
        .map_err(|_| "无法读取素材")?;
        if !valid() {
            return Ok(());
        }
        let shapes = result?;
        if shapes.is_empty() {
            return Ok(());
        }
        for delay in [32, 64, 128] {
            if !valid() {
                return Ok(());
            }
            {
                let hwnd = HWND(window.hwnd().map_err(|_| "无法定位画板")?.0);
                super::reference::apply(hwnd, &shapes)?;
                CLIPPED.store(true, Ordering::Release);
                if !tracing() && CLIPPED.swap(false, Ordering::AcqRel) {
                    unsafe {
                        SetWindowRgn(hwnd, None, true);
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            if !valid() {
                return Ok(());
            }
            let hwnd = HWND(window.hwnd().map_err(|_| "无法定位画板")?.0);
            if super::reference::matches_clip(hwnd, &shapes)? {
                return Ok(());
            }
        }
        return Err("无法保持素材轮廓，已退出穿透".into());
    }
    #[cfg(not(windows))]
    Ok(())
}

// Requires a copied test binary and an isolated profile. Never register
// desktop shortcuts, show a window, or touch the running user's workspace.
#[cfg(all(test, windows))]
#[test]
#[ignore = "requires isolated portable WebView2 profile"]
fn reference_webview_lifecycle() {
    use windows::Win32::{Foundation::HWND, Graphics::Gdi::*, UI::WindowsAndMessaging::*};
    let dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    assert!(dir.join("portable.flag").is_file() && !dir.join("data").exists());
    assert_eq!(
        std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").unwrap(),
        dir.join("web").into_os_string()
    );
    assert_eq!(crate::storage::app_data_root(), dir.join("data"));
    let mut context = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    let state = AppState::new();
    state.settings.write().hotkeys.board_trace = "invalid-test-key".into();
    state.settings.write().incognito_mode = true;
    let test = tauri::Builder::default()
        .any_thread()
        .manage(state)
        .setup(|app| {
            let win = tauri::WebviewWindowBuilder::new(
                app,
                "settings",
                tauri::WebviewUrl::External("about:blank".parse().unwrap()),
            )
            .visible(false)
            .focusable(false)
            .skip_taskbar(true)
            .decorations(false)
            .transparent(true)
            .position(-20000., -20000.)
            .inner_size(720., 520.)
            .build()?;
            let app = app.handle().clone();
            std::thread::spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let state = app.state::<AppState>();
                    let mut img =
                        image::RgbaImage::from_pixel(128, 128, image::Rgba([24, 71, 95, 255]));
                    for x in 40..90 {
                        for y in 40..90 {
                            img.get_pixel_mut(x, y)[3] = 0;
                        }
                    }
                    let png = encode_rgba_to_png_bytes(&img, 128, 128).unwrap();
                    let card = state
                        .board_for(true)
                        .push_image(128, 128, png, 1, false, None, true);
                    let hwnd = HWND(win.hwnd().unwrap().0);
                    let style = || unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
                    let transparent = WS_EX_TRANSPARENT.0 as isize;
                    let layered = WS_EX_LAYERED.0 as isize;
                    let original = style();
                    let scratch = unsafe { CreateRectRgn(0, 0, 0, 0) };
                    for i in 0..100 {
                        let percent = [100, 55, 15, 80][i % 4];
                        let pinned = i % 3 == 0;
                        win.set_always_on_top(pinned).unwrap();
                        board_reference(win.clone(), percent, false).unwrap();
                        assert!(board_reference(win.clone(), percent, true).unwrap().is_empty());
                        assert_eq!(TRACE.lock().as_ref().unwrap().percent, percent);
                        assert!(win.is_always_on_top().unwrap());
                        assert_eq!(style() & (transparent | layered), transparent | layered);
                        let item = serde_json::from_value(serde_json::json!({
                            "id":card.id,"bounds":[10,10,138,138],"visible":[10,10,138,138],
                            "radius":4,"lod":"full"
                        }))
                        .unwrap();
                        tauri::async_runtime::block_on(clip_reference(win.clone(), vec![item]))
                            .unwrap();
                        unsafe {
                            assert!(GetWindowRgn(hwnd, scratch).0 > 0);
                            let mut origin = windows::Win32::Foundation::POINT::default();
                            let mut bounds = windows::Win32::Foundation::RECT::default();
                            GetWindowRect(hwnd, &mut bounds).unwrap();
                            assert!(ClientToScreen(hwnd, &mut origin).as_bool());
                            let (x, y) = (origin.x - bounds.left, origin.y - bounds.top);
                            assert!(PtInRegion(scratch, x + 24, y + 24).as_bool());
                            let mut rc=windows::Win32::Foundation::RECT::default();
                            let kind=GetRgnBox(scratch,&mut rc);
                            assert!(!PtInRegion(scratch, x + 70, y + 70).as_bool(),"cycle={i} origin=({x},{y}) clip={rc:?} kind={kind:?} size={:?} win={bounds:?}",win.inner_size());
                        }
                        if i % 2 == 0 {
                            restore(&app);
                        } else {
                            board_reference(win.clone(), 100, false).unwrap();
                        }
                        assert_eq!(win.is_always_on_top().unwrap(), pinned);
                        assert_eq!(style() & (transparent | layered), original & (transparent | layered));
                        unsafe {
                            if GetWindowRgn(hwnd,scratch).0 != 0 {
                                assert!(PtInRegion(scratch,70,70).as_bool() && PtInRegion(scratch,300,300).as_bool(), "after restore cycle={i}");
                            }
                        }
                        board_reference(win.clone(), 100, false).unwrap();
                        assert_eq!(
                            style() & (transparent | layered),
                            original & (transparent | layered)
                        );
                        unsafe {
                            // Windows may recreate its own rounded frame when layering ends.
                            if GetWindowRgn(hwnd,scratch).0 != 0 {
                                let mut rc = windows::Win32::Foundation::RECT::default();
                                let kind = GetRgnBox(scratch, &mut rc);
                                assert!(PtInRegion(scratch,70,70).as_bool(), "cycle={i} percent={percent} kind={kind:?} rect={rc:?}");
                                assert!(PtInRegion(scratch,300,300).as_bool());
                            }
                        }
                        assert!(!tracing());
                    }
                    unsafe {
                        assert!(DeleteObject(scratch).as_bool());
                    }
                    assert!(!win.is_visible().unwrap());
                    println!("100 hidden WebView2 reference cycles passed");
                }));
                app.exit(if result.is_ok() { 0 } else { 1 });
            });
            Ok(())
        })
        .build(context)
        .unwrap();
    assert_eq!(test.run_return(|_, _| {}), 0);
}
