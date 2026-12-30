mod glass;
mod clipboard;mod popup;
pub mod board;
mod capture;
pub mod commands;
pub mod platform;
pub mod shared_frame;
pub mod diagnostics;
pub mod gif_rec;
#[cfg(windows)]
mod guide;
mod image_util;
pub mod layout;
pub mod ocr;
pub mod pin;
pub mod redact;
pub mod security;
pub mod segment;
pub mod stitch;
pub mod storage;
pub mod translate;


use commands::AppState;
use tauri::http::{header, Response, StatusCode};

use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;

pub fn handle_window_event(window: &tauri::Window, event: &WindowEvent) {
    if window.label() == "settings" && matches!(event, WindowEvent::Focused(false) | WindowEvent::Destroyed) {
        capture::hotkey_hook::set_recording_paused(false);
    }
    if let WindowEvent::Destroyed = event {
        glass::release(window.label());
        commands::matting::release(window.label());
        #[cfg(windows)]
        if window.label() == "overlay" { shared_frame::clear_slot(); }
        #[cfg(windows)]
        let handle = window.hwnd().ok().map(|h| h.0 as isize);
        #[cfg(not(windows))]
        let handle: Option<isize> = None;
        commands::window_destroyed_with_handle(window.app_handle(), window.label(), handle);
    }
    if matches!(window.label(),"tray-menu"|"clipboard-popup")&&matches!(event,WindowEvent::Focused(false)){popup::blur(window.app_handle(),window.label());}
    if window.label() == "text-float" {
        if let WindowEvent::Resized(size) = event {
            if size.width > 0
                && size.height > 0
                && window.is_visible().unwrap_or(false)
                && !window.is_minimized().unwrap_or(false)
            {
                let sf = window.scale_factor().unwrap_or(1.0).max(1.0);
                let lw = (size.width as f64 / sf).round() as u32;
                let lh = (size.height as f64 / sf).round() as u32;
                commands::text_task::remember_window_size(window.app_handle(), lw, lh);
            }
        }
    }
    // Hide first. Only an idle, clean session may be released later.
    if window.label() == "settings" || window.label() == "overlay" {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            if window.label() == "settings" && window.hide().is_ok() {
                commands::controls::restore(window.app_handle());
                commands::disarm_settings(window.app_handle());
                let _ = window.emit("settings-hidden", ());
                commands::idle::hidden(window.app_handle(), commands::idle::Surface::Settings);
            }
            if window.label() == "overlay" {
                commands::hide_overlay(window.app_handle());
                let state = window.app_handle().state::<AppState>();
                state.cancel_active_translation();
                *state.active_frame.write() = None;
                state.frame_stack.write().clear();
                *state.pending_payload.write() = None;
            }
        }
    }
}

pub fn keep_tray_alive(event: tauri::RunEvent) {
    // Tauri requests a normal exit when the last WebView closes.
    // Explicit quit/restart requests carry an exit code and must pass.
    if let tauri::RunEvent::ExitRequested { code: None, api, .. } = event {
        api.prevent_exit();
    }
}

fn handle_run_event(app: &tauri::AppHandle, event: tauri::RunEvent) {
    match event {
        tauri::RunEvent::ExitRequested { code: None, api, .. } => {
            api.prevent_exit();
        }
        tauri::RunEvent::ExitRequested { code: Some(_), .. } | tauri::RunEvent::Exit => {
            if let Some(state) = app.try_state::<AppState>() {
                let _ = state
                    .history
                    .flush_pending(std::time::Duration::from_secs(5));
            }
        }
        _ => {}
    }
}

