//! Hidden WebView2 integration check. Run a copy in a fresh portable folder.
//! Synthetic frames only. No hotkeys, system clipboard or desktop reads.
use std::sync::{atomic::Ordering, Arc};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use yeahshot_lib::{
    capture::{CaptureMode, CaptureReadyPayload, CapturedFrame},
    commands::{self, AppState},
    shared_frame,
};

fn wait_for(label: &str, condition: impl Fn() -> bool) {
    let t = Instant::now();
    while !condition() {
        assert!(t.elapsed() < Duration::from_secs(8), "timeout {label}");
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("{label} {}ms", t.elapsed().as_millis());
}

fn frame(id: u64) -> Arc<CapturedFrame> {
    Arc::new(CapturedFrame {
        id,
        width: 640,
        height: 360,
        origin_x: 0,
        origin_y: 0,
        primary_scale: 1.,
        selection_cache: Default::default(),
        rgba: [id as u8, 51, 72, 255].repeat(640 * 360),
    })
}

fn payload(id: u64, nest_depth: u8) -> CaptureReadyPayload {
    CaptureReadyPayload {
        gif_recording:false,
        id,
        nest_depth,
        width: 640,
        height: 360,
        origin_x: 0,
        origin_y: 0,
        scale_factor: 1.,
        cursor_x: 20,
        cursor_y: 20,
        mode: CaptureMode::Screenshot,
        glass_tier: "L1".into(),
        adaptive_glass: false,
        vlm_enabled: false,
        ai_phrase_align: false,
        nested_hotkey: "Alt+F1".into(),
        prompt_template_id: "general".into(),
        color_format: "HEX".into(),
        target_lang: "auto".into(),
        monitors: vec![],
        detected_windows: vec![],
        auto_select_rect: None,
    }
}

// Do not actually show the root window. Child acknowledgements use production.
#[tauri::command]
fn reveal_overlay(app: tauri::AppHandle, state: tauri::State<'_, AppState>, session_id: u64) {
    if session_id == 1 {
        state.revealed_session_id.store(1, Ordering::SeqCst);
    } else {
        commands::reveal_overlay(app, state, session_id).unwrap();
    }
}

fn main() {
    let dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    assert!(dir.join("portable.flag").is_file() && !dir.join("data").exists());
    let mut context = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    context.config_mut().identifier = "com.yeahshot.layer-trial".into();
    let state = AppState::new();
    state.settings.write().incognito_mode = true;
    *state.active_frame.write() = Some(frame(1));
    *state.pending_payload.write() = Some(payload(1, 1));
    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            reveal_overlay, commands::cancel_translation, commands::get_pending_capture,
            commands::cancel_capture, commands::pop_nested_capture,
            commands::save_selection_image, shared_frame::post_capture_frame
        ])
        .setup(move |app| {
            let window = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))
                .data_directory(dir.join("web"))
                .visible(false).focused(false).focusable(false).skip_taskbar(true).build()?;
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let state = handle.state::<AppState>();
                let ready = |id| state.revealed_session_id.load(Ordering::SeqCst) == id;
                let active = || state.active_frame.read().as_ref().map(|f| f.id);
                wait_for("root", || ready(1));
                let stale = tauri::async_runtime::block_on(
                    commands::ocr_selection(handle.state(), 999, 0, 0, 8, 8),
                );
                assert!(matches!(stale, Err(ref e) if e.contains("截图已切换")));
                println!("stale_ocr=blocked");
                for id in 2..=4 {
                    let parent = state.active_frame.write().replace(frame(id)).unwrap();
                    assert_eq!(parent.id, 1);
                    state.frame_stack.write().push(parent);
                    window.emit_to("overlay", "nested-capture-ready", payload(id, 2)).unwrap();
                    wait_for("child", || ready(id));
                    assert!(!window.is_visible().unwrap());
                    assert!(!commands::cancel_capture(handle.clone(), handle.state(), 1));
                    assert!(!commands::pop_nested_capture(handle.state(), id, 99));
                    if id < 4 {
                        window.eval("window.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'}))").unwrap();
                        wait_for("pop", || ready(1) && active() == Some(1));
                        assert!(!commands::pop_nested_capture(handle.state(), id, 1));
                        std::thread::sleep(Duration::from_millis(120));
                    }
                }
                let path = dir.join("synthetic.png");
                let name = path.to_string_lossy().to_string();
                assert!(commands::save_selection_image(handle.clone(), handle.state(),
                    0, 0, 20, 10, Some(name.clone()), 3).is_err());
                assert!(!path.exists());
                // Force a real create failure with history enabled. The
                // same session must remain usable for the following retry.
                state.settings.write().incognito_mode = false;
                let blocked = dir.join("directory.jpg");
                std::fs::create_dir(&blocked).unwrap();
                assert!(commands::save_selection_image(handle.clone(), handle.state(),
                    0, 0, 20, 10, Some(blocked.to_string_lossy().into_owned()), 4).is_err());
                assert_eq!(active(), Some(4));
                assert!(state.history.query(None, "", false, 10).0.is_empty());
                let args = serde_json::json!({"sessionId":4,"x":0,"y":0,"width":20,"height":10,"customPath":name});
                window.eval(format!("window.__TAURI_INTERNALS__.invoke('save_selection_image',{args})")).unwrap();
                wait_for("save", || active() == Some(1) && ready(1));
                let items = state.history.query(None, "", false, 10).0;
                assert_eq!(items.len(), 1);
                assert_eq!(items[0].saved_path, name);
                println!("failed_save_history=0 retry_history=1");
                let img = image::open(path).unwrap().to_rgba8();
                assert_eq!(img.dimensions(), (20, 10));
                assert!(img.pixels().all(|p| p.0 == [4, 51, 72, 255]));
                // Stage the restored parent, reject the former child and
                // verify that both the snapshot and its saved file survive eviction.
                state.settings.write().incognito_mode = true;
                assert!(commands::stage_selection_clip(handle.state(), 0, 0, 20, 10, None, 4).is_err());
                let first = commands::stage_selection_clip(handle.state(), 0, 0, 20, 10, None, 1).unwrap();
                let snapshot = state.staged_clips.read()[0].clone();
                let staged = dir.join("collected.png");
                commands::save_staged_clip(handle.state(), first.id.clone(), Some(staged.to_string_lossy().into_owned())).unwrap();
                let second = commands::stage_selection_clip(handle.state(), 0, 0, 12, 8, None, 1).unwrap();
                assert_ne!(first.id, second.id);
                let collage = dir.join("collage.png");
                commands::stitch_staged_clips(handle.state(), "vertical".into(), "save".into(),
                    Some(collage.to_string_lossy().into_owned()), Some(false)).unwrap();
                let merged = image::open(collage).unwrap().into_rgba8();
                assert_eq!(merged.dimensions(), (52, 66));
                assert_eq!(merged.get_pixel(16, 16).0, [1, 51, 72, 255]);
                assert_eq!(merged.get_pixel(16, 42).0, [11, 18, 32, 255]);
                assert_eq!(merged.get_pixel(20, 42).0, [1, 51, 72, 255]);
                for _ in 0..7 {
                    commands::stage_selection_clip(handle.state(), 0, 0, 8, 8, None, 1).unwrap();
                }
                let remaining = commands::get_staged_clips(handle.state());
                assert_eq!(remaining.len(), 8);
                assert!(!remaining.iter().any(|c| c.id == first.id));
                assert_eq!(Arc::strong_count(&snapshot), 1);
                assert_eq!(std::fs::read(staged).unwrap(), snapshot.png_bytes);
                assert_eq!(image::load_from_memory(&snapshot.png_bytes).unwrap().into_rgba8().as_raw(), &snapshot.rgba);
                state.staged_clips.write().clear();
                println!("staging=pass count=8 eviction=pass collage=pass");
                window.eval("window.__TAURI_INTERNALS__.invoke('cancel_capture',{sessionId:1})").unwrap();
                wait_for("cancel", || active().is_none() && state.frame_stack.read().is_empty());
                println!("layers=pass stale_save=blocked pixels=200");
                handle.exit(0);
            });
            Ok(())
        })
        .run(context).unwrap();
}
