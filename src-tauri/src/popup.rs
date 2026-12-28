use crate::{
    capture::CaptureMode,
    commands::{self, AppState},
    storage,
};
use parking_lot::Mutex;
use std::{
    sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};
use windows::Win32::{
    Foundation::HWND,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
// The menu reports its intrinsic CSS height before the hidden window is revealed.
static TRAY_MEASURE: Mutex<Option<std::sync::mpsc::Sender<f64>>> = Mutex::new(None);
#[tauri::command]
pub fn tray_height(window: tauri::WebviewWindow, height: f64) {
    if window.label() == "tray-menu" && (240.0..=640.0).contains(&height) {
        if let Some(tx) = TRAY_MEASURE.lock().take() {
            let _ = tx.send(height);
        }
    }
}
static PREV: AtomicIsize = AtomicIsize::new(0);
static HIDDEN: AtomicBool = AtomicBool::new(false);
static TAB: Mutex<Option<String>> = Mutex::new(None);
#[tauri::command]
pub fn take_tab() -> Option<String> {
    TAB.lock().take()
}
pub(crate) fn navigate_settings(app: &AppHandle, tab: String) {
    *TAB.lock() = Some(tab);
    commands::present_settings(app);
    let _ = app.emit_to("settings", "navigate-tab", ());
}
pub(crate) fn remember_tab(tab: String) {
    if matches!(
        tab.as_str(),
        "board" | "home" | "clipboard" | "history" | "favorites" | "model" | "general"
    ) {
        TAB.lock().get_or_insert(tab);
    }
}
pub fn hide(app: &AppHandle, label: &str) {
    let Some(w) = app.get_webview_window(label) else {
        return;
    };
    crate::glass::release(label);
    let _ = w.hide();
    let _ = w.emit_to(w.label(), "glass-reset", ());
    let token = tokio_util::sync::CancellationToken::new();
    if let Some(old) = app
        .state::<AppState>()
        .idle
        .popup_tokens
        .lock()
        .insert(label.into(), token.clone())
    {
        old.cancel()
    }
    tauri::async_runtime::spawn(async move {
        tokio::select! {
            _ = token.cancelled() => return,
            _ = tokio::time::sleep(Duration::from_secs(15)) => {}
        }
        let copy = w.clone();
        let _ = w.run_on_main_thread(move || {
            if !token.is_cancelled() && !copy.is_visible().unwrap_or(true) {
                let _ = copy.destroy();
            }
        });
    });
}
pub fn blur(app: &AppHandle, label: &str) {
    let app = app.clone();
    let label = label.to_owned();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if app
            .get_webview_window(&label)
            .is_some_and(|w| !w.is_focused().unwrap_or(true) && w.is_visible().unwrap_or(false))
        {
            hide(&app, &label)
        }
    });
}
mod tray;
pub(crate) use tray::light_theme;
pub fn native_tray(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(err) = tray::show(&handle) {
            tracing::warn!("Native tray drawing failed: {err}");
            system_tray(&handle);
        }
    });
}

fn run_action(app: &AppHandle, action: &'static str) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(err) = dispatch(app.clone(), action.into(), None).await {
            tracing::warn!("Tray action {action} failed: {err}");
        }
        if action == "private" {
            let a=app.clone();
            let _=app.run_on_main_thread(move || {
                let value=a.state::<AppState>().settings.read().incognito_mode;
                tray::refresh_private(value);
            });
        }
    });
}

fn system_tray(app: &AppHandle) {
    match select_tray_action(app) {
        Ok(Some(action)) => run_action(app, action),
        Ok(None) => {}
        Err(err) => tracing::warn!("System menu failed: {err}"),
    }
}

