use crate::capture::{CapturedFrame, RgbaView};
use image::{imageops::FilterType, RgbImage};
pub mod models;
mod upscale;
mod worker;

pub use models::{
    delete_downloaded_tier, download_tier_models, downloaded_models_dir, is_tier_installed,
    list_tier_statuses, OcrModelDownloadProgress, OcrTier, OcrTierStatusDto,
};
pub use worker::serve_if_worker;

use oar_ocr::domain::tasks::TextDetectionConfig;
use oar_ocr::oarocr::{CropStrategy, OAROCRBuilder, OAROCR};
use oar_ocr::processors::LimitType;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrOutput {
    pub engine_name: String,
    pub lines: Vec<OcrLineBox>,
}

pub(super) struct CachedPpOcr {
    tier: OcrTier,
    engine: OAROCR,
    accelerated: bool,
    last_used: Instant,
}

static PPOCR_CACHE: OnceLock<Mutex<Option<CachedPpOcr>>> = OnceLock::new();
static PRIVATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_private_mode(private: bool) {
    PRIVATE.store(private, Ordering::Release);
    worker::clear_recent();
}

static ACTIVE_TIER: AtomicU8 = AtomicU8::new(0); // 0 = Fast

fn ppocr_slot() -> &'static Mutex<Option<CachedPpOcr>> {
    PPOCR_CACHE.get_or_init(|| Mutex::new(None))
}

pub fn active_tier() -> OcrTier {
    OcrTier::from_wire(ACTIVE_TIER.load(Ordering::Relaxed)).unwrap_or(OcrTier::Fast)
}

pub fn set_active_tier(tier: OcrTier) {
    let prev = active_tier();
    ACTIVE_TIER.store(tier.to_wire(), Ordering::Relaxed);
    if prev != tier {
        reset_engine();
    }
}

/// Immediately releases both in-process ONNX session and the isolated OCR worker subprocess.
pub fn reset_engine() {
    worker::reset();
    if let Some(mut guard) = ppocr_slot().try_lock() {
        *guard = None;
    } else {
        *ppocr_slot().lock() = None;
    }
}

pub fn is_engine_loaded() -> bool {
    worker::is_running()
        || ppocr_slot()
            .try_lock()
            .is_some_and(|guard| guard.is_some())
}

/// Asynchronously pre-warms the isolated OCR worker subprocess (spawns child + loads ONNX sessions)
/// while the user drags their selection rectangle on `Alt+Q` / OCR capture, hiding cold-start latency.
pub fn prewarm_async() {
    if worker::is_running() {
        return;
    }
    let tier = active_tier();
    worker::prewarm_async(tier);
}

/// Releases ONNX Runtime / worker subprocess memory after `idle_secs` of inactivity.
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
                "Unloading idle PP-OCR ({}) ONNX session after {}s inactivity",
                cached.tier.as_str(),
                cached.last_used.elapsed().as_secs()
            );
            *guard = None;
        }
    }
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

