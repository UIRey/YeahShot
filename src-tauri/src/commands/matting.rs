use super::*;
#[cfg(windows)]
#[path = "../matting/clipboard.rs"]
mod transparent_clipboard;
use image::RgbaImage;
use std::sync::LazyLock;
use tauri::ipc::{InvokeBody, Request, Response};
#[path = "../matting/color.rs"]
mod color;
#[path = "../matting/edge.rs"]
mod edge;
#[path = "../matting/worker.rs"]
pub mod worker;

#[tauri::command]
pub async fn install_matting(window: tauri::WebviewWindow) -> Result<(), String> {
    source(&window)?;
    worker::install(&window).await
}
#[path = "../matting/refine.rs"]
#[allow(dead_code)]
mod refine;

struct Source {
    image: RgbaImage,
    origin: (i32, i32),
    private: bool,
}
static SOURCES: LazyLock<RwLock<HashMap<String, Arc<Source>>>> = LazyLock::new(Default::default);
fn source(w: &tauri::WebviewWindow) -> Result<Arc<Source>, String> {
    SOURCES
        .read()
        .get(w.label())
        .cloned()
        .ok_or_else(|| "请重新截图".into())
}
pub fn release(label: &str) {
    if label.starts_with("matting-") {
        SOURCES.write().remove(label);
    }
}

#[tauri::command]
pub async fn prepare_matting(window: tauri::WebviewWindow) {
    if window.label() == "overlay" {
        worker::preload();
    }
}

#[tauri::command]
pub async fn start_matting(
    app: AppHandle,
    session_id: u64,
    rect: PhysicalRect,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let frame = export_frame(&state, session_id)?;
    let PhysicalRect {
        x,
        y,
        width,
        height,
    } = rect;
    if width == 0 || height == 0 || width as u64 * height as u64 > 32_000_000 {
        return Err("请缩小选区后重试".into());
    }
    let origin = (frame.origin_x + x as i32, frame.origin_y + y as i32);
    worker::preload();
    let (w, h, rgba) = capture::crop_rgba(&frame, x, y, width, height)?;
    drop(frame);
    let image = RgbaImage::from_raw(w, h, rgba).ok_or("无法读取截图")?;
    let label = format!("matting-{session_id}");
    let private = state.settings.read().incognito_mode;
    open_editor(app, image, origin, label, private, Some(session_id), false)
}

/// A board image has no capture session. Decode the original on a blocking
/// thread and never close or release an unrelated frozen screenshot.
#[tauri::command]
pub async fn matting_board_item(
    app: AppHandle,
    window: tauri::WebviewWindow,
    id: String,
) -> Result<(), String> {
    if !matches!(window.label(), "settings" | "staged-tray") {
        return Err("请从画板打开图片".into());
    }
    let private = app.state::<AppState>().settings.read().incognito_mode;
    let top = window.is_always_on_top().unwrap_or(false);
    let origin = capture::get_cursor_physical_pos();
    let handle = app.clone();
    let image = tauri::async_runtime::spawn_blocking(move || -> Result<RgbaImage, String> {
        let state = handle.state::<AppState>();
        let board = state.board_for(private);
        let item = board.get_item(&id, private).ok_or("找不到这张图片")?;
        if item.kind != "image" {
            return Err("请选择一张静态图片".into());
        }
        if u64::from(item.width) * u64::from(item.height) > 32_000_000 {
            return Err("图片过大，请先裁剪".into());
        }
        let (w, h, rgba) = board.decode_rgba(&id, private)?;
        RgbaImage::from_raw(w, h, rgba).ok_or_else(|| "无法读取图片".into())
    })
    .await
    .map_err(|e| e.to_string())??;
    if private != app.state::<AppState>().settings.read().incognito_mode {
        return Err("画板已切换，请重新选择图片".into());
    }
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let label = format!(
        "matting-board-{}",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    open_editor(app, image, origin, label, private, None, top)
}

fn open_editor(
    app: AppHandle,
    image: RgbaImage,
    origin: (i32, i32),
    label: String,
    private: bool,
    session_id: Option<u64>,
    top: bool,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let (w, h) = image.dimensions();
    let mon = capture::list_monitors()
        .unwrap_or_default()
        .into_iter()
        .max_by_key(|m| {
            let dx = (origin.0 + w as i32).min(m.x + m.width as i32) - origin.0.max(m.x);
            let dy = (origin.1 + h as i32).min(m.y + m.height as i32) - origin.1.max(m.y);
            dx.max(0) as i64 * dy.max(0) as i64
        });
    let (px, py, pw, ph) = text_task::resolve_physical_rect(
        640,
        530,
        Some(origin.0),
        Some(origin.1),
        mon.map(|m| (m.x, m.y, m.width, m.height, m.scale_factor)),
    );
    {
        let mut map = SOURCES.write();
        if map.contains_key(&label) {
            return Err("抠图窗口已打开".into());
        }
        map.insert(
            label.clone(),
            Arc::new(Source {
                image,
                origin,
                private,
            }),
        );
    }
    let win = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("matting.html".into()))
        .title("YeahShot · 抠图")
        .always_on_top(top)
        .decorations(false)
        .transparent(true)
        .visible(false)
        .inner_size(640., 530.)
        .min_inner_size(460., 340.)
        .resizable(true)
        .build()
        .map_err(|e| {
            release(&label);
            e.to_string()
        })?;
    disable_dwm_window_chrome(&win);
    let _ = win.set_position(PhysicalPosition::new(px, py));
    let _ = win.set_size(PhysicalSize::new(pw, ph));
    if session_id.is_some_and(|sid| export_frame(&state, sid).is_err()) {
        let _ = win.destroy();
        return Err("选区已变更".into());
    }
    win.show().map_err(|e| {
        let _ = win.destroy();
        e.to_string()
    })?;
    if let Some(sid) = session_id {
        finish_export(&app, &state, sid);
    }
    let _ = win.set_focus();
    Ok(())
}