fn select_tray_action(app: &AppHandle) -> windows::core::Result<Option<&'static str>> {
    use windows::core::{w, HSTRING};
    use windows::Win32::Foundation::POINT;
    let state = app.state::<AppState>();
    let (k, private) = {
        let settings = state.settings.read();
        (settings.hotkeys.clone(), settings.incognito_mode)
    };
    let mut rows = vec![
        ("screenshot", format!("截图\t{}", k.screenshot_capture)),
        ("translate", format!("截屏翻译\t{}", k.translate_capture)),
        ("ocr", "提取文字".into()),
        ("workbench", format!("翻译剪贴板\t{}", k.clipboard_translate)),
        ("color_picker", format!("屏幕取色\t{}", k.color_picker)),
        ("delay", "延时截图\t3s".into()),
        ("", String::new()),
        ("history", "历史记录".into()),
        ("home", "工作台".into()),
        ("clipboard", "剪贴板".into()),
        ("board", format!("画板\t{}", k.board_toggle)),
    ];
    if commands::controls::tracing() { rows.push(("board-restore", "恢复画板交互".into())); }
    if commands::gif_active(&state) {
        rows.push(("gif-controls", "找回录制条并暂停".into()));
        rows.push(("gif", "停止 GIF 录制".into()));
    }
    if crate::pin::picture::visibility(None) + crate::pin::card::visibility(None) > 0
        || !state.pins.read().is_empty()
    {
        rows.push(("pins", if HIDDEN.load(SeqCst) { "显示全部贴图" } else { "隐藏全部贴图" }.into()));
        rows.push(("restore", "恢复交互".into()));
    }
    rows.extend([
        ("", String::new()),
        ("private", "无痕模式".into()),
        ("folder", "截图目录".into()),
        ("general", "偏好设置".into()),
        ("quit", "退出".into()),
    ]);
    unsafe {
        let mut pos = POINT::default();
        GetCursorPos(&mut pos)?;
        let menu = CreatePopupMenu()?;
        let result = (|| {
            for (i, (action, text)) in rows.iter().enumerate() {
                let flags = match *action {
                    "" => MF_SEPARATOR,
                    "private" if private => MF_CHECKED,
                    _ => MF_STRING,
                };
                AppendMenuW(menu, flags, i + 1, &HSTRING::from(text.as_str()))?;
            }
            let owner = CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP,
                pos.x, pos.y, 0, 0, None, None, None, None)?;
            let _ = SetForegroundWindow(owner);
            let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                pos.x, pos.y, 0, owner, None).0;
            let _ = DestroyWindow(owner);
            Ok(rows.get((id - 1) as usize).map(|row| row.0))
        })();
        let _ = DestroyMenu(menu);
        result
    }
}

