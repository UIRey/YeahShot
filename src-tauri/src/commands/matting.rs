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
pub async fn install_matting(
    app: AppHandle,
    path: Option<String>,
    window: tauri::WebviewWindow,
    session: Option<String>,
) -> Result<(), String> {
    source(&window, session.as_deref())?;
    let proxy_url = app.state::<AppState>().settings.read().proxy_url.clone();
    worker::install(&window, session.as_deref(), path, &proxy_url).await
}

#[tauri::command]
pub fn cancel_matting_install(window: tauri::WebviewWindow, session: Option<String>) {
    worker::cancel_for(&source_key(window.label(), session.as_deref()));
}
#[path = "../matting/refine.rs"]
#[allow(dead_code)]
mod refine;

struct Source {
    image: RgbaImage,
    origin: (i32, i32),
    private: bool,
    board: Option<(String, String)>,
}
static SOURCES: LazyLock<RwLock<HashMap<String, Arc<Source>>>> = LazyLock::new(Default::default);
fn source_key(label: &str, session: Option<&str>) -> String {
    session.map_or_else(|| label.to_owned(), |id| format!("{label}:{id}"))
}
#[test]
fn isolated_matting_sessions() {
    assert_eq!(source_key("matting-1", None), "matting-1");
    assert_eq!(source_key("settings", Some("a")), "settings:a");
    assert_ne!(
        source_key("settings", Some("b")),
        source_key("settings", Some("a"))
    );
}
fn source(w: &tauri::WebviewWindow, session: Option<&str>) -> Result<Arc<Source>, String> {
    SOURCES
        .read()
        .get(&source_key(w.label(), session))
        .cloned()
        .ok_or_else(|| "请重新截图".into())
}
pub fn release(label: &str) {
    worker::cancel_prefix(label);
    let prefix = format!("{label}:");
    SOURCES
        .write()
        .retain(|key, _| key != label && !key.starts_with(&prefix));
}
#[tauri::command]
pub fn matting_close(window: tauri::WebviewWindow, session: String) {
    let key = source_key(window.label(), Some(&session));
    worker::cancel_for(&key);
    SOURCES.write().remove(&key);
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
    board_id: String,
) -> Result<String, String> {
    if !matches!(window.label(), "settings" | "staged-tray") {
        return Err("请从画板打开图片".into());
    }
    let private = app.state::<AppState>().settings.read().incognito_mode;
    let original = id.clone();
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
    if private != app.state::<AppState>().settings.read().incognito_mode
        || !app
            .state::<AppState>()
            .board_for(private)
            .is_active_board(&board_id)
    {
        return Err("画板已切换，请重新选择图片".into());
    }
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let label = format!(
        "matting-board-{}",
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let key = source_key(window.label(), Some(&label));
    if app.get_webview_window(window.label()).is_none() {
        return Err("画板已关闭".into());
    }
    let mut map = SOURCES.write();
    map.insert(
        key,
        Arc::new(Source {
            image,
            origin,
            private,
            board: Some((board_id, original)),
        }),
    );
    Ok(label)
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
                board: None,
            }),
        );
    }
    let win = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("matting.html".into()))
        .title("YeahShot · 抠图")
        .always_on_top(top)
        .decorations(false)
        .transparent(true)
        .shadow(false)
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
pub async fn matting_source(
    window: tauri::WebviewWindow,
    session: Option<String>,
) -> Result<Response, String> {
    let s = source(&window, session.as_deref())?;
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
            | ((installed as u8) << 1),
    );
    buf.extend_from_slice(s.image.as_raw());
    Ok(Response::new(buf))
}

