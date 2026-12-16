use crate::capture::{CapturedFrame, RgbaView};
use image::{imageops::FilterType, RgbImage};
mod upscale;
use oar_ocr::oarocr::{OAROCRBuilder, OAROCR};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
mod worker;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;
pub use worker::serve_if_worker;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrLineBox {
    /// Coordinates relative to the cropped selection in physical pixels
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct OcrOutput {
    pub engine_name: String,
    pub lines: Vec<OcrLineBox>,
}

struct CachedPpOcr {
    engine: OAROCR,
    last_used: Instant,
}

static PPOCR_CACHE: OnceLock<Mutex<Option<CachedPpOcr>>> = OnceLock::new();

fn ppocr_slot() -> &'static Mutex<Option<CachedPpOcr>> {
    PPOCR_CACHE.get_or_init(|| Mutex::new(None))
}

/// Releases the ONNX Runtime session from memory after `idle_secs` of inactivity.
pub fn unload_if_idle(idle_secs: u64) {
    if idle_secs == 0 {
        return;
    }
    worker::unload(idle_secs);
    let Some(mut guard) = ppocr_slot().try_lock() else {
        return;
    };
    if let Some(cached) = guard.as_ref() {
        if cached.last_used.elapsed().as_secs() >= idle_secs {
            tracing::info!(
                "Unloading idle PP-OCRv4 ONNX session after {}s inactivity",
                cached.last_used.elapsed().as_secs()
            );
            *guard = None;
        }
    }
}

fn locate_model_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            candidates.push(exe_dir.join("resources").join("models"));
            candidates.push(exe_dir.join("models"));
        }
    }

    // Development paths
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("models"),
    );
    candidates.push(PathBuf::from("src-tauri").join("resources").join("models"));
    candidates.push(PathBuf::from("resources").join("models"));

    for dir in candidates {
        if dir.join("ch_PP-OCRv4_det_infer.onnx").is_file()
            && dir.join("ch_PP-OCRv4_rec_infer.onnx").is_file()
            && dir.join("ppocr_keys_v1.txt").is_file()
        {
            return Some(dir);
        }
    }
    None
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF
            | 0x3400..=0x4DBF
            | 0x3000..=0x303F
            | 0x3040..=0x30FF
            | 0xFF00..=0xFFEF
            | 0xAC00..=0xD7AF
    )
}

fn is_meaningful_text_char(c: char) -> bool {
    c.is_alphanumeric() || is_cjk(c)
}

pub fn clean_cjk_spacing(input: &str) -> String {
    let chars: Vec<char> = input.trim().chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(input.len());
    for i in 0..chars.len() {
        let c = chars[i];
        if c == ' ' && i > 0 && i + 1 < chars.len() {
            let prev = chars[i - 1];
            let next = chars[i + 1];
            if is_cjk(prev) && is_cjk(next) {
                continue;
            }
        }
        out.push(c);
    }
    out
}

fn sample_border_median_rgb(image: RgbaView<'_>) -> [u8; 3] {
    let (width, height) = image.dimensions();
    let mut rs = Vec::with_capacity(128);
    let mut gs = Vec::with_capacity(128);
    let mut bs = Vec::with_capacity(128);

    let sx = (width / 24).max(1);
    let sy = (height / 24).max(1);

    let mut push_px = |px: u32, py: u32| {
        let row = image.row(py as usize);
        let idx = px as usize * 4;
        rs.push(row[idx]);
        gs.push(row[idx + 1]);
        bs.push(row[idx + 2]);
    };

    let mut x = 0;
    while x < width {
        push_px(x, 0);
        push_px(x, height.saturating_sub(1));
        x += sx;
    }
    let mut y = 0;
    while y < height {
        push_px(0, y);
        push_px(width.saturating_sub(1), y);
        y += sy;
    }

    if rs.is_empty() {
        return [255, 255, 255];
    }
    rs.sort_unstable();
    gs.sort_unstable();
    bs.sort_unstable();
    let m = rs.len() / 2;
    [rs[m], gs[m], bs[m]]
}

fn padding(w: u32, h: u32) -> u32 {
    if w.min(h) < 100 || w.max(h) < 400 {
        24
    } else {
        12
    }
}