#[tauri::command]
pub async fn matting_source(window: tauri::WebviewWindow) -> Result<Response, String> {
    let s = source(&window)?;
    let mut buf = Vec::with_capacity(9 + s.image.len());
    buf.extend(s.image.width().to_le_bytes());
    buf.extend(s.image.height().to_le_bytes());
    let solid = color::detect(&s.image).is_some_and(|bg| bg.confident);
    let installed = worker::installed();
    if installed && !solid {
        worker::preload();
    }
    buf.push(
        solid as u8
            | ((window.is_always_on_top().unwrap_or(false) as u8) << 3)
            | ((installed as u8) << 1)
            | ((cfg!(feature = "inspyrenet-preview") as u8) << 2),
    );
    buf.extend_from_slice(s.image.as_raw());
    Ok(Response::new(buf))
}

#[tauri::command]
pub async fn matting_preview(
    window: tauri::WebviewWindow,
    smart: Option<bool>,
    retry: Option<bool>,
    border: bool,
    points: Vec<(u32, u32)>,
    tolerance: u8,
    connected: bool,
) -> Result<Response, String> {
    let s = source(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let src = &s.image;
        let mut rgb = src.clone();
        let mut mask = if smart.unwrap_or(false) {
            let alpha = worker::infer(&window, src, retry.unwrap_or(false))?;
            if !border && points.is_empty() {
                edge::clean(src, &alpha, &mut rgb);
                return Ok(Response::new(rgb.into_raw()));
            }
            alpha
        } else {
            vec![255; src.len() / 4]
        };
        if border {
            let bg = color::detect(src).ok_or("请点击背景取色")?;
            color::remove(
                src,
                &mut rgb,
                &mut mask,
                color::Seed::Border(bg.rgb),
                tolerance,
                connected,
            )?;
        }
        for (x, y) in points {
            if !SOURCES.read().values().any(|v| Arc::ptr_eq(v, &s)) {
                return Err("窗口已关闭".to_string());
            }
            color::remove(
                src,
                &mut rgb,
                &mut mask,
                color::Seed::Point(x, y),
                tolerance,
                connected,
            )?;
        }
        for (pixel, a) in rgb.pixels_mut().zip(mask) {
            pixel[3] = a;
        }
        Ok(Response::new(rgb.into_raw()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn matting_output(
    app: AppHandle,
    window: tauri::WebviewWindow,
    request: Request<'_>,
) -> Result<(), String> {
    let s = source(&window)?;
    let action = header_str(&request, "x-action").unwrap_or("").to_owned();
    let path = header_str(&request, "x-path")
        .and_then(|v| BASE64.decode(v).ok())
        .and_then(|v| String::from_utf8(v).ok());
    let crop = header_str(&request, "x-crop") == Some("1");
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("图片无效".into());
    };
    let img = RgbaImage::from_raw(s.image.width(), s.image.height(), bytes.clone())
        .filter(|_| bytes.len() == s.image.len())
        .ok_or("图片尺寸不符")?;
    let (img, x, y) = tauri::async_runtime::spawn_blocking(move || {
        let (x, y, w, h) = refine::bounds(&img).ok_or("图片已全透明，请恢复部分内容")?;
        Ok::<_, String>(if crop {
            (image::imageops::crop_imm(&img, x, y, w, h).to_image(), x, y)
        } else {
            (img, 0, 0)
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    let (width, height) = img.dimensions();
    let state = app.state::<AppState>();
    if action == "pin" {
        let pin = PinData {
            corner_radius: 0,
            tack: None,
            id: format!("pin-sticker-{}", next_pin_label()),
            kind: PinKind::Image,
            width,
            height,
            rgba: img.into_raw(),
            blocks: vec![],
            translations: Default::default(),
            color_info: None,
        };
        open_webview_pin(
            &app,
            &state,
            Arc::new(pin),
            s.origin.0 + x as i32,
            s.origin.1 + y as i32,
        )?;
        return Ok(());
    }
    tauri::async_runtime::spawn_blocking(move || {
        if action == "copy" {
            #[cfg(windows)]
            {
                let owner = window.hwnd().map_err(|e| e.to_string())?;
                transparent_clipboard::copy(&img, owner.0)?;
            }
            #[cfg(not(windows))]
            {
                let mut clipboard = Clipboard::new().map_err(|e| e.to_string())?;
                clipboard
                    .set_image(ImageData {
                        width: width as usize,
                        height: height as usize,
                        bytes: Cow::Borrowed(img.as_raw()),
                    })
                    .map_err(|e| e.to_string())?;
            }
            crate::clipboard::watcher::mark_own();
            return Ok(());
        }
        let png = encode_rgba_to_png_bytes(img.as_raw(), width, height).ok_or("无法生成图片")?;
        match action.as_str() {
            "board" => {
                let state = app.state::<AppState>();
                let private = state.settings.read().incognito_mode;
                if s.private && !private {
                    return Err("请先开启无痕模式".into());
                }
                let result = state
                    .board_for(private)
                    .push_image(width, height, png, 1, false, None, private);
                super::controls::view_item(&app, &state, result.id);
            }
            "save" => {
                let path = path
                    .filter(|p| p.to_lowercase().ends_with(".png"))
                    .ok_or("请选择 PNG 文件")?;
                fs::write(path, png).map_err(|e| e.to_string())?;
            }
            _ => return Err("未知操作".into()),
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}
