//! Isolated lifecycle trial. No tray, hotkey hooks, network, screen capture
//! or real clipboard. Copy the exe into a fresh temp folder with portable.flag.
use std::{
    sync::atomic::{AtomicU64, Ordering},
    thread::sleep,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, PhysicalSize, WebviewWindow};
use yeahshot_lib::{
    capture::{CaptureMode, CaptureReadyPayload, MonitorRegion},
    commands::{self, idle, AppState},
};

static ACK: AtomicU64 = AtomicU64::new(0);
static PAINT: AtomicU64 = AtomicU64::new(0);
#[tauri::command]
fn report(step: u64, info:Option<String>) {
 if let Some(text)=info{println!("TRIAL {text}");return;}
    ACK.store(step, Ordering::Release);
}
#[tauri::command]
fn reveal_overlay(session_id: u64) {
    PAINT.store(session_id, Ordering::Release);
}
fn wait(mut ready: impl FnMut() -> bool, msg: &str) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(8), "timeout {msg}");
        sleep(Duration::from_millis(10));
    }
}
fn check(win: &WebviewWindow, step: u64, condition: &str) {
    let script =
        format!(r#"if ({condition}) window.__TAURI_INTERNALS__.invoke("report",{{step:{step}}});"#);
    wait(
        || {
            if ACK.load(Ordering::Acquire) == step {
                return true;
            }
            win.eval(&script).unwrap();
            sleep(Duration::from_millis(35));
            false
        },
        condition,
    );
}
fn settings(app: &AppHandle, step: u64) -> WebviewWindow {
    let start = Instant::now();
    commands::present_settings(app);
    commands::present_settings(app);
    wait(
        || {
            app.get_webview_window("settings")
                .is_some_and(|w| w.is_visible().unwrap_or(false))
        },
        "open settings",
    );
    let win = app.get_webview_window("settings").unwrap();
    check(&win, step, "document.querySelector('textarea')");
    println!(
        "settings ready_ms={} step={step}",
        start.elapsed().as_millis()
    );
    win
}
fn close(win: WebviewWindow) {
    win.close().unwrap();
    wait(|| !win.is_visible().unwrap_or(false), "close");
}
fn overlay(app: &AppHandle, id: u64) {
    let (w, h) = (3840u32, 1080u32);
    let start = Instant::now();
    let payload = CaptureReadyPayload {
        gif_recording: false,
        id,
        mode: CaptureMode::Screenshot,
        width: w,
        height: h,
        origin_x: 0,
        origin_y: 0,
        scale_factor: 1.,
        cursor_x: 450,
        cursor_y: 360,
        glass_tier: "L2".into(),
        adaptive_glass: true,
        vlm_enabled: false,
        ai_phrase_align: true,
        nest_depth: 1,
        nested_hotkey: "Alt+F1".into(),
        prompt_template_id: "general".into(),
        color_format: "HEX".into(),
        target_lang: "auto".into(),
        monitors: vec![MonitorRegion {
            x: 0,
            y: 0,
            width: w,
            height: h,
            scale_factor: 1.,
            is_primary: true,
        }],
        detected_windows: vec![],
        auto_select_rect: None,
    };
    *app.state::<AppState>().active_frame.write() =
        Some(std::sync::Arc::new(yeahshot_lib::capture::CapturedFrame {
            id,
            selection_cache: Default::default(),
            origin_x: 0,
            origin_y: 0,
            width: w,
            height: h,
            primary_scale: 1.,
            rgba: vec![255; w as usize * h as usize * 4],
        }));
    *app.state::<AppState>().pending_payload.write() = Some(payload.clone());
    let win = commands::ensure_overlay_window(app).unwrap();
    win.set_size(PhysicalSize::new(w, h)).unwrap();
    win.emit_to("overlay", "capture-ready", &payload).unwrap();
    wait(
        || PAINT.load(Ordering::Acquire) == id,
        "synthetic overlay ready",
    );
    println!("overlay ready_ms={} id={id}", start.elapsed().as_millis());
}
fn stage(app: &AppHandle, label: &str) {
    println!("stage {label} windows={}", app.webview_windows().len());
}
fn exercise(app: AppHandle, keep: bool, delay: Duration, guards: bool) {
    stage(&app, "boot");
    sleep(Duration::from_secs(2));
    if std::env::args().any(|s| s == "--stress") {
        stage(&app, "cycling");
        for id in 1..=100 {
            overlay(&app, id);
            commands::hide_overlay(&app);
            *app.state::<AppState>().active_frame.write() = None;
            *app.state::<AppState>().pending_payload.write() = None;
        }
        stage(&app, "hidden");
        sleep(delay + Duration::from_secs(2));
        assert!(app.webview_windows().is_empty());
        stage(&app, "idle");
        sleep(Duration::from_secs(3));
        println!("PASS 100 synthetic frames");
        app.exit(0);
        return;
    }
    let win = settings(&app, 1);
    win.set_size(PhysicalSize::new(978u32, 728u32)).unwrap();
    sleep(Duration::from_millis(120));
    let size = win.inner_size().unwrap();
    let origin = win.outer_position().unwrap();
    if guards {
        // Close and reopen before the idle deadline.
        close(win);
        let win = settings(&app, 2);
        sleep(delay + Duration::from_millis(200));
        assert!(win.is_visible().unwrap());
        win.eval(r#"const el=document.querySelector("textarea"); Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype,"value").set.call(el,"synthetic-draft");el.dispatchEvent(new Event("input",{bubbles:true}));"#).unwrap();
        check(&win, 3, "document.querySelector('button[title=清空]')");
        win.eval("document.querySelectorAll('nav button')[1].click()").unwrap();
        check(&win, 21, "document.querySelector('input[type=text]')");
        win.eval(r#"const filter=document.querySelector("input[type=text]"); Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(filter,"synthetic-filter");filter.dispatchEvent(new Event("input",{bubbles:true}));"#).unwrap();
        check(&win, 22, "document.querySelector('input[type=text]').value==='synthetic-filter'");
        close(win);
        sleep(delay + Duration::from_millis(850));
        assert!(app.get_webview_window("settings").is_none(), "draft must survive actual teardown");
        let win = settings(&app, 4);
        check(
            &win,
            5,
            "document.querySelector('textarea').value==='synthetic-draft'",
        );
        win.eval("document.querySelectorAll('nav button')[1].click()").unwrap();
        check(&win, 23, "document.querySelector('input[type=text]')?.value==='synthetic-filter'");
        win.eval("document.querySelectorAll('nav button')[0].click()").unwrap();
        check(&win, 24, "document.querySelector('textarea').offsetWidth>0");
        println!("PASS reopen, draft and history filter retained");
        win.eval("document.querySelector('button[title=清空]').click()")
            .unwrap();
        check(&win, 6, "document.querySelector('textarea').value===''");
        close(win);
    } else {
        close(win);
    }
    overlay(&app, 1);
    if guards {
        commands::hide_overlay(&app);
        sleep(delay + Duration::from_millis(200));
        assert!(app.get_webview_window("overlay").is_some());
        println!("PASS pending overlay retained");
    }
    if !guards { commands::hide_overlay(&app); } // guards must rely on the retry
    *app.state::<AppState>().active_frame.write() = None;
    *app.state::<AppState>().pending_payload.write() = None;
    stage(&app, "hidden");
    sleep(delay + Duration::from_secs(2));
    stage(&app, "idle");
    assert_eq!(app.webview_windows().len(), if keep { 1 } else { 0 });
    sleep(Duration::from_secs(3));
    stage(&app, "opening");
    let win = settings(&app, 7);
    assert_eq!(win.inner_size().unwrap(), size);
    assert_eq!(win.outer_position().unwrap(), origin);
    println!("PASS geometry restored");
    if guards {
        win.eval("document.querySelectorAll('nav button')[3].click()")
            .unwrap();
        check(&win, 18, "document.querySelector('nav') && document.querySelector('input[type=checkbox]')");
        win.eval(r#"(()=>{let button=[...document.querySelectorAll('button')].find(el=>el.innerText.includes('展开参数'));let input=[...document.querySelectorAll('label')].find(el=>el.innerText.includes('启用大模型'))?.querySelector('input');window.__TAURI_INTERNALS__.invoke('report',{step:0,info:document.body.innerText.slice(0,220)});if(button)button.click();else if(input&&!input.checked)input.click()})()"#).unwrap();
        check(&win, 8, "document.querySelector('input[type=password]')");
        win.eval(r#"const key=document.querySelector('input[type=password]');Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,"value").set.call(key,"synthetic-unsaved");key.dispatchEvent(new Event("input",{bubbles:true}));"#).unwrap();
        sleep(Duration::from_millis(100));
        win.eval("document.querySelectorAll('nav button')[0].click()")
            .unwrap();
        check(&win, 9, "document.querySelector('textarea')");
        close(win);
        sleep(delay + Duration::from_millis(700));
        let win = settings(&app, 10);
        win.eval("document.querySelectorAll('nav button')[3].click()")
            .unwrap();
        check(
            &win,
            11,
            "document.querySelector('input[type=password]')?.value==='synthetic-unsaved'",
        );
        println!("PASS unsaved field retained");
        close(win);
    } else {
        close(win);
    }
    overlay(&app, 2);
    if guards {
        let w = app.get_webview_window("overlay").unwrap();
        w.emit_to("overlay", "overlay-hidden", 1u64).unwrap();
        sleep(Duration::from_millis(180));
        check(
            &w,
            12,
            "document.querySelector('canvas[data-frame-id]')?.dataset.frameId==='2'",
        );
        // Delay the JS result even if the browser already read all bytes.
        w.eval(
            r#"window.fetch = ((orig) => async (url,opts) => {
            // Tauri also uses fetch for IPC. Only hold this one synthetic image.
            if (url !== "http://capture.localhost/frame/3") return orig(url,opts);
            const res=await orig(url,opts);
            const data=await res.arrayBuffer();
            window.testSignal=opts.signal;
            await new Promise(resolve=>window.finishFetch=resolve);
            return {ok:true,arrayBuffer:async()=>data};
        })(window.fetch.bind(window));"#,
        )
        .unwrap();
        let mut payload = app
            .state::<AppState>()
            .pending_payload
            .read()
            .clone()
            .unwrap();
        payload.id = 3;
        w.emit_to("overlay", "capture-ready", &payload).unwrap();
        check(&w, 13, "!!window.finishFetch");
        w.emit_to("overlay", "overlay-hidden", 3u64).unwrap();
        check(&w, 14, "window.testSignal.aborted");
        w.eval("window.finishFetch()").unwrap();
        sleep(Duration::from_millis(250));
        check(
            &w,
            15,
            "document.querySelector('canvas[data-frame-id]')?.dataset.frameId==='0'",
        );
        assert_eq!(PAINT.load(Ordering::Acquire), 2);
        println!("PASS stale hide ignored, late frame discarded");
    }
    stage(&app, "reopened");
    sleep(Duration::from_secs(2));
    println!("PASS explicit exit");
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
        "use a fresh isolated portable directory"
    );
    let keep = std::env::args().any(|s| s == "--keep");
    let guards = std::env::args().any(|s| s == "--guards");
    let delay = Duration::from_secs(if guards {
        1
    } else if std::env::args().any(|s| s == "--long") {
        30
    } else {
        4
    });
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = "com.yeahshot.idle-trial".into();
    for cfg in &mut context.config_mut().app.windows {
        cfg.create = false;
        cfg.center = false;
        cfg.x = Some(-20000.);
        cfg.y = Some(-20000.);
        cfg.skip_taskbar = true;
        cfg.focusable = false;
    }
    let mut state = AppState::new();
    state.idle = idle::IdleWindows::new(Some(delay), (!keep).then_some(delay));
    tauri::Builder::default()
        .manage(state)
        .register_uri_scheme_protocol("capture", |ctx, req| {
            if !req.uri().path().starts_with("/frame/") {
                return tauri::http::Response::builder()
                    .status(404)
                    .body(Vec::new())
                    .unwrap();
            }
            tauri::http::Response::builder()
                .header("Access-Control-Allow-Origin", "*")
                .header("Content-Type", "application/octet-stream")
                .header("Cache-Control", "no-store")
                .body(
                    ctx.app_handle()
                        .state::<AppState>()
                        .active_frame
                        .read()
                        .as_ref()
                        .unwrap()
                        .rgba
                        .clone(),
                )
                .unwrap()
        })
        .invoke_handler(tauri::generate_handler![
            report,
            reveal_overlay,
            commands::settings_ready,
            commands::get_settings,
            commands::query_history,
            commands::get_monitors_info,
            commands::get_hotkey_warnings,
            commands::get_runtime_glass_status,
            commands::set_hotkey_recording,
            commands::take_workbench_trigger,
            commands::get_pending_capture,
            commands::cancel_translation,
            idle::take_idle_draft,
            idle::release_clean_settings
        ])
        .on_window_event(yeahshot_lib::handle_window_event)
        .setup(move |a| {
            let app = a.handle().clone();
            std::thread::spawn(move || {
                let handle = app.clone();
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    exercise(app, keep, delay, guards)
                }))
                .is_err()
                {
                    handle.exit(1)
                }
            });
            Ok(())
        })
        .build(context)
        .unwrap()
        .run(|_, event| yeahshot_lib::keep_tray_alive(event));
}