fn rgba_row(input: &[u8], out: &mut [u8]) {
    for (src, dst) in input.chunks_exact(4).zip(out.chunks_exact_mut(3)) {
        dst.copy_from_slice(&src[..3]);
    }
}

// Fill only the quiet border. A local crop is borrowed directly. A worker
// can decode the pipe one row at a time without retaining a second RGBA image.
fn build_padded_rgb(
    width: u32,
    height: u32,
    fill: [u8; 3],
    mut row: impl FnMut(usize, &mut [u8]) -> std::io::Result<()>,
) -> std::io::Result<RgbImage> {
    let pad = padding(width, height);
    let (nw, nh) = (width + 2 * pad, height + 2 * pad);
    let mut image = RgbImage::new(nw, nh);
    let paint = |bytes: &mut [u8]| {
        for px in bytes.chunks_exact_mut(3) {
            px.copy_from_slice(&fill);
        }
    };
    for (y, bytes) in image.as_mut().chunks_exact_mut(nw as usize * 3).enumerate() {
        if y < pad as usize || y >= (pad + height) as usize {
            paint(bytes);
            continue;
        }
        let (left, rest) = bytes.split_at_mut(pad as usize * 3);
        let (content, right) = rest.split_at_mut(width as usize * 3);
        paint(left);
        paint(right);
        row(y - pad as usize, content)?;
    }
    Ok(image)
}