pub fn open(app: &AppHandle, tray: bool) {
    let a = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if show(&a, tray).is_err() {
            commands::present_settings(&a)
        }
    });
}
fn show(app: &AppHandle, tray: bool) -> tauri::Result<()> {
    let (label, page, width, height) = if tray {
        ("tray-menu", "tray.html", 296., 378.)
    } else {
        ("clipboard-popup", "clipboard.html", 340., 440.)
    };
    if let Some(old) = app
        .state::<AppState>()
        .idle
        .popup_tokens
        .lock()
        .remove(label)
    {
        old.cancel()
    }
    let prev = unsafe { GetForegroundWindow() };
    if !tray
        && !app
            .get_webview_window(label)
            .is_some_and(|w| w.is_focused().unwrap_or(false))
    {
        PREV.store(prev.0 as isize, SeqCst)
    }
    let pt = app.cursor_position()?;
    let (sender, receiver) = std::sync::mpsc::channel();
    if tray {
        *TRAY_MEASURE.lock() = Some(sender);
    }
    let w = match app.get_webview_window(label) {
        Some(w) => w,
        None => {
            let w = WebviewWindowBuilder::new(app, label, WebviewUrl::App(page.into()))
                .inner_size(width, height)
                .transparent(true)
                .decorations(false)
                .shadow(false)
                .resizable(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .visible(false)
                .build()?;
            commands::disable_dwm_window_chrome(&w);
            w
        }
    };
    let height = if tray {
        w.emit_to(w.label(), "tray-menu-state", ())?;
        let h = receiver
            .recv_timeout(Duration::from_millis(1600))
            .unwrap_or(height);
        w.set_size(tauri::LogicalSize::new(width, h))?;
        h
    } else {
        height
    };
    if let Some(mon) = app.monitor_from_point(pt.x, pt.y)? {
        let area = mon.work_area();
        let scale = mon.scale_factor();
        let pos = |n: f64, start: i32, length: u32, size: f64| {
            (n as i32).clamp(
                start,
                (start + length as i32 - (size * scale).ceil() as i32).max(start),
            )
        };
        w.set_position(PhysicalPosition::new(
            pos(
                pt.x - width * scale / 2.,
                area.position.x,
                area.size.width,
                width,
            ),
            pos(
                pt.y - height * scale - 8.,
                area.position.y,
                area.size.height,
                height,
            ),
        ))?;
    }
    crate::glass::prepare(&w);
    w.show()?;
    w.set_focus()?;
    if !tray {
        w.emit_to(w.label(), "tray-menu-state", ())?;
    }
    Ok(())
}
pub fn paste() -> Result<(), String> {
    let hwnd = HWND(PREV.swap(0, SeqCst) as _);
    unsafe {
        if hwnd.0.is_null() || !SetForegroundWindow(hwnd).as_bool() {
            return Err("已复制，请手动粘贴".into());
        }
        std::thread::sleep(Duration::from_millis(60));
        for _ in 0..30 {
            if GetAsyncKeyState(VK_MENU.0 as i32) >= 0 && GetAsyncKeyState(VK_SHIFT.0 as i32) >= 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10))
        }
        if GetForegroundWindow() != hwnd
            || [VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
                .iter()
                .any(|k| GetAsyncKeyState(k.0 as i32) < 0)
        {
            return Err("焦点或按键变化，已取消粘贴".into());
        }
        let keys = [
            (VK_CONTROL, false),
            (VK_V, false),
            (VK_V, true),
            (VK_CONTROL, true),
        ]
        .map(|(vk, up)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        KEYBD_EVENT_FLAGS(0)
                    },
                    ..Default::default()
                },
            },
        });
        if SendInput(&keys, std::mem::size_of::<INPUT>() as i32) != 4 {
            return Err("请手动粘贴".into());
        }
    }
    Ok(())
}
#[tauri::command]
pub async fn panel_action(
    window: tauri::WebviewWindow,
    app: AppHandle,
    action: String,
) -> Result<serde_json::Value, String> {
    if !matches!(window.label(), "tray-menu" | "clipboard-popup" | "settings") {
        return Err("不支持此窗口".into());
    }
    if window.label() != "tray-menu"
        && !matches!(
            action.as_str(),
            "state" | "close" | "clipboard" | "enable_clipboard"
        )
    {
        return Err("不支持此操作".into());
    }
    dispatch(app, action, Some(window)).await
}

