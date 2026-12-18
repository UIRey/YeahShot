pub mod store;
pub mod watcher;
use crate::commands::{self, AppState};
use tauri::{AppHandle, Emitter, Manager};

#[tauri::command]
pub async fn list_clipboard_entries(
    window: tauri::WebviewWindow,
) -> Result<Vec<store::Preview>, String> {
    if !matches!(window.label(), "settings" | "clipboard-popup") {
        return Err("不支持此窗口".into());
    }
    tauri::async_runtime::spawn_blocking(store::list)
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn search_clipboard_entries(
    window: tauri::WebviewWindow,
    query: String,
) -> Result<Vec<String>, String> {
    if !matches!(window.label(), "settings" | "clipboard-popup") {
        return Err("不支持此窗口".into());
    }
    tauri::async_runtime::spawn_blocking(move || store::search(&query))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn clipboard_action(
    window: tauri::WebviewWindow,
    app: AppHandle,
    action: String,
    id: String,
    path: Option<String>,
) -> Result<(), String> {
    if !matches!(window.label(), "settings" | "clipboard-popup") {
        return Err("不支持此窗口".into());
    }
    let state = app.state::<AppState>();
    if matches!(action.as_str(), "clear" | "delete" | "star") {
        let s = state.settings.read();
        store::change(&action, &id, s.clipboard_limit, s.clipboard_mb)?;
        drop(s);
        let _ = app.emit("clipboard-entry-updated", ());
        return Ok(());
    }
    let key = id.clone();
    let e = tauri::async_runtime::spawn_blocking(move || store::find(&key))
        .await
        .map_err(|e| e.to_string())??;
    if action == "open" && e.kind == "Link" {
        return commands::open_external_url(e.text);
    }
    if e.kind == "Image" {
        let p = store::root().join(format!("images/{id}.png"));
        if action == "save" {
            let dest = path
                .filter(|x| x.to_lowercase().ends_with(".png"))
                .ok_or("请选择 PNG 文件")?;
            std::fs::copy(p, dest).map_err(|e| e.to_string())?;
            return Ok(());
        }
        let img = image::open(p).map_err(|e| e.to_string())?.into_rgba8();
        let pin = std::sync::Arc::new(crate::pin::PinData {
            id,
            kind: crate::pin::PinKind::Image, corner_radius:0, tack:crate::pin::tack::reserve(action=="desktop"&&state.settings.read().paper_pins),
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
            blocks: vec![],
            translations: Default::default(),
            color_info: None,
        });
        if action == "desktop" && !crate::pin::picture::supported(&pin) {
            return commands::show_clipboard_pin(&app, pin);
        }
        if action == "desktop" {
            let (tx, rx) = tokio::sync::oneshot::channel();
            app.run_on_main_thread(move || {
                let _ = tx.send(
                    crate::pin::picture::create(pin, None, true, |p| {
                        commands::copy_pin_pixels(p).is_ok()
                    })
                    .map(|_| ())
                    .map_err(|e| e.to_string()),
                );
            })
            .map_err(|e| e.to_string())?;
            return rx.await.map_err(|e| e.to_string())?;
        }
        commands::copy_pin_pixels(&pin)?;
    } else {
        commands::copy_text(e.text)?
    }

    if action == "translate" {
        commands::trigger_clipboard_workbench(&app)
    }
    if action == "paste" || action == "quickcopy" {
        crate::popup::hide(&app, "clipboard-popup");
    }
    if action == "paste" {
        crate::popup::paste()?
    }
    Ok(())
}