/// Primary flagship OCR engine: bundled offline PP-OCRv4 ONNX via `oar-ocr` + ONNX Runtime.
/// Handles dark-mode UIs, small bold Chinese fonts, code & version numbers accurately!
fn recognize_ppocrv4(image: RgbaView<'_>) -> Result<OcrOutput, String> {
    let (width, height) = image.dimensions();
    let mut guard = ppocr_slot().lock();
    let fill = sample_border_median_rgb(image);
    let padded = build_padded_rgb(width, height, fill, |i, dest| {
        rgba_row(image.row(i), dest);
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    infer(width, height, padded, &mut guard)
}

fn infer(
    width: u32,
    height: u32,
    padded_rgb: RgbImage,
    guard: &mut Option<CachedPpOcr>,
) -> Result<OcrOutput, String> {
    if guard.is_none() {
        let model_dir = locate_model_dir()
            .ok_or_else(|| "PP-OCRv4 ONNX models not found in resources/models".to_string())?;

        let det = model_dir.join("ch_PP-OCRv4_det_infer.onnx");
        let rec = model_dir.join("ch_PP-OCRv4_rec_infer.onnx");
        let keys = model_dir.join("ppocr_keys_v1.txt");
        let mut builder = OAROCRBuilder::new(det, rec, keys);
        let threads = std::env::var("YEAHSHOT_OCR_THREADS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|n| (1..=32).contains(n));
        let no_spin = std::env::var("YEAHSHOT_OCR_NOSPIN").as_deref() == Ok("1");
        if threads.is_some() || no_spin {
            let mut cfg = oar_ocr::core::config::OrtSessionConfig::new();
            if let Some(count) = threads {
                cfg = cfg.with_intra_threads(count);
            }
            if no_spin {
                cfg.session_config_entries = Some(
                    [
                        ("session.intra_op.allow_spinning".into(), "0".into()),
                        ("session.inter_op.allow_spinning".into(), "0".into()),
                    ]
                    .into(),
                );
            }
            builder = builder.ort_session(cfg);
        }
        let engine = builder
            .build()
            .map_err(|e| format!("Failed to initialize PP-OCRv4 ONNX engine: {e}"))?;
        *guard = Some(CachedPpOcr {
            engine,
            last_used: Instant::now(),
        });
    }

    let cached = guard.as_mut().unwrap();
    let min_dim = width.min(height);
    let max_dim = width.max(height);
    let pad = padding(width, height);

    // Light upscaling only for very tiny crops so DBNet has comfortable resolution
    let scale: f32 = if min_dim < 48 || max_dim < 220 {
        2.0
    } else {
        1.0
    };

    let input_img = if scale > 1.01 {
        let nw = (padded_rgb.width() as f32 * scale).round() as u32;
        let nh = (padded_rgb.height() as f32 * scale).round() as u32;
        if let Some(pixels) = upscale::double::<3>(padded_rgb.as_raw(), padded_rgb.width(), padded_rgb.height()) {
            RgbImage::from_raw(nw, nh, pixels).ok_or("Invalid scaled OCR image")?
        } else {
            image::imageops::resize(&padded_rgb, nw, nh, FilterType::Triangle)
        }
    } else {
        padded_rgb
    };

    let results = cached.engine.predict(vec![input_img]);
    cached.last_used = Instant::now();
    let results = results.map_err(|e| format!("PP-OCRv4 predict failed: {e}"))?;

    let pad_f = pad as f32;
    let mut lines = Vec::new();

    if let Some(page) = results.into_iter().next() {
        for region in page.text_regions {
            let conf = region.confidence.unwrap_or(1.0);
            if conf < 0.45 {
                continue;
            }
            let Some(raw_text) = region.text else {
                continue;
            };
            let cleaned = clean_cjk_spacing(raw_text.as_ref());
            if cleaned.is_empty() || !cleaned.chars().any(is_meaningful_text_char) {
                continue;
            }

            let mut min_x = f32::MAX;
            let mut min_y = f32::MAX;
            let mut max_x = f32::MIN;
            let mut max_y = f32::MIN;
            for pt in &region.bounding_box.points {
                min_x = min_x.min(pt.x);
                min_y = min_y.min(pt.y);
                max_x = max_x.max(pt.x);
                max_y = max_y.max(pt.y);
            }

            if min_x < max_x && min_y < max_y {
                let x = (min_x / scale - pad_f).clamp(0.0, width as f32);
                let y = (min_y / scale - pad_f).clamp(0.0, height as f32);
                let x2 = (max_x / scale - pad_f).clamp(0.0, width as f32);
                let y2 = (max_y / scale - pad_f).clamp(0.0, height as f32);
                let bw = (x2 - x).max(4.0);
                let bh = (y2 - y).max(8.0);

                // Filter out microscopic icon artifacts
                if bw < 5.0 || bh < 7.0 {
                    continue;
                }

                lines.push(OcrLineBox {
                    x,
                    y,
                    width: bw,
                    height: bh,
                    text: cleaned,
                });
            }
        }
    }

    Ok(OcrOutput {
        engine_name: PRIMARY_ENGINE.to_string(),
        lines,
    })
}

type Selection = (String, Vec<crate::layout::ParagraphBlock>);

/// Keep a crop borrowed through both inference and typography analysis.
pub fn recognize_frame(frame: &CapturedFrame, rect: [u32; 4]) -> Result<Selection, String> {
    let image = RgbaView::new(&frame.rgba, frame.width, frame.height)?.crop(rect)?;
    frame.selection_cache.recognize_view(rect, image)
}

/// One slot per immutable capture. The lock also coalesces concurrent requests
/// for the same selection. Never pin a temporary fallback engine or an error.
#[derive(Debug, Default)]
pub struct SelectionCache(parking_lot::Mutex<Option<([u32; 4], Selection)>>);

impl SelectionCache {
    /// A hit is safe only on this immutable capture. Never block the async
    /// command thread while another selection is being recognized.
    pub fn cached(&self, rect: [u32; 4]) -> Option<Selection> {
        let slot = self.0.try_lock()?;
        let (key, result) = slot.as_ref()?;
        (*key == rect).then(|| result.clone())
    }

    pub fn recognize(
        &self,
        rect: [u32; 4],
        rgba: &[u8],
        w: u32,
        h: u32,
    ) -> Result<Selection, String> {
        self.recognize_view(rect, RgbaView::new(rgba, w, h)?)
    }

    fn recognize_view(&self, rect: [u32; 4], image: RgbaView<'_>) -> Result<Selection, String> {
        self.get_or_run(rect, || {
            let out = recognize_view(image)?;
            let blocks = crate::layout::build_blocks_from_view(out.lines, image);
            Ok((out.engine_name, blocks))
        })
    }

    fn get_or_run(
        &self,
        rect: [u32; 4],
        run: impl FnOnce() -> Result<Selection, String>,
    ) -> Result<Selection, String> {
        let mut slot = self.0.lock();
        if let Some((key, cached)) = slot.as_ref() {
            if *key == rect {
                return Ok(cached.clone());
            }
        }
        let result = run()?;
        if result.0 == PRIMARY_ENGINE && !result.1.is_empty() {
            *slot = Some((rect, result.clone()));
        }
        Ok(result)
    }
}

#[test]
fn selection_cache_is_per_frame_and_only_reuses_primary_success() {
    let cache = SelectionCache::default();
    let key = [0, 0, 32, 16];
    let make = |engine: &str| {
        let lines = vec![OcrLineBox {
            x: 1.0,
            y: 1.0,
            width: 24.0,
            height: 10.0,
            text: "sample".into(),
        }];
        Ok((
            engine.to_string(),
            crate::layout::build_paragraph_blocks(lines, &[255; 2048], 32, 16),
        ))
    };
    assert!(cache.get_or_run(key, || Err("failed".into())).is_err());
    cache.get_or_run(key, || make("fallback")).unwrap();
    assert!(cache.cached(key).is_none());
    let first = cache.get_or_run(key, || make(PRIMARY_ENGINE)).unwrap();
    assert_eq!(first.0, PRIMARY_ENGINE);
    assert_eq!(cache.cached(key).unwrap().1[0].raw_text, "sample");
    assert!(cache.cached([1, 0, 32, 16]).is_none());
    {
        let _guard = cache.0.lock();
        assert!(cache.cached(key).is_none());
    }
    let hit = cache
        .get_or_run(key, || panic!("duplicate inference"))
        .unwrap();
    assert_eq!(hit.1[0].raw_text, "sample");
    assert!(cache
        .get_or_run([1, 0, 32, 16], || Err("miss".into()))
        .is_err());
    assert!(SelectionCache::default()
        .get_or_run(key, || Err("miss".into()))
        .is_err());
}

#[test]
fn padded_pixels_match_full_fill_and_copy() {
    for (w, h) in [
        (1, 1),
        (21, 47),
        (98, 99),
        (220, 220),
        (399, 405),
        (400, 400),
    ] {
        let pad = padding(w, h);
        let fill = [11, 109, 87];
        let mut expected = RgbImage::from_pixel(w + 2 * pad, h + 2 * pad, image::Rgb(fill));
        let mut src = vec![];
        for y in 0..h {
            for x in 0..w {
                let rgb = [x as u8, y as u8, (x ^ y) as u8];
                expected.put_pixel(x + pad, y + pad, image::Rgb(rgb));
                src.extend([rgb[0], rgb[1], rgb[2], 17]);
            }
        }
        let stride = w as usize * 4;
        let got = build_padded_rgb(w, h, fill, |i, dest| {
            rgba_row(&src[i * stride..(i + 1) * stride], dest);
            Ok(())
        })
        .unwrap();
        assert_eq!(got, expected);
    }
    assert!(recognize_rgba(&[1; 3], 1, 1).is_err());
    assert!(recognize_rgba(&[], u32::MAX, u32::MAX).is_err());
}

const PRIMARY_ENGINE: &str = "PP-OCRv4 ONNX (本地离线)";

/// Runs local offline OCR: prioritizes bundled PP-OCRv4 ONNX, falling back to Windows WinRT OCR
/// only if model files are missing or unavailable.
pub fn recognize_rgba(rgba: &[u8], width: u32, height: u32) -> Result<OcrOutput, String> {
    if width == 0 || height == 0 {
        return Err("Empty image for OCR".to_string());
    }

    recognize_view(RgbaView::new(rgba, width, height)?)
}

fn recognize_view(image: RgbaView<'_>) -> Result<OcrOutput, String> {
    let (width, height) = image.dimensions();
    if width.checked_add(48).is_none() || height.checked_add(48).is_none() {
        return Err("Invalid OCR image dimensions or RGBA length".into());
    }
    let primary = if std::env::var("YEAHSHOT_OCR_WORKER").as_deref() == Ok("1") {
        worker::run(image)
    } else {
        recognize_ppocrv4(image)
    };
    match primary {
        Ok(out) => Ok(out),
        Err(err) => {
            tracing::warn!("PP-OCRv4 unavailable ({err}), falling back to Windows WinRT OCR");
            recognize_winrt_fallback(&image.packed(), width, height)
        }
    }
}

#[cfg(windows)]
fn recognize_winrt_fallback(rgba: &[u8], width: u32, height: u32) -> Result<OcrOutput, String> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Security::Cryptography::CryptographicBuffer;

    let max_dim = width.max(height);
    let scale: f32 = if max_dim <= 1600 && max_dim > 12 {
        2.0
    } else {
        1.0
    };

    let (ocr_rgba, ocr_w, ocr_h) = if scale > 1.0 {
        let nw = (width as f32 * scale).round() as u32;
        let nh = (height as f32 * scale).round() as u32;
        let pixels = upscale::double::<4>(rgba, width, height)
            .ok_or_else(|| "Invalid RGBA buffer dimensions".to_string())?;
        (std::borrow::Cow::Owned(pixels), nw, nh)
    } else {
        (std::borrow::Cow::Borrowed(rgba), width, height)
    };

    let ibuf = CryptographicBuffer::CreateFromByteArray(&ocr_rgba)
        .map_err(|e| format!("Failed to create WinRT buffer: {e}"))?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &ibuf,
        BitmapPixelFormat::Rgba8,
        ocr_w as i32,
        ocr_h as i32,
    )
    .map_err(|e| format!("Failed to build SoftwareBitmap: {e}"))?;

    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|e| format!("未找到可用的 Windows 离线 OCR 语言包：{e}"))?;
    let result = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| format!("OCR RecognizeAsync failed: {e}"))?
        .get()
        .map_err(|e| format!("OCR execution failed: {e}"))?;

    let win_lines = result
        .Lines()
        .map_err(|e| format!("Failed to read OCR lines: {e}"))?;

    let mut lines = Vec::new();
    for line in win_lines {
        let raw_text = line.Text().map(|s| s.to_string()).unwrap_or_default();
        let cleaned = clean_cjk_spacing(&raw_text);
        if cleaned.is_empty() || !cleaned.chars().any(is_meaningful_text_char) {
            continue;
        }
        let words = match line.Words() {
            Ok(w) => w,
            Err(_) => continue,
        };
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        for word in words {
            if let Ok(rect) = word.BoundingRect() {
                min_x = min_x.min(rect.X);
                min_y = min_y.min(rect.Y);
                max_x = max_x.max(rect.X + rect.Width);
                max_y = max_y.max(rect.Y + rect.Height);
            }
        }
        if min_x < max_x && min_y < max_y {
            lines.push(OcrLineBox {
                x: (min_x / scale).max(0.0),
                y: (min_y / scale).max(0.0),
                width: ((max_x - min_x) / scale).max(4.0),
                height: ((max_y - min_y) / scale).max(8.0),
                text: cleaned,
            });
        }
    }

    Ok(OcrOutput {
        engine_name: "Windows WinRT OCR (兜底)".to_string(),
        lines,
    })
}

#[cfg(not(windows))]
fn recognize_winrt_fallback(_rgba: &[u8], _width: u32, _height: u32) -> Result<OcrOutput, String> {
    Err("Fallback WinRT OCR is only available on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ppocrv4_accuracy_on_dark_mode_crop() {
        let Ok(path) = std::env::var("YEAHSHOT_OCR_TEST_IMAGE") else {
            return;
        };
        if !std::path::Path::new(&path).exists() {
            return;
        }
        let img = image::open(&path).expect("open test image").to_rgba8();
        let out = recognize_ppocrv4(RgbaView::new(img.as_raw(), img.width(), img.height()).unwrap())
            .expect("PP-OCRv4 inference should succeed");
        println!("ENGINE: {}", out.engine_name);
        for l in &out.lines {
            println!(
                "LINE: ({:.1},{:.1} {:.1}x{:.1}) => {}",
                l.x, l.y, l.width, l.height, l.text
            );
        }
        let joined: String = out.lines.iter().map(|l| l.text.as_str()).collect();
        assert!(
            joined.contains("智能词组识别") && joined.contains("完整词"),
            "Expected accurate Chinese recognition, got: {joined}"
        );
    }
}