async fn dispatch(app: AppHandle, action: String, source: Option<tauri::WebviewWindow>) -> Result<serde_json::Value, String> {
    let state = app.state::<AppState>();
    if action == "state" || action == "private" || action == "enable_clipboard" {
        if action == "private" {
            {
                let mut s = state.settings.write();
                let mut next = s.clone();
                next.incognito_mode = !next.incognito_mode;
                storage::save_settings(&next)?;
                *s = next;
            }
            state.switch_board_mode(&app);
            let _ = app.emit("settings-updated", ());
        } else if action == "enable_clipboard" {
            {
                let mut s = state.settings.write();
                let mut next = s.clone();
                next.clipboard_history_enabled = true;
                storage::save_settings(&next)?;
                *s = next;
            }
            let _ = app.emit("settings-updated", ());
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let _ =
                tx.send(crate::pin::picture::visibility(None) + crate::pin::card::visibility(None));
        })
        .map_err(|e| e.to_string())?;
        let pins = rx.await.unwrap_or_default() > 0 || !state.pins.read().is_empty();
        let s = state.settings.read();
        if let Some(tray) = app.tray_by_id("main-tray") {
            let _ = tray.set_tooltip(Some(if s.incognito_mode {
                "YeahShot · 无痕模式"
            } else {
                "YeahShot · 截图与翻译助手"
            }));
        }
        let board_count = state.board_for(s.incognito_mode).count(s.incognito_mode);
        return Ok(
            serde_json::json!({"keys":s.hotkeys,"private":s.incognito_mode,"enabled":s.clipboard_history_enabled,"gif":commands::gif_active(&state),"tracing":commands::controls::tracing(),"pins":pins,"hidden":HIDDEN.load(SeqCst),"boardCount":board_count}),
        );
    }
    if let Some(window) = source.filter(|w| matches!(w.label(), "tray-menu" | "clipboard-popup")) {
        hide(&app, window.label())
    }
    match action.as_str() {
        "canvas" => {
            commands::controls::restore(&app);
            navigate_settings(&app, action);
        }
        "home" | "history" | "general" | "clipboard" => {
            navigate_settings(&app, action);
        }
        "board" => crate::board::open_board_window(&app, true),
        "workbench" => commands::trigger_clipboard_workbench(&app),
        "quit" => {
            let _ = state
                .history
                .flush_pending(std::time::Duration::from_secs(5));
            app.exit(0);
        }
        "board-restore" => commands::controls::restore(&app),
        "gif-controls" => commands::reveal_gif_controls(&app),
        "gif" => {
            let _ = commands::stop_gif_recording(app.clone(), app.state());
        }
        "pins" | "restore" => {
            let restore = action == "restore";
            let show = restore || HIDDEN.fetch_xor(true, SeqCst);
            if restore {
                HIDDEN.store(false, SeqCst)
            }
            let _ = app.run_on_main_thread(move || {
                crate::pin::picture::visibility(Some(show));
                crate::pin::card::visibility(Some(show));
                if restore {
                    crate::pin::picture::restore_all()
                }
            });
            for (label, w) in app.webview_windows() {
                if label.starts_with("pin-") {
                    if restore {
                        let _ = w.set_ignore_cursor_events(false);
                    }
                    let _ = if show { w.show() } else { w.hide() };
                }
            }
        }
        "folder" => {
            let dir = state.settings.read().screenshot_dir.clone();
            let _ = crate::platform::open_directory(std::path::Path::new(&dir));
        }
        "screenshot" | "translate" | "color_picker" | "ocr" | "delay" => {
            if action == "delay" {
                let w = WebviewWindowBuilder::new(
                    &app,
                    "countdown",
                    WebviewUrl::App("tray.html".into()),
                )
                .inner_size(56., 56.)
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .visible(false)
                .focused(false)
                .focusable(false)
                .skip_taskbar(true)
                .always_on_top(true)
                .build()
                .map_err(|e| e.to_string())?;
                commands::disable_dwm_window_chrome(&w);
                let _ = w.set_ignore_cursor_events(true);
                if let Ok(Some(m)) = app.cursor_position().and_then(|p| app.monitor_from_point(p.x,p.y)) {
                    let a = m.work_area();
                    let _ = w.set_position(PhysicalPosition::new(
                        a.position.x + a.size.width as i32 - (76. * m.scale_factor()) as i32,
                        a.position.y + 20,
                    ));
                }
                let _ = w.show();
                for n in (1..=3).rev() {
                    let _ = w.emit("tick", n);
                    for _ in 0..40 {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        if unsafe { GetAsyncKeyState(27) } < 0 {
                            let _ = w.destroy();
                            return Ok(serde_json::Value::Null);
                        }
                    }
                }
                let _ = w.hide();
                let _ = w.destroy();
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
            commands::trigger_capture(&app, CaptureMode::from_str(&action))?;
        }
        _ => (),
    }
    Ok(serde_json::Value::Null)
}
