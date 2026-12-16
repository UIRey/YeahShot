//! Standalone Windows integration probe. Use only in a fresh directory with
//! portable.flag. No hotkey hooks or clipboard. Two non-activating, clipped
//! WebViews and synthetic markers. Screen pixels are never written to logs.
use yeahshot_lib::{
    capture::CaptureMode,
    commands::{self, AppState},
    shared_frame,
};
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    thread::sleep,
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};
use windows::Win32::{
    Foundation::HWND,
    Graphics::{Dwm::DwmFlush, Gdi::*},
    UI::WindowsAndMessaging::*,
};
static PAINT: AtomicU64 = AtomicU64::new(0);
const POS: (i32, i32) = (98, 32);
#[tauri::command]
fn reveal_overlay(session_id: u64, state: tauri::State<'_, AppState>) {
    if state
        .active_frame
        .read()
        .as_ref()
        .is_some_and(|f| f.id == session_id)
    {
        state
            .revealed_session_id
            .store(session_id, Ordering::SeqCst);
        PAINT.store(session_id, Ordering::Release);
    }
}
fn marker(x: i32, y: i32) -> bool {
    unsafe {
        let dc = GetDC(HWND::default());
        let a = GetPixel(dc, x + 4, y + 6).0;
        let b = GetPixel(dc, x + 18, y + 6).0;
        let _ = ReleaseDC(HWND::default(), dc);
        let rb = |v: u32| (v & 255) as i32 - ((v >> 16) & 255) as i32;
        rb(a) - rb(b) > 220
    }
}
fn flush() {
    unsafe {
        DwmFlush().unwrap();
    }
}
fn clip(win: &WebviewWindow) {
    win.set_ignore_cursor_events(true).unwrap();
    unsafe {
        let clip = CreateRectRgn(0, 0, 24, 16);
        assert!(!clip.is_invalid());
        assert_ne!(SetWindowRgn(HWND(win.hwnd().unwrap().0), clip, false), 0);
    }
}
fn display(win: &WebviewWindow) {
    // Tauri caches visibility for hide(). Keep it in sync with the HWND.
    win.show().unwrap();
    unsafe {
        SetWindowPos(
            HWND(win.hwnd().unwrap().0),
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        )
        .unwrap();
    }
}
#[track_caller]
fn wait_for(mut predicate: impl FnMut() -> bool) {
    let begin = Instant::now();
    while !predicate() {
        assert!(
            begin.elapsed() < Duration::from_secs(4),
            "condition timed out"
        );
        sleep(Duration::from_millis(1));
    }
}
fn exercise(app: AppHandle, settings: WebviewWindow, overlay: WebviewWindow) {
    let rounds: usize = std::env::args()
        .nth(1)
        .unwrap_or("3".into())
        .parse()
        .unwrap();
    let state = app.state::<AppState>();
    sleep(Duration::from_millis(2200));
    settings.eval(r#"const patch=document.createElement("div"); patch.style.cssText="pointer-events:none;position:fixed;z-index:2147483647;left:0;top:0;width:24px;height:16px;background:linear-gradient(to right,#df4010 50%,#1040df 50%)";document.body.appendChild(patch);"#).unwrap();
    sleep(Duration::from_millis(150));
    let foreground = unsafe { GetForegroundWindow() };
    for i in 0..rounds {
        for mode in if i % 2 == 0 {
            ["old", "sync", "trigger"]
        } else {
            ["trigger", "sync", "old"]
        } {
            if mode != "trigger" {
                display(&settings);
                wait_for(|| {
                    flush();
                    marker(POS.0, POS.1)
                });
            }
            assert!(!marker(0, 0));
            let t = Instant::now();
            if mode == "trigger" {
                // Same entry as the worker after hotkey dispatch, no input injection.
                commands::trigger_capture(&app, CaptureMode::Screenshot).unwrap();
            } else {
                let handle = app.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                app.run_on_main_thread(move || {
                    if mode == "old" {
                        handle
                            .get_webview_window("settings")
                            .unwrap()
                            .hide()
                            .unwrap();
                        sleep(Duration::from_millis(120));
                        commands::trigger_capture(&handle, CaptureMode::Screenshot).unwrap();
                    } else {
                        commands::start_capture(handle, "screenshot".into()).unwrap();
                    }
                    tx.send(()).unwrap();
                })
                .unwrap();
                rx.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            let dispatch = t.elapsed().as_micros();
            let frozen = state.active_frame.read().clone().unwrap();
            let at = |x: i32| {
                let pos = ((POS.1 + 6 - frozen.origin_y) as usize * frozen.width as usize
                    + (POS.0 + x - frozen.origin_x) as usize)
                    * 4;
                frozen.rgba[pos] as i32 - frozen.rgba[pos + 2] as i32
            };
            let included = at(4) - at(18) > 220;
            assert!(!included, "settings marker in frozen desktop mode={mode} round={i}");
            wait_for(|| PAINT.load(Ordering::Acquire) == frozen.id);
            let painted = t.elapsed().as_micros();
            display(&overlay);
            wait_for(|| {
                flush();
                marker(0, 0)
            });
            let seen = t.elapsed().as_micros();
            assert_ne!(
                unsafe { GetForegroundWindow() },
                HWND(overlay.hwnd().unwrap().0)
            );
            let weak = Arc::downgrade(&frozen);
            let session_id = frozen.id;
            drop(frozen);
            assert!(commands::cancel_capture(app.clone(), app.state(), session_id));
            wait_for(|| {
                flush();
                !marker(0, 0)
            });
            wait_for(|| weak.upgrade().is_none());
            println!("mode={mode} i={i} dispatch={dispatch} painted={painted} seen={seen} settings_visible={included} released=true");
            sleep(Duration::from_millis(80));
        }
    }
    // Supersede a nested request before its deferred screen read.
    commands::trigger_capture(&app, CaptureMode::Screenshot).unwrap();
    let old = state.active_frame.read().as_ref().unwrap().id;
    wait_for(|| PAINT.load(Ordering::Acquire) == old);
    commands::trigger_nested_capture(&app).unwrap();
    assert!(commands::cancel_capture(app.clone(), app.state(), old));
    sleep(Duration::from_millis(520));
    assert!(
        state.frame_stack.read().is_empty()
            && state.active_frame.read().is_none()
            && state.pending_payload.read().is_none()
    );
    assert!(!overlay.is_visible().unwrap());
    println!(
        "nested_cancel=pass foreground_unchanged={}",
        unsafe { GetForegroundWindow() } == foreground
    );
    app.exit(0);
}
fn main() {
    let dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    assert!(
        dir.join("portable.flag").is_file() && !dir.join("data").exists(),
        "fresh portable folder required"
    );
    unsafe {
        assert_eq!(
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN)
            ),
            (0, 0)
        );
    }
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = "com.yeahshot.capture-flow-trial".into();
    context.config_mut().app.windows.clear();
    tauri::Builder::default()
        .manage(AppState::new())
        .register_uri_scheme_protocol("capture", |ctx, req| {
            let state = ctx.app_handle().state::<AppState>();
            let frame = state.active_frame.read().clone();
            let frame = frame.filter(|f| req.uri().path() == format!("/frame/{}", f.id));
            tauri::http::Response::builder()
                .status(if frame.is_some() { 200 } else { 404 })
                .header("Access-Control-Allow-Origin", "*")
                .header("Content-Type", "application/octet-stream")
                .body(frame.map_or_else(Vec::new, |f| f.rgba.clone()))
                .unwrap()
        })
        .invoke_handler(tauri::generate_handler![
            reveal_overlay,
            commands::get_settings,
            commands::get_hotkey_warnings,
            commands::get_runtime_glass_status,
            commands::get_monitors_info,
            commands::get_pending_capture,
            commands::take_workbench_trigger,
            commands::cancel_translation,
            shared_frame::post_capture_frame
        ])
        .setup(move |a| {
            let make = |name: &str, page: &str| {
                WebviewWindowBuilder::new(a, name, WebviewUrl::App(page.into()))
                    .data_directory(dir.join("web"))
                    .visible(false)
                    .focused(false)
                    .focusable(false)
                    .decorations(false)
                    .shadow(false)
                    .skip_taskbar(true)
                    .always_on_top(true)
                    .resizable(false)
            };
            let settings = make("settings", "index.html").build()?;
            settings.set_size(PhysicalSize::new(960u32, 700u32))?;
            settings.set_position(PhysicalPosition::new(POS.0, POS.1))?;
            let overlay = make("overlay", "overlay.html")
                .transparent(true)
                .initialization_script(
                    r#"
                const put=CanvasRenderingContext2D.prototype.putImageData;
                CanvasRenderingContext2D.prototype.putImageData=function(...args){
                    put.apply(this,args);
                    if(this.canvas.hasAttribute('data-frame-id')){
                        this.fillStyle='#ff3000';this.fillRect(0,0,12,16);
                        this.fillStyle='#0030ff';this.fillRect(12,0,12,16);
                    }
                };"#,
                )
                .build()?;
            clip(&settings);
            clip(&overlay);
            let handle = a.handle().clone();
            std::thread::spawn(move || exercise(handle, settings, overlay));
            Ok(())
        })
        .run(context)
        .unwrap();
}