/// Adaptive 2x upscaling for small-to-medium UI crops (cards, chat snippets, tooltips, 100% DPI text)
/// while keeping full-screen/large crops at 1x to stay fast and memory-bounded.
pub(crate) fn choose_upscale_factor(width: u32, height: u32) -> f32 {
    let min_dim = width.min(height);
    let max_dim = width.max(height);
    let area = width as u64 * height as u64;
    if min_dim < 48 || max_dim < 220 || (min_dim < 320 && max_dim <= 960 && area <= 450_000) {
        2.0
    } else {
        1.0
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

fn build_engine_for_tier(tier: OcrTier) -> Result<CachedPpOcr, String> {
    let gpu = cfg!(all(windows, feature = "directml"))
        && std::env::var("YEAHSHOT_DIRECTML").as_deref() == Ok("1");
    if gpu {
        match build_session(tier, true) {
            Ok(engine) => return Ok(CachedPpOcr { tier, engine, accelerated:true, last_used: Instant::now() }),
            Err(e) => eprintln!("DirectML initialization failed, retrying on CPU: {e}"),
        }
    }
    Ok(CachedPpOcr { tier, engine:build_session(tier, false)?, accelerated:false, last_used: Instant::now() })
}

fn build_session(tier: OcrTier, gpu: bool) -> Result<OAROCR, String> {
    let paths = models::resolve_tier_paths(tier)?;
    let mut builder = OAROCRBuilder::new(paths.det, paths.rec, paths.dict);

    // High-resolution DBNet limits (1920px instead of default 960px) so 2K/4K screenshots
    // do not get downscaled and crush small UI characters.
    let det_cfg = match tier {
        OcrTier::Fast => TextDetectionConfig {
            score_threshold: 0.3,
            box_threshold: 0.55,
            unclip_ratio: 1.8,
            max_candidates: 2000,
            limit_side_len: Some(1920),
            limit_type: Some(LimitType::Max),
            max_side_len: Some(4000),
        },
        OcrTier::Balanced | OcrTier::Ultra => TextDetectionConfig {
            score_threshold: 0.2,
            box_threshold: 0.45,
            unclip_ratio: 1.4,
            max_candidates: 3000,
            limit_side_len: Some(1920),
            limit_type: Some(LimitType::Max),
            max_side_len: Some(4000),
        },
    };
    builder = builder.text_detection_config(det_cfg);
    if matches!(tier, OcrTier::Balanced | OcrTier::Ultra) {
        builder = builder.crop_strategy(CropStrategy::PerspectiveCubic);
    }

    let threads = std::env::var("YEAHSHOT_OCR_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| (1..=32).contains(n));
    let no_spin = std::env::var("YEAHSHOT_OCR_NOSPIN").as_deref() == Ok("1");
    if gpu || threads.is_some() || no_spin {
        use oar_ocr::core::config::OrtSessionConfig;
        let mut cfg = if gpu { OrtSessionConfig::auto().resolve_auto() } else { OrtSessionConfig::new() };
        if gpu && !cfg.has_accelerator_provider() {
            return Err("DirectML unavailable".into());
        }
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

    builder
        .build()
        .map_err(|e| format!("初始化 {} 推理引擎失败：{e}", tier.title()))
}

pub(super) fn warm_tier_with_fallback(
    tier: OcrTier,
    guard: &mut Option<CachedPpOcr>,
) -> Result<(), String> {
    if guard.as_ref().is_some_and(|c| c.tier == tier) {
        return Ok(());
    }
    *guard = None;
    match build_engine_for_tier(tier) {
        Ok(engine) => {
            *guard = Some(engine);
            Ok(())
        }
        Err(_) if tier != OcrTier::Fast => {
            let engine = build_engine_for_tier(OcrTier::Fast)?;
            *guard = Some(engine);
            Ok(())
        }
        Err(e) => Err(e),
    }
}

fn infer_single_tier(
    tier: OcrTier,
    width: u32,
    height: u32,
    padded_rgb: &RgbImage,
    guard: &mut Option<CachedPpOcr>,
    fallback_note: bool,
) -> Result<OcrOutput, String> {
    if guard.as_ref().is_none_or(|c| c.tier != tier) {
        *guard = None;
        let engine = build_engine_for_tier(tier)?;
        *guard = Some(engine);
    }

    let cached = guard.as_mut().unwrap();
    let pad = padding(width, height);
    let scale = choose_upscale_factor(width, height);

    let input_img = if scale > 1.01 {
        let nw = (padded_rgb.width() as f32 * scale).round() as u32;
        let nh = (padded_rgb.height() as f32 * scale).round() as u32;
        if let Some(pixels) =
            upscale::double::<3>(padded_rgb.as_raw(), padded_rgb.width(), padded_rgb.height())
        {
            RgbImage::from_raw(nw, nh, pixels).ok_or("Invalid scaled OCR image")?
        } else {
            image::imageops::resize(padded_rgb, nw, nh, FilterType::Triangle)
        }
    } else {
        padded_rgb.clone()
    };

    let results = cached.engine.predict(vec![input_img]);
    if results.is_err() && cached.accelerated {
        *guard = None;
        let engine = build_session(tier, false)?;
        *guard = Some(CachedPpOcr { tier, engine, accelerated:false, last_used: Instant::now() });
        return infer_single_tier(tier, width, height, padded_rgb, guard, fallback_note);
    }

    cached.last_used = Instant::now();
    let results = results.map_err(|e| format!("{} 推理失败：{e}", tier.title()))?;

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

    let engine_name = if fallback_note {
        "PP-OCRv4 Mobile (已回退内置兜底)".to_string()
    } else {
        tier.engine_label().to_string()
    };

    Ok(OcrOutput { engine_name, lines })
}

/// Runs inference for `desired_tier`, automatically falling back to bundled `OcrTier::Fast` (PP-OCRv4 Mobile)
/// if an optional downloaded tier (`Balanced`/`Ultra`) is missing or fails to initialize.
/// Never falls back to low-accuracy system WinRT OCR.
pub(super) fn infer_with_fallback(
    desired_tier: OcrTier,
    width: u32,
    height: u32,
    padded_rgb: RgbImage,
    guard: &mut Option<CachedPpOcr>,
) -> Result<OcrOutput, String> {
    if desired_tier != OcrTier::Fast {
        match infer_single_tier(desired_tier, width, height, &padded_rgb, guard, false) {
            Ok(out) => return Ok(out),
            Err(err) => {
                crate::diagnostics::append_log(
                    "WARN",
                    &format!(
                        "OCR tier '{}' unavailable ({err}), falling back to bundled PP-OCRv4 Mobile",
                        desired_tier.as_str()
                    ),
                );
                return infer_single_tier(OcrTier::Fast, width, height, &padded_rgb, guard, true)
                    .map_err(|fallback_err| {
                        crate::diagnostics::append_log(
                            "ERROR",
                            &format!("Bundled PP-OCRv4 fallback also failed: {fallback_err}"),
                        );
                        fallback_err
                    });
            }
        }
    }

    infer_single_tier(OcrTier::Fast, width, height, &padded_rgb, guard, false).map_err(|err| {
        crate::diagnostics::append_log("ERROR", &format!("PP-OCRv4 inference failed: {err}"));
        err
    })
}

fn recognize_inproc(image: RgbaView<'_>, tier: OcrTier) -> Result<OcrOutput, String> {
    let (width, height) = image.dimensions();
    let mut guard = ppocr_slot().lock();
    let fill = sample_border_median_rgb(image);
    let padded = build_padded_rgb(width, height, fill, |i, dest| {
        rgba_row(image.row(i), dest);
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    infer_with_fallback(tier, width, height, padded, &mut guard)
}

type Selection = (String, Vec<crate::layout::ParagraphBlock>);

/// Keep a crop borrowed through both inference and typography analysis.
pub fn recognize_frame(frame: &CapturedFrame, rect: [u32; 4]) -> Result<Selection, String> {
    let image = RgbaView::new(&frame.rgba, frame.width, frame.height)?.crop(rect)?;
    frame.selection_cache.recognize_view(rect, image)
}

/// One slot per immutable capture. The lock also coalesces concurrent requests
/// for the same selection. Never pin a fallback-degraded result or an error.
#[derive(Debug, Default)]
pub struct SelectionCache(parking_lot::Mutex<Option<([u32; 4], Selection)>>);

impl SelectionCache {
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
        if is_cacheable_engine(&result.0) && !result.1.is_empty() {
            *slot = Some((rect, result.clone()));
        }
        Ok(result)
    }
}

fn is_cacheable_engine(engine_name: &str) -> bool {
    engine_name.starts_with("PP-OCR") && !engine_name.contains("兜底")
}

/// Runs local offline OCR using the configured tier (`Fast` / `Balanced` / `Ultra`)
/// inside the isolated worker subprocess by default (100% OS memory reclaim on idle),
/// automatically falling back to bundled PP-OCRv4 Mobile if an optional tier is unavailable.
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
    let tier = active_tier();
    // Isolated subprocess by default so idle unload reclaims 100% of ONNX Runtime arena memory.
    let use_inproc = cfg!(test) || std::env::var("YEAHSHOT_OCR_INPROC").as_deref() == Ok("1");
    if use_inproc {
        recognize_inproc(image, tier)
    } else {
        worker::run(image, tier)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        cache
            .get_or_run(key, || make("PP-OCRv4 Mobile (已回退内置兜底)"))
            .unwrap();
        assert!(cache.cached(key).is_none());
        let first = cache
            .get_or_run(key, || make(OcrTier::Fast.engine_label()))
            .unwrap();
        assert_eq!(first.0, OcrTier::Fast.engine_label());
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

    #[test]
    fn adaptive_upscale_boosts_small_cards_but_keeps_large_screens_1x() {
        assert_eq!(choose_upscale_factor(148, 148), 2.0);
        assert_eq!(choose_upscale_factor(316, 146), 2.0);
        assert_eq!(choose_upscale_factor(600, 250), 2.0);
        assert_eq!(choose_upscale_factor(1920, 1080), 1.0);
        assert_eq!(choose_upscale_factor(1200, 700), 1.0);
    }

    #[test]
    fn test_ppocrv4_accuracy_on_dark_mode_crop() {
        let Ok(path) = std::env::var("YEAHSHOT_OCR_TEST_IMAGE") else {
            return;
        };
        if !std::path::Path::new(&path).exists() {
            return;
        }
        let img = image::open(&path).expect("open test image").to_rgba8();
        let tier = std::env::var("YEAHSHOT_OCR_TEST_TIER")
            .ok()
            .map(|s| OcrTier::from_str_lossy(&s))
            .unwrap_or(OcrTier::Fast);
        let start = Instant::now();
        let out = recognize_inproc(
            RgbaView::new(img.as_raw(), img.width(), img.height()).unwrap(),
            tier,
        )
        .expect("PP-OCR inference should succeed");
        #[cfg(all(windows, feature = "directml"))]
        if std::env::var("YEAHSHOT_DIRECTML").as_deref() == Ok("1") {
            assert!(ppocr_slot().lock().as_ref().unwrap().accelerated, "DirectML fell back to CPU");
        }
        println!("ENGINE: {}, cold {:?}", out.engine_name,start.elapsed());
        let mut elapsed = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            let again = recognize_inproc(RgbaView::new(img.as_raw(),img.width(),img.height()).unwrap(),tier).unwrap();
            elapsed.push(start.elapsed());
            assert_eq!(again.lines.iter().map(|l| &l.text).collect::<Vec<_>>(),
                       out.lines.iter().map(|l| &l.text).collect::<Vec<_>>());
        }
        elapsed.sort();
        println!("Warm median {:?}",elapsed[2]);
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