#[tauri::command]
pub async fn matting_preview(
    window: tauri::WebviewWindow,
    session: Option<String>,
    smart: Option<bool>,
    retry: Option<bool>,
    border: bool,
    points: Vec<(u32, u32)>,
    tolerance: u8,
    connected: bool,
) -> Result<Response, String> {
    let s = source(&window, session.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || {
        let src = &s.image;
        let mut rgb = src.clone();
        let mut mask = if smart.unwrap_or(false) {
            let alpha = worker::infer(&window, session.as_deref(), src, retry.unwrap_or(false))?;
            if !border && points.is_empty() {
                edge::clean(src, &alpha, &mut rgb);
                return Ok(Response::new(rgb.into_raw()));
            }
            alpha
        } else {
            vec![255; src.len() / 4]
        };
        let border_seed = if border {
            Some(color::Seed::Border(
                color::detect(src).ok_or("请点击背景取色")?.rgb,
            ))
        } else {
            None
        };
        let key = source_key(window.label(), session.as_deref());
        let seeds = border_seed
            .into_iter()
            .chain(points.into_iter().map(|(x, y)| color::Seed::Point(x, y)));
        color::remove_many(
            src,
            &mut rgb,
            &mut mask,
            seeds,
            tolerance,
            connected,
            || SOURCES.read().get(&key).is_some_and(|v| Arc::ptr_eq(v, &s)),
        )?;
        for (pixel, a) in rgb.pixels_mut().zip(mask) {
            pixel[3] = a;
        }
        Ok(Response::new(rgb.into_raw()))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn prepare_output(img: RgbaImage, crop: bool) -> Result<(RgbaImage, u32, u32), String> {
    const EMPTY: &str = "图片已全透明，请恢复部分内容";
    if !crop {
        if !img.pixels().any(|p| p[3] > 2) {
            return Err(EMPTY.into());
        }
        return Ok((img, 0, 0));
    }
    let (x, y, w, h) = refine::bounds(&img).ok_or(EMPTY)?;
    if (w, h) == img.dimensions() {
        return Ok((img, 0, 0));
    }
    Ok((image::imageops::crop_imm(&img, x, y, w, h).to_image(), x, y))
}

#[test]
fn export_preserves_alpha_and_reuses_full_frame() {
    let mut img = RgbaImage::new(15, 12);
    for crop in [true, false] {
        assert!(prepare_output(img.clone(), crop).is_err());
    }
    img[(6, 5)] = image::Rgba([28, 128, 92, 127]);
    let (part, x, y) = prepare_output(img.clone(), true).unwrap();
    assert_eq!((x, y, part.dimensions()), (4, 3, (5, 5)));
    assert_eq!(part[(2, 2)], img[(6, 5)]);
    for crop in [false, true] {
        if crop {
            img[(0, 0)][3] = 255;
            img[(14, 11)][3] = 255;
        }
        let input = img.clone();
        let ptr = input.as_ptr();
        let (out, x, y) = prepare_output(input, crop).unwrap();
        assert_eq!((x, y), (0, 0));
        assert_eq!(out.as_ptr(), ptr);
        assert_eq!(out, img);
    }
}

#[tauri::command]
pub async fn matting_output(
    app: AppHandle,
    window: tauri::WebviewWindow,
    request: Request<'_>,
) -> Result<Option<String>, String> {
    let s = source(&window, header_str(&request, "x-session"))?;
    let action = header_str(&request, "x-action").unwrap_or("").to_owned();
    let path = header_str(&request, "x-path")
        .and_then(|v| BASE64.decode(v).ok())
        .and_then(|v| String::from_utf8(v).ok());
    let crop = header_str(&request, "x-crop") == Some("1");
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("图片无效".into());
    };
    if bytes.len() != s.image.len() {
        return Err("图片尺寸不符".into());
    }
    let img = RgbaImage::from_raw(s.image.width(), s.image.height(), bytes.clone())
        .ok_or("图片尺寸不符")?;
    let (img, x, y) = tauri::async_runtime::spawn_blocking(move || prepare_output(img, crop))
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
        return Ok(None);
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
            return Ok(None);
        }
        let png = encode_rgba_to_png_bytes(img.as_raw(), width, height).ok_or("无法生成图片")?;
        match action.as_str() {
            "insert" | "replace" => {
                return commit_cutout(&app, &s, action == "replace", (x, y, width, height), png)
                    .map(Some);
            }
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
        Ok(None)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn commit_cutout(
    app: &AppHandle,
    s: &Arc<Source>,
    replace: bool,
    (x, y, width, height): (u32, u32, u32, u32),
    png: Vec<u8>,
) -> Result<String, String> {
    let (board, id) = s.board.as_ref().ok_or("请从画板打开图片")?;
    let state = app.state::<AppState>();
    let settings = state.settings.read();
    if settings.incognito_mode != s.private || !SOURCES.read().values().any(|v| Arc::ptr_eq(v, &s))
    {
        return Err("画板已切换".into());
    }
    return state.board_for(s.private).finish_cutout(
        s.private,
        board,
        id,
        replace,
        (x, y, width, height),
        png,
    );
}

fn crop_pixels(img: &RgbaImage, [x, y, w, h]: [u32; 4]) -> Result<RgbaImage, String> {
    if w == 0 || h == 0 || w > img.width() || h > img.height()
        || x > img.width() - w || y > img.height() - h {
        return Err("裁剪范围超出图片".into());
    }
    Ok(image::imageops::crop_imm(img, x, y, w, h).to_image())
}

#[test]
fn board_crop_preserves_alpha_and_checks_bounds() {
    let mut img = RgbaImage::new(6, 4);
    img[(5, 3)] = image::Rgba([18, 32, 55, 107]);
    let out = crop_pixels(&img, [3, 2, 3, 2]).unwrap();
    assert_eq!(out.dimensions(), (3, 2));
    assert_eq!(out[(2, 1)], img[(5, 3)]);
    for invalid in [[0, 0, 0, 1], [0, 0, 1, 5], [u32::MAX, 0, 2, 1], [4, 2, 3, 1]] {
        assert!(crop_pixels(&img, invalid).is_err());
    }
}

#[tauri::command]
pub async fn crop_board_image(
    app: AppHandle,
    window: tauri::WebviewWindow,
    session: String,
    bounds: [u32; 4],
    replace: bool,
) -> Result<String, String> {
    let s = source(&window, Some(&session))?;
    if s.board.is_none() { return Err("请选择画板图片".into()); }
    tauri::async_runtime::spawn_blocking(move || {
        let img = crop_pixels(&s.image, bounds)?;
        let [x, y, w, h] = bounds;
        let png = encode_rgba_to_png_bytes(img.as_raw(), w, h).ok_or("无法生成图片")?;
        commit_cutout(&app, &s, replace, (x, y, w, h), png)
    }).await.map_err(|_| "裁剪中断")?
}

#[tauri::command]
pub async fn matting_batch_item(
    app: AppHandle,
    window: tauri::WebviewWindow,
    session: String,
) -> Result<String, String> {
    let s = source(&window, Some(&session))?;
    if app
        .state::<AppState>()
        .board_for(s.private)
        .count(s.private)
        >= crate::board::MAX_BOARD_ITEMS
    {
        return Err("画板已满，请先移出部分素材".into());
    }
    if s.board.is_none() {
        return Err("请选择画板图片".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let src = &s.image;
        let mut colored = None;
        if let Some(bg) = color::detect(src).filter(|b| b.confident) {
            let mut out = src.clone();
            let mut mask = vec![255; src.len() / 4];
            let key = source_key(window.label(), Some(&session));
            color::remove_many(
                src,
                &mut out,
                &mut mask,
                [color::Seed::Border(bg.rgb)],
                30,
                true,
                || SOURCES.read().contains_key(&key),
            )?;
            if mask.iter().any(|&a| a < 128) && mask.iter().any(|&a| a >= 128) {
                for (pixel, a) in out.pixels_mut().zip(mask) {
                    pixel[3] = a;
                }
                colored = Some(out);
            }
        }
        let mut out = if let Some(out) = colored {
            out
        } else {
            if !worker::installed() {
                return Err("请先打开单张图片，下载或导入抠图模型".to_string());
            }
            let mask = worker::infer(&window, Some(&session), src, false).map_err(|e| {
                if e == "MODEL_INVALID" {
                    "模型缺失或损坏，请先打开单张图片重新下载或导入".to_owned()
                } else { e }
            })?;
            if !mask.iter().any(|&a| a < 128) || !mask.iter().any(|&a| a >= 128) {
                return Err("未找到主体".to_string());
            }
            source(&window, Some(&session))?;
            let mut out = src.clone();
            edge::clean(src, &mask, &mut out);
            out
        };
        for (pixel, original) in out.pixels_mut().zip(src.pixels()) {
            pixel[3] = ((pixel[3] as u16 * original[3] as u16 + 127) / 255) as u8;
        }
        source(&window, Some(&session))?;
        let (crop, x, y) = prepare_output(out, true).map_err(|_| "未找到主体")?;
        let (w, h) = crop.dimensions();
        let bounds = (x, y, w, h);
        let png = encode_rgba_to_png_bytes(crop.as_raw(), w, h).ok_or("无法生成图片")?;
        commit_cutout(&app, &s, false, bounds, png)
    })
    .await
    .map_err(|e| e.to_string())?
}