// Only upgrade the old, argument-free entry pointing at this installed binary.
// Preserve custom arguments and the user's Task Manager enable/disable choice.
fn migrate_tray_startup() {
    if storage::is_portable_mode() { return; }
    let Ok(exe) = std::env::current_exe() else { return; };
    let Ok(key) = windows_registry::CURRENT_USER.options().read().write()
        .open(r"Software\Microsoft\Windows\CurrentVersion\Run") else { return; };
    let Ok(command) = key.get_string("YeahShot") else { return; };
    let expected = format!("\"{}\"", exe.display());
    if command.eq_ignore_ascii_case(&expected) {
        if let Err(err) = key.set_string("YeahShot", format!("{expected} --tray")) {
            tracing::warn!("Could not migrate tray startup: {err}");
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("yeahshot=debug,info")
        .try_init();

    diagnostics::append_log(
        "INFO",
        &format!(
            "YeahShot v{} starting (portable={})",
            env!("CARGO_PKG_VERSION"),
            storage::is_portable_mode()
        ),
    );

    // Default to native first selection. Only explicit prewarming keeps the editor alive.
    let fast_idle = std::env::args_os().any(|s| s == "--release-idle");
    let keep_overlay = std::env::args_os().any(|s| s == "--keep-overlay");
    let delay = std::time::Duration::from_secs(if fast_idle {5} else {15});
    let mut state = AppState::new();
    // Native pins may open before the first WebView on tray-only startup.
    commands::LIGHT_UI.store(popup::light_theme(), std::sync::atomic::Ordering::Relaxed);
    state.idle = commands::idle::IdleWindows::new(Some(delay), (!keep_overlay).then_some(delay));
    let tray_only = std::env::args_os().skip(1).any(|s| s == "--tray");
    let mut context = tauri::generate_context!();
    if tray_only {
        for config in &mut context.config_mut().app.windows {
            if config.label == "settings" { config.create = false; }
        }
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            commands::present_settings(app);
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--tray"]),
        ))
        .manage(state)
        // Binary protocol for capture frames, pinned images and history thumbnails.
        .register_asynchronous_uri_scheme_protocol("capture", |ctx, request,responder| {
            let path=request.uri().path();
            if path.starts_with("/gif-strip/")||path.starts_with("/gif-frame/"){
                let mut parts=path.trim_start_matches('/').split('/');
                let strip=parts.next()==Some("gif-strip");
                let ver=parts.next().and_then(|s|s.parse::<u64>().ok());
                let idx=parts.next().and_then(|s|s.parse::<usize>().ok());
                let state=ctx.app_handle().state::<AppState>();
                let pair=state.gif_rec.read().as_ref().filter(|s|Some(s.preview_version)==ver).and_then(|s|Some((s.timeline.clone()?,s.encoded_gif.clone()?)));
                tauri::async_runtime::spawn_blocking(move||{
                    let bytes=pair.and_then(|(t,data)|if strip{t.strip.get(idx?).cloned()}else{t.frame(data,idx?)});
                    responder.respond(Response::builder().status(if bytes.is_some(){200}else{404}).header(header::CONTENT_TYPE,"image/jpeg").header(header::ACCESS_CONTROL_ALLOW_ORIGIN,"*").header("Cache-Control","no-store").body(bytes.unwrap_or_default()).unwrap());
                });return
            }
            let uri = request.uri().path();
            let app_handle = ctx.app_handle().clone();

            // Offload disk I/O & LOD decode/resize endpoints onto the blocking thread pool so
            // multi-image Board / History / Clipboard loads parallelize across all CPU cores
            // without ever stalling WebView2's custom protocol pump.
            if let Some(rest) = uri.strip_prefix("/staged/") {
                let (stage_id, lod) = match rest.split_once('/') {
                    Some((id, "low")) => (id.to_string(), board::BoardLod::Low),
                    Some((id, "mid")) => (id.to_string(), board::BoardLod::Mid),
                    Some((id, "full")) => (id.to_string(), board::BoardLod::Full),
                    _ => {
                        let q = request.uri().query().unwrap_or("");
                        let l = if q.contains("lod=low") {
                            board::BoardLod::Low
                        } else if q.contains("lod=mid") || q.contains("preview=1") {
                            board::BoardLod::Mid
                        } else {
                            board::BoardLod::Full
                        };
                        (rest.to_string(), l)
                    }
                };
                tauri::async_runtime::spawn_blocking(move || {
                    let state = app_handle.state::<AppState>();
                    let incognito = state.settings.read().incognito_mode;
                    let resp = if let Some((bytes, mime)) =
                        state.board_for(incognito).read_media_bytes(&stage_id, lod, incognito)
                    {
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, mime)
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .header("Cache-Control", if incognito { "no-store" } else { "private, max-age=31536000, immutable" })
                            .body(bytes)
                            .unwrap()
                    } else if let Some(clip) =
                        state.staged_clips.read().iter().find(|c| c.id == stage_id)
                    {
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, "image/png")
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .header("Cache-Control", "no-store")
                            .body(clip.png_bytes.clone())
                            .unwrap()
                    } else {
                        Response::builder()
                            .status(StatusCode::NOT_FOUND)
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .body(Vec::new())
                            .unwrap()
                    };
                    responder.respond(resp);
                });
                return;
            }
            if let Some(hist_id) = uri.strip_prefix("/history-original/") {
                let hist_id = hist_id.to_string();
                tauri::async_runtime::spawn_blocking(move || {
                    let state = app_handle.state::<AppState>();
                    let resp = if let Some(bytes) = state.history.read_full_image_bytes(&hist_id) {
                        let mime = if bytes.starts_with(b"GIF8") {
                            "image/gif"
                        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
                            "image/jpeg"
                        } else if bytes.starts_with(b"RIFF") {
                            "image/webp"
                        } else {
                            "image/png"
                        };
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, mime)
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .header("Cache-Control", "no-store")
                            .body(bytes)
                            .unwrap()
                    } else {
                        Response::builder()
                            .status(StatusCode::NOT_FOUND)
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .body(Vec::new())
                            .unwrap()
                    };
                    responder.respond(resp);
                });
                return;
            }
            if let Some(hist_id) = uri.strip_prefix("/history/") {
                let hist_id = hist_id.to_string();
                tauri::async_runtime::spawn_blocking(move || {
                    let state = app_handle.state::<AppState>();
                    let resp = if let Some(jpg) = state.history.read_thumbnail_bytes(&hist_id) {
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, "image/jpeg")
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .header("Cache-Control", "max-age=3600")
                            .body(jpg)
                            .unwrap()
                    } else {
                        Response::builder()
                            .status(StatusCode::NOT_FOUND)
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .body(Vec::new())
                            .unwrap()
                    };
                    responder.respond(resp);
                });
                return;
            }
            for (prefix, folder, ext, mime) in [
                ("/clipboard-thumb/", "thumbs", "jpg", "image/jpeg"),
                ("/clipboard-image/", "images", "png", "image/png"),
            ] {
                if let Some(id) = uri
                    .strip_prefix(prefix)
                    .filter(|id| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    if matches!(ctx.webview_label(), "settings" | "clipboard-popup") {
                        let id = id.to_string();
                        tauri::async_runtime::spawn_blocking(move || {
                            let resp = if let Ok(data) = std::fs::read(
                                clipboard::store::root().join(format!("{folder}/{id}.{ext}")),
                            ) {
                                Response::builder()
                                    .header(header::CONTENT_TYPE, mime)
                                    .header("Cache-Control", "max-age=3600")
                                    .body(data)
                                    .unwrap()
                            } else {
                                Response::builder()
                                    .status(StatusCode::NOT_FOUND)
                                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                                    .body(Vec::new())
                                    .unwrap()
                            };
                            responder.respond(resp);
                        });
                        return;
                    }
                }
            }

            let response=(||{
            let app = ctx.app_handle();
            let state = app.state::<AppState>();

            if let Some(label)=uri.strip_prefix("/glass-backdrop/").and_then(|x|x.split('/').next()).filter(|l|*l==ctx.webview_label()){
                if let Some(r)=glass::response(label){return r}
            }
            if let Some(id_str) = uri.strip_prefix("/frame/") {
                if let Ok(req_id) = id_str.parse::<u64>() {
                    if let Some(frame) = state.active_frame.read().as_ref() {
                        if frame.id == req_id {
                            capture::perf::mark_frame_transferred(req_id);
                            return Response::builder()
                                .status(StatusCode::OK)
                                .header(header::CONTENT_TYPE, "application/octet-stream")
                                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                                .header("Cache-Control", "no-store")
                                .body(frame.rgba.clone())
                                .unwrap();
                        }
                    }
                }
            } else if let Some(pin_id) = uri.strip_prefix("/pin/") {
                if let Some(pin) = state.pins.read().get(pin_id) {
                    return Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "application/octet-stream")
                        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                        .header("Cache-Control", "no-store")
                        .body(pin.rgba.clone())
                        .unwrap();
                }
            } else if uri.starts_with("/gif-preview/") {
                if let Some(sess) = state.gif_rec.read().as_ref() {
                    if let Some(gif_bytes) = sess.encoded_gif.as_ref().filter(|_|uri.strip_prefix("/gif-preview/").and_then(|v|v.parse().ok())==Some(sess.preview_version)) {
                        return Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, "image/gif")
                            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                            .header("Cache-Control", "no-store")
                            .body(gif_bytes.as_ref().clone())
                            .unwrap();
                    }
                }
            } else if uri.starts_with("/stitch-preview/") {
                if let Some(sess) = state.stitch.read().as_ref() {
                    return Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "image/jpeg")
                        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                        .header("Cache-Control", "no-store")
                        .body(sess.preview_jpeg_bytes().to_vec())
                        .unwrap();
                }
            }

            Response::builder()
                .status(StatusCode::NOT_FOUND)
                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                .body(Vec::new())
                .unwrap()
            })();responder.respond(response);
        })
        .setup(move |app| {
            let handle = app.handle();

            if let Some(win)=handle.get_webview_window("settings"){commands::sync_titlebar(&win);}
            if !tray_only {
                commands::settings_watchdog(handle);
            }
            if keep_overlay {
                let _ = commands::ensure_overlay_window(handle);
            }

            // Background idle sweeper: automatically releases PP-OCRv4 ONNX memory after configured inactivity
            let sweeper_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    let idle_secs = sweeper_handle
                        .state::<AppState>()
                        .settings
                        .read()
                        .ocr_idle_unload_secs;
                    ocr::unload_if_idle(idle_secs);
                    let cache_idle = std::time::Duration::from_secs(120);
                    segment::unload_if_idle(cache_idle);
                    translate::sweep_caches(cache_idle);
                }
            });

            let settings = app.state::<AppState>().settings.read().clone();
            if settings.autostart { migrate_tray_startup(); }
            let warnings = commands::register_all_hotkeys(handle, &settings);
            for w in &warnings {
                tracing::warn!("{w}");
                diagnostics::append_log("WARN", w);
            }

            clipboard::watcher::start(handle.clone());
            let mut tray_builder=TrayIconBuilder::with_id("main-tray")
                .tooltip(if settings.incognito_mode{"YeahShot · 无痕模式"}else{"YeahShot — 截图与翻译助手"})
                .on_tray_icon_event(|tray,event|{
                    if let TrayIconEvent::Click{button:MouseButton::Right,button_state:MouseButtonState::Up,..}=event{popup::native_tray(tray.app_handle());}

                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        commands::present_settings(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            tray_builder.build(app)?;
            std::thread::spawn(commands::matting::worker::preload);

            Ok(())
        })
        .on_window_event(handle_window_event)
        .invoke_handler(tauri::generate_handler![
            commands::idle::release_clean_settings,
            commands::idle::take_idle_draft,
            commands::get_pending_capture,
            commands::reveal_overlay,
            commands::set_region_scan_paused,
            shared_frame::post_capture_frame,
            shared_frame::release_capture_mapping,
            commands::start_capture,
            commands::capture_hotkey,
            commands::trigger_nested_capture_cmd,
            commands::cancel_capture,
            commands::pop_nested_capture,
            commands::copy_staged_png,
            commands::get_staged_clips,
            commands::copy_staged_clip,
            commands::save_staged_clip,
            commands::save_all_staged_clips,
            commands::remove_staged_clip,
            commands::clear_staged_clips,
            commands::stage_selection_clip,
            commands::stitch_staged_clips,
            board::get_board_state,
            board::library::board_library,
            board::save_board_layout,
            board::rename_board,
            board::open_board,
            board::hide_board,
            board::set_board_always_on_top,
            board::set_board_hide_on_capture,
            board::remove_board_items,
            board::clear_board,
            board::add_external_images_to_board,
            board::add_media_bytes_to_board,
            board::add_text_to_board,
            board::add_url_to_board,
            board::add_history_item_to_board,
            board::add_clipboard_item_to_board,
            board::paste_clipboard_to_board,
            board::send_history_to_board,
            board::copy_board_item,
            board::save_board_item,
            board::save_board_items,
            board::pin_board_item,
            board::ocr_board_item,
            commands::matting::matting_board_item,
            commands::matting::matting_batch_item,
            commands::matting::crop_board_image,
            commands::matting::matting_close,
            board::compose_board_collage,
            commands::cancel_translation,
            commands::copy_selection_image,
            commands::copy_annotated_png,
            commands::copy_annotated_bytes,
            commands::save_selection_image,
            commands::save_annotated_png,
            commands::save_annotated_bytes,
            commands::create_pin_window,
            commands::get_pin_data,
            commands::close_pin_window,
            commands::copy_pin_image,
            commands::send_pin_to_board,
            commands::save_pin_image,
            commands::fetch_remote_image_data_url,
            commands::set_pin_click_through,
            commands::open_search_popup,
            commands::open_external_url,
            commands::translate_text_snippet,
            commands::explain_text_snippet,
            commands::ocr_selection,
            commands::translate_selection,
            commands::read_clipboard_content,
            commands::translate_plain_text,
            commands::translate_image_file,
            commands::translate_image_base64,
            commands::test_api_connection,
            commands::test_vlm_connection,
            commands::copy_text,
            commands::record_color_history,
            commands::query_history,
            commands::toggle_history_favorite,
            commands::delete_history_item,
            commands::clear_history,
            commands::copy_history_thumbnail,
            commands::save_history_original,
            commands::set_hotkey_recording,
            commands::save_model_profile,
            commands::activate_model_profile,
            commands::delete_model_profile,
            commands::report_runtime_glass,
            commands::get_runtime_glass_status,
            commands::get_capture_perf_summary,
            commands::export_diagnostics,
            commands::open_logs_folder,
            commands::settings_ready,
            commands::sync_appearance,
            commands::get_settings,clipboard::list_clipboard_entries,clipboard::search_clipboard_entries,clipboard::clipboard_action,popup::panel_action,popup::tray_height,popup::take_tab,
            commands::get_hotkey_warnings,
            commands::save_settings,
            commands::update_color_format,
            commands::get_monitors_info,
            commands::get_ocr_models_status,
            commands::set_ocr_tier,
            commands::download_ocr_model,
            commands::cancel_ocr_model_download,
            commands::delete_ocr_model,
            commands::unload_ocr_engine,
            commands::show_settings_window,
            commands::take_workbench_trigger,
            commands::lookup_bilingual_selection,
            commands::align_bilingual_phrases,
            commands::start_stitch_session,
            commands::get_stitch_status,
            commands::assist::stitch_quality,
            commands::assist::stitch_step,
            commands::assist::stitch_detail,
            commands::toggle_stitch_pause,
            commands::stitch_manual_capture,
            commands::stitch_undo,
            commands::cancel_stitch,
            commands::save_stitch_recording,
            commands::finish_stitch,
            commands::controls::board_reference,
            commands::controls::clip_reference,
            commands::controls::take_board_focus,
            commands::start_gif_session,
            commands::get_gif_status,
            commands::update_gif_config,
            commands::begin_gif_recording,
            commands::toggle_gif_pause,
            commands::gif_continue_in_tray,
            commands::stop_gif_recording,
            commands::rerecord_gif_session,
            commands::finish_gif_session,commands::dismiss_gif,
            commands::cancel_gif_session,
            commands::detect_sensitive_regions,
            commands::inpaint_eraser_stroke,
            commands::text_task::start_text_task,
            commands::matting::prepare_matting, commands::matting::install_matting, commands::matting::cancel_matting_install, commands::matting::start_matting, commands::matting::matting_source,
            commands::matting::matting_preview, commands::matting::matting_output,
            commands::text_task::pending_text,
            commands::text_task::ack_text,
            commands::text_task::text_image,
            commands::text_task::finish_text,
            commands::text_task::spans,
            commands::text_task::recheck_text,
            commands::text_task::update_text_blocks,
        ])
        .build(context)
        .expect("error while building YeahShot")
        .run(move |app, event| {
            handle_run_event(app, event);
        });
}
