pub mod crop_inpaint;
mod pan_hint;
#[cfg(target_arch = "x86_64")]
mod coarse_simd;
#[cfg(target_arch = "x86_64")]
mod packed;
#[cfg(target_arch = "x86_64")]
mod luma;
pub mod replay;
pub mod seam_blend;

pub use crop_inpaint::{CropAnalysis, CropRect, ExportMetrics, HoleMarkerDto};
use image::{imageops::FilterType, ImageBuffer, Rgba};
use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::path::Path;

const MAX_CANVAS_DIM: u32 = 9600;
pub(crate) const SHARP_CELL: usize = 16;
const EXPORT_TILE: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StitchCompositor {
    /// Proven v2.2.0 majority-first per-pixel consensus (default)
    LegacyPerPixel,
    /// Experimental v2.3.0 block-level MRF single-frame + local ±2px micro-align + gain comp + DP low-gradient seam
    ExperimentalBlockSeam,
    /// Full resolution consensus with coherent detail runs.
    HighDetail,
}

impl StitchCompositor {
    pub fn from_flag(experimental_seam: bool) -> Self {
        if experimental_seam {
            Self::ExperimentalBlockSeam
        } else {
            Self::LegacyPerPixel
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StitchMode {
    Scroll1d,
    Pan2d,
}

impl StitchMode {
    pub fn from_str(s: &str) -> Self {
        match s {
            "pan_2d" | "pan2d" | "map" => Self::Pan2d,
            _ => Self::Scroll1d,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StitchStatusDto {
    pub active: bool,
    pub mode: StitchMode,
    pub paused: bool,
    pub frame_count: usize,
    pub canvas_width: u32,
    pub canvas_height: u32,
    pub preview_version: u64,
    /// Normalized [0..1] current viewport rect inside the stitched panorama (for fog-of-war minimap)
    pub vp_norm_x: f32,
    pub vp_norm_y: f32,
    pub vp_norm_w: f32,
    pub vp_norm_h: f32,
    /// Normalized [0..1] live maximum clean inscribed rectangle preview inside the stitched panorama
    pub crop_norm_x: f32,
    pub crop_norm_y: f32,
    pub crop_norm_w: f32,
    pub crop_norm_h: f32,
    pub crop_width: u32,
    pub crop_height: u32,
    pub crop_area_pct: f32,
    pub bad_ratio_pct: f32,
    pub hole_markers: Vec<HoleMarkerDto>,
    pub hint: String,
}

/// Per-frame metadata passed by the live capture loop (or manual capture / tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct StitchFrameMeta {
    pub force_refresh_sharpness: bool,
    pub exclude_rect: Option<(usize, usize, usize, usize)>,
    /// Soft displacement prior in viewport-world coordinates `(-mouse_drag_dx, -mouse_drag_dy)`.
    pub mouse_prior: Option<(i32, i32)>,
    /// Whether the left mouse button is currently dragging inside the capture region.
    pub is_dragging: bool,
    /// When true (live 120ms background loop), prefer committing frames once motion settles,
    /// with a large-displacement safety net so continuous drags never lose tracking.
    pub live_stability_gate: bool,
}

pub(crate) struct AcceptedFrame {
    pub(crate) gx: i32,
    pub(crate) gy: i32,
    pub(crate) rgba: Vec<u8>,
    pub(crate) exclude_rect: Option<(usize, usize, usize, usize)>,
    pub(crate) is_stable: bool,
}

#[derive(Debug, Clone, Copy)]
struct MatchMetrics {
    inlier: f32,
    tex_inlier: f32,
    t_mad: f32,
    ncc: f32,
    tex_n: usize,
    score: f32,
}

#[derive(Clone, Copy, Default)]
struct PixelObs {
    r: u8,
    g: u8,
    b: u8,
    detail: u16,
    weight: u32,
}

/// Core 1D Scroll & 2D Map Pan-and-Stitch engine (Wave 1 upgraded).
///
/// - **1D Scroll**: automatically detects sticky top headers & bottom footers, strictly appends newly
///   exposed content rows with zero duplicate sections or half-line tearing.
/// - **2D Map Pan**:
///   1. 4x4 box-filtered anti-aliased grayscale downsampling + local gradient texture guard;
///   2. Movement-aware static UI detection + 8px morphological mask dilation (never stamps static UI
///      into unfilled pixels);
///   3. Mouse-drag soft prior fast-path -> full-overlap robust matching using Textured Inlier Ratio +
///      Inlier Ratio + Truncated MAD + Dual-Half consistency verification + Global canvas contradiction
///      rejection + zoom/scale-change detection;
///   4. Dual-track stability gating (prefers crisp settled keyframes, falls back to lower-weight transit
///      frames during long continuous drags);
///   5. Export-time 64x64 tiled zero-allocation Weighted Inlier-Consensus reconstruction across all
///      frames, automatically voting out hover popups, half-loaded tiles, and static overlays.
pub struct StitchSession {
    pub hd:bool,
    pub assist_target:(usize,u32),
    pub mode: StitchMode,
    pub region_x: i32,
    pub region_y: i32,
    pub region_w: u32,
    pub region_h: u32,
    pub paused: bool,
    pub preview_version: u64,
    pub last_hint: String,

    // Downsampled (1/4) box-filtered grayscale of previous accepted frame + gradient + static overlay counter
    ds_w: usize,
    ds_h: usize,
    last_gray_ds: Vec<u8>,
    last_grad_ds: Vec<u8>,
    last_gx: i32,
    last_gy: i32,
    static_hits: Vec<u8>,
    live_rebuilt_after_static: bool,

    // Stability & anomaly tracking for live capture loop
    prev_sample_ds: Vec<u8>,
    saw_motion_since_commit: bool,
    stable_ticks: u8,
    motion_ticks_since_commit: u16,
    consecutive_match_failures: u8,

    // Auto-detected sticky top header & bottom footer heights for 1D Scroll mode
    sticky_header_h: usize,
    sticky_footer_h: usize,

    // Accepted frames history (supports instant lossless Undo & final multi-frame consensus export!)
    frames: Vec<AcceptedFrame>,

    // Live-preview composited panorama bounding box in virtual coordinates
    min_x: i32,
    min_y: i32,
    canvas_w: u32,
    canvas_h: u32,
    canvas_rgba: Vec<u8>,
    /// Per-pixel filled mask: 0 = empty, 1 = clean non-static map pixel, 2 = provisional/frame-0 static fallback
    filled_mask: Vec<u8>,
    /// Per-pixel center-distance priority (0..255; higher = came from cleaner center of a frame, not edges)
    center_prio: Vec<u8>,
    /// Per-16x16-cell sharpness score (higher = crisper map tiles, replaces blurry/loading grey tiles)
    sharp_grid_w: usize,
    sharp_grid_h: usize,
    sharp_scores: Vec<u16>,

    // Cached preview JPEG bytes + live max-crop/hole analysis for zero-lag HUD minimap rendering
    preview_jpeg: Vec<u8>,
    live_crop_analysis: Option<CropAnalysis>,
}

/// 4x4 box-filtered (anti-aliased) grayscale downsampler so thin roads/text lines stay smooth
/// and produce broad, reliable correlation peaks during coarse 2D/1D search.
fn rgba_to_gray_ds(rgba: &[u8], w: u32, h: u32, factor: usize) -> (usize, usize, Vec<u8>) {
    let wu = w as usize;
    let hu = h as usize;
    let dw = (wu / factor).max(1);
    let dh = (hu / factor).max(1);
    let mut out = vec![0u8; dw * dh];
    #[cfg(target_arch = "x86_64")]
    if factor == 4
        && wu >= 16
        && hu >= 4
        && rgba.len() >= wu * hu * 4
        && is_x86_feature_detected!("avx2")
    {
        // SAFETY: AVX2 checked above. Only complete 4x4 blocks are sampled.
        unsafe {
            luma::downsample(rgba, wu, &mut out);
        }
        return (dw, dh, out);
    }
    let stride = wu * 4;
    for y in 0..dh {
        let y0 = y * factor;
        let y1 = (y0 + factor).min(hu);
        for x in 0..dw {
            let x0 = x * factor;
            let x1 = (x0 + factor).min(wu);
            let mut sum = 0u32;
            let mut cnt = 0u32;
            for sy in y0..y1 {
                let row_off = sy * stride;
                for sx in x0..x1 {
                    let idx = row_off + sx * 4;
                    let r = rgba[idx] as u32;
                    let g = rgba[idx + 1] as u32;
                    let b = rgba[idx + 2] as u32;
                    sum += (r * 77 + g * 150 + b * 29) >> 8;
                    cnt += 1;
                }
            }
            out[y * dw + x] = (sum / cnt.max(1)) as u8;
        }
    }
    (dw, dh, out)
}

/// Computes 1st-order edge gradient magnitude on a downsampled grayscale grid.
fn compute_grad_ds(gray: &[u8], dw: usize, dh: usize) -> Vec<u8> {
    let mut grad = vec![0u8; dw * dh];
    if dw < 2 || dh < 2 {
        return grad;
    }
    for y in 0..dh {
        let yn = (y + 1).min(dh - 1);
        for x in 0..dw {
            let xn = (x + 1).min(dw - 1);
            let c = gray[y * dw + x] as i32;
            let r = gray[y * dw + xn] as i32;
            let d = gray[yn * dw + x] as i32;
            let g = (c - r).abs() + (c - d).abs();
            grad[y * dw + x] = g.min(255) as u8;
        }
    }
    grad
}

/// Removes isolated 1-cell speckles (4-connected) and dilates the static-UI mask by `radius` cells
/// (`radius=1` on 1/4 grid => 4px full-res margin) so UI borders/shadows are masked without chewing holes in map edges.
fn clean_and_dilate_mask(raw: &[bool], dw: usize, dh: usize, radius: usize) -> Vec<bool> {
    let mut cleaned = vec![false; dw * dh];
    for y in 0..dh {
        for x in 0..dw {
            let idx = y * dw + x;
            if !raw[idx] {
                continue;
            }
            let has_neighbor = (x > 0 && raw[idx - 1])
                || (x + 1 < dw && raw[idx + 1])
                || (y > 0 && raw[idx - dw])
                || (y + 1 < dh && raw[idx + dw]);
            if has_neighbor {
                cleaned[idx] = true;
            }
        }
    }

    let mut mask = vec![false; dw * dh];
    for y in 0..dh {
        for x in 0..dw {
            if cleaned[y * dw + x] {
                let y0 = y.saturating_sub(radius);
                let y1 = (y + radius).min(dh - 1);
                let x0 = x.saturating_sub(radius);
                let x1 = (x + radius).min(dw - 1);
                for ny in y0..=y1 {
                    let row = ny * dw;
                    for nx in x0..=x1 {
                        mask[row + nx] = true;
                    }
                }
            }
        }
    }
    mask
}

fn dilate_static_mask(hits: &[u8], dw: usize, dh: usize, thresh: u8, radius: usize) -> Vec<bool> {
    let raw: Vec<bool> = hits.iter().map(|&h| h >= thresh).collect();
    clean_and_dilate_mask(&raw, dw, dh, radius)
}

/// Updates static-UI hit counters between two frames that moved by `(dx, dy)` in full-res pixels.
/// Distinguishes real screen-fixed UI from moving flat backgrounds (like ocean/grass) by ONLY
/// crediting pixels that contradict the shifted map content OR carry sharp UI edge contrast.
fn update_static_hits_from_pair(
    prev_ds: &[u8],
    cur_ds: &[u8],
    cur_grad_ds: &[u8],
    prev_rgba: &[u8],
    cur_rgba: &[u8],
    rw: usize,
    rh: usize,
    dw: usize,
    dh: usize,
    dx: i32,
    dy: i32,
    exclude_ds: Option<(usize, usize, usize, usize)>,
    static_hits: &mut [u8],
) {
    let dx_ds = (dx as f32 / 4.0).round() as isize;
    let dy_ds = (dy as f32 / 4.0).round() as isize;
    let stride = rw * 4;

    for y in 0..dh {
        let sy = (y * 4 + 2).min(rh.saturating_sub(1));
        for x in 0..dw {
            if is_in_exclude_rect(x, y, exclude_ds) {
                continue;
            }
            let i = y * dw + x;
            let a = prev_ds[i] as i32;
            let b = cur_ds[i] as i32;
            if (a - b).abs() <= 2 {
                let sx = (x * 4 + 2).min(rw.saturating_sub(1));
                let p_off = sy * stride + sx * 4;
                let rgb_diff = (prev_rgba[p_off] as i32 - cur_rgba[p_off] as i32).abs()
                    + (prev_rgba[p_off + 1] as i32 - cur_rgba[p_off + 1] as i32).abs()
                    + (prev_rgba[p_off + 2] as i32 - cur_rgba[p_off + 2] as i32).abs();
                if rgb_diff <= 12 {
                    let px = x as isize + dx_ds;
                    let py = y as isize + dy_ds;
                    let local_grad = cur_grad_ds[i];
                    if px >= 0 && (px as usize) < dw && py >= 0 && (py as usize) < dh {
                        let map_prev = prev_ds[(py as usize) * dw + (px as usize)] as i32;
                        let map_diff = (b - map_prev).abs();
                        if map_diff > 6 || local_grad >= 6 {
                            static_hits[i] = static_hits[i].saturating_add(2).min(16);
                        }
                    } else if local_grad >= 5 {
                        static_hits[i] = static_hits[i].saturating_add(2).min(16);
                    }
                    // Flat out-of-bounds pixels (e.g. uniform green park moving past edge) are NOT marked static!
                    continue;
                }
            }
            static_hits[i] = static_hits[i].saturating_sub(2);
        }
    }
}

#[inline]
fn luma_at(rgba: &[u8], stride: usize, x: usize, y: usize) -> i32 {
    let off = y * stride + x * 4;
    (rgba[off] as i32 * 77 + rgba[off + 1] as i32 * 150 + rgba[off + 2] as i32 * 29) >> 8
}

/// Returns `(luma_a, luma_b, color_aware_diff)` where `color_aware_diff` combines luminance diff
/// with max RGB channel diff so distinct colored posters with similar grayscale brightness never false-lock.
#[inline]
fn luma_and_color_diff(
    rgba_a: &[u8],
    stride_a: usize,
    ax: usize,
    ay: usize,
    rgba_b: &[u8],
    stride_b: usize,
    bx: usize,
    by: usize,
) -> (i32, i32, i32) {
    let oa = ay * stride_a + ax * 4;
    let ob = by * stride_b + bx * 4;
    let ar = rgba_a[oa] as i32;
    let ag = rgba_a[oa + 1] as i32;
    let ab = rgba_a[oa + 2] as i32;
    let br = rgba_b[ob] as i32;
    let bg = rgba_b[ob + 1] as i32;
    let bb = rgba_b[ob + 2] as i32;
    let la = (ar * 77 + ag * 150 + ab * 29) >> 8;
    let lb = (br * 77 + bg * 150 + bb * 29) >> 8;
    let rgb_max = (ar - br).abs().max((ag - bg).abs()).max((ab - bb).abs());
    (la, lb, (la - lb).abs().max(rgb_max / 2))
}

#[inline]
pub(crate) fn local_detail_1px(rgba: &[u8], w: usize, h: usize, sx: usize, sy: usize) -> u16 {
    let stride = w * 4;
    let c = luma_at(rgba, stride, sx, sy);
    let xl = sx.saturating_sub(1);
    let xr = (sx + 1).min(w - 1);
    let yu = sy.saturating_sub(1);
    let yd = (sy + 1).min(h - 1);
    let d = (c - luma_at(rgba, stride, xl, sy)).unsigned_abs()
        + (c - luma_at(rgba, stride, xr, sy)).unsigned_abs()
        + (c - luma_at(rgba, stride, sx, yu)).unsigned_abs()
        + (c - luma_at(rgba, stride, sx, yd)).unsigned_abs();
    d.min(u16::MAX as u32) as u16
}

fn block_sharpness(
    rgba: &[u8],
    w: usize,
    h: usize,
    x0: usize,
    y0: usize,
    bw: usize,
    bh: usize,
) -> u16 {
    let stride = w * 4;
    #[cfg(target_arch = "x86_64")]
    if bw == 16 && bh == 16 && x0 + 16 <= w && y0 + 16 <= h && is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 checked above, all 64 sample triples are inside the tile.
        return unsafe { luma::sharp(&rgba[y0 * stride + x0 * 4..], stride) };
    }
    let x1 = (x0 + bw).min(w.saturating_sub(1));
    let y1 = (y0 + bh).min(h.saturating_sub(1));
    let mut sum = 0u32;
    let mut cnt = 0u32;
    let mut y = y0;
    while y < y1 {
        let mut x = x0;
        while x < x1 {
            let c = luma_at(rgba, stride, x, y);
            let r = luma_at(rgba, stride, x + 1, y);
            let d = luma_at(rgba, stride, x, y + 1);
            sum += (c - r).unsigned_abs() + (c - d).unsigned_abs();
            cnt += 1;
            x += 2;
        }
        y += 2;
    }
    if cnt == 0 {
        0
    } else {
        (sum / cnt).min(u16::MAX as u32) as u16
    }
}

/// Computes normalized vertical center-distance priority (1..255) for 1D Scroll rows.
/// Outermost 8px of the scrolling content band get priority 1 so bottom-edge borders/arrows/shadows
/// are ALWAYS overwritten as soon as that page row scrolls up into the clean viewport interior!
fn compute_row_priority(sy: usize, content_top: usize, content_bot: usize) -> u8 {
    let h = content_bot.saturating_sub(content_top).max(1);
    let d_top = sy.saturating_sub(content_top) as f32;
    let d_bot = content_bot.saturating_sub(1).saturating_sub(sy) as f32;
    let d = d_top.min(d_bot);
    if d < 8.0 {
        return 1;
    }
    let margin = (h as f32 * 0.22).max(24.0);
    let norm = (d / margin).clamp(0.02, 1.0);
    (norm * 255.0).round() as u8
}

fn priority_margin(dimension: usize) -> f32 {
    (dimension as f32 * 0.18).max(20.0)
}

/// Computes normalized center-distance priority (1..255).
/// Pixels near the outer 18% frame border (where map buttons, copyright bars, and 1px browser edges live)
/// get low priority so they never overwrite clean interior map tiles captured in earlier frames.
pub(crate) fn compute_center_priority(sx: usize, sy: usize, rw: usize, rh: usize) -> u8 {
    let dx = sx.min(rw.saturating_sub(1).saturating_sub(sx)) as f32;
    let dy = sy.min(rh.saturating_sub(1).saturating_sub(sy)) as f32;
    let margin_x = priority_margin(rw);
    let margin_y = priority_margin(rh);
    let nx = (dx / margin_x).clamp(0.0, 1.0);
    let ny = (dy / margin_y).clamp(0.0, 1.0);
    if dx < 4.0 || dy < 4.0 {
        return 1;
    }
    let score = (nx.min(ny) * 0.65 + (nx * ny) * 0.35).clamp(0.02, 1.0);
    (score * 255.0).round() as u8
}

#[test]
fn folded_priority_matches_all_pixel_positions() {
    for (w,h) in [(1usize,1usize),(9,10),(81,63),(314,129),(1783,761)] {
        let mx=(priority_margin(w).ceil() as usize).min((w-1)/2);
        let my=priority_margin(h).ceil() as usize;
        for y in 0..h {
            for x in 0..w {
                let px=x.min(w-1-x).min(mx);
                let py=y.min(h-1-y).min(my);
                assert_eq!(compute_center_priority(px,py,w,h),compute_center_priority(x,y,w,h));
            }
        }
    }
}

/// Detects sticky (non-scrolling) top header and bottom footer row heights between two 1D scroll frames.
fn detect_sticky_bars(prev_rgba: &[u8], cur_rgba: &[u8], w: usize, h: usize) -> (usize, usize) {
    let stride = w * 4;
    let x_lo = (w as f32 * 0.08) as usize;
    let x_hi = (w as f32 * 0.92) as usize;
    let x_step = ((x_hi - x_lo) / 48).max(2);

    let row_is_static = |y: usize| -> bool {
        let mut diff = 0u32;
        let mut cnt = 0u32;
        let mut x = x_lo;
        while x < x_hi {
            let a = luma_at(prev_rgba, stride, x, y);
            let b = luma_at(cur_rgba, stride, x, y);
            diff += (a - b).unsigned_abs();
            cnt += 1;
            x += x_step;
        }
        cnt > 0 && (diff as f32 / cnt as f32) <= 2.2
    };

    let max_top = (h as f32 * 0.34) as usize;
    let mut top_h = 0usize;
    let mut non_static_run = 0usize;
    for y in 0..max_top {
        if row_is_static(y) {
            top_h = y + 1;
            non_static_run = 0;
        } else {
            non_static_run += 1;
            if non_static_run >= 6 {
                break;
            }
        }
    }
    if top_h < 16 {
        top_h = 0;
    }

    let max_bot = (h as f32 * 0.18) as usize;
    let mut bot_h = 0usize;
    non_static_run = 0;
    for offset in 0..max_bot {
        let y = h.saturating_sub(1 + offset);
        if row_is_static(y) {
            bot_h = offset + 1;
            non_static_run = 0;
        } else {
            non_static_run += 1;
            if non_static_run >= 6 {
                break;
            }
        }
    }
    if bot_h < 12 {
        bot_h = 0;
    }

    (top_h, bot_h)
}

#[inline]
pub(crate) fn is_in_exclude_rect(x: usize, y: usize, rect: Option<(usize, usize, usize, usize)>) -> bool {
    if let Some((ex, ey, ew, eh)) = rect {
        x >= ex && x < ex + ew && y >= ey && y < ey + eh
    } else {
        false
    }
}

fn exclude_to_ds(
    exclude_rect: Option<(usize, usize, usize, usize)>,
    dw: usize,
    dh: usize,
) -> Option<(usize, usize, usize, usize)> {
    exclude_rect.map(|(ex, ey, ew, eh)| {
        let x0 = ex / 4;
        let y0 = ey / 4;
        let x1 = ((ex + ew + 3) / 4).min(dw);
        let y1 = ((ey + eh + 3) / 4).min(dh);
        (x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
    })
}

/// Only the first twelve entries of the stable descending order reach refinement.
fn retain_peak(peaks: &mut Vec<(isize, isize, f32)>, candidate: (isize, isize, f32)) {
    retain_peak_by::<false>(peaks, candidate);
}

fn retain_peak_by<const GROUPED: bool>(
    peaks: &mut Vec<(isize, isize, f32)>,
    candidate: (isize, isize, f32),
) {
    const LIMIT: usize = 12;
    // Preserve the old row-major tie order even if quadrants run separately.
    let before = |p: &(isize, isize, f32)| {
        p.2 > candidate.2 || (p.2 == candidate.2 && (!GROUPED || (p.1, p.0) <= (candidate.1, candidate.0)))
    };
    if peaks.len() == LIMIT && before(&peaks[LIMIT - 1]) {
        return;
    }
    let at = peaks.partition_point(before);
    if peaks.len() == LIMIT {
        peaks.pop();
    }
    peaks.insert(at, candidate);
}

#[test]
fn bounded_peaks_preserve_stable_ties() {
    let mut all = Vec::new();
    let mut retained = Vec::with_capacity(12);
    for i in 0..600 {
        let point = (i, -i, (i * 37 % 19) as f32);
        all.push(point);
        retain_peak(&mut retained, point);
        all.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap());
        assert_eq!(retained, all[..all.len().min(12)]);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CoarseScore {
    inlier: f32,
    tex_inlier: f32,
    tex_n: usize,
    score: f32,
}

fn textured_score(inliers: usize, n: usize, tex_inliers: usize, tex_n: usize, mad: f64) -> CoarseScore {
    let inlier = inliers as f32 / n as f32;
    let tex_inlier = tex_inliers as f32 / tex_n as f32;
    let t_mad = (mad / n as f64) as f32;
    let score = tex_inlier * 55.0 + inlier * 45.0 - t_mad * 1.4;
    CoarseScore { inlier, tex_inlier, tex_n, score }
}

/// Robust 1/4-grid 2D shift evaluator using full overlapping non-static interior,
/// computing Textured Inlier Ratio, Overall Inlier Ratio, Truncated MAD, and NCC.
fn eval_ds_shift_robust(
    _valid: Option<&[u8]>,
    prev: &[u8],
    prev_grad: &[u8],
    cur: &[u8],
    static_mask: &[bool],
    dw: usize,
    dh: usize,
    exclude_ds: Option<(usize, usize, usize, usize)>,
    dx: isize,
    dy: isize,
) -> Option<CoarseScore> {
    let margin_x = (dw / 24).min(4);
    let margin_y = (dh / 24).min(4);

    let px_lo = (margin_x as isize).max(dx + margin_x as isize);
    let px_hi = ((dw - margin_x) as isize).min(dx + (dw - margin_x) as isize);
    let py_lo = (margin_y as isize).max(dy + margin_y as isize);
    let py_hi = ((dh - margin_y) as isize).min(dy + (dh - margin_y) as isize);

    if px_hi <= px_lo + 8 || py_hi <= py_lo + 8 {
        return None;
    }

    let ov_w = (px_hi - px_lo) as usize;
    let ov_h = (py_hi - py_lo) as usize;
    if ov_w * ov_h * 10 < dw * dh {
        // Require at least 10% area overlap to prevent degenerate corner locks
        return None;
    }

    let step = if ov_w * ov_h > 4800 { 2 } else { 1 };
    #[cfg(target_arch = "x86_64")]
    if let Some(valid) = _valid.filter(|_| step == 2 && ov_w >= 16) {
        let m = coarse_simd::count(
            prev, prev_grad, cur, valid, dw,
            py_lo as usize * dw + px_lo as usize,
            (py_lo - dy) as usize * dw + (px_lo - dx) as usize,
            ov_w, ov_h,
        );
        if m.n < 48 { return None; }
        if m.tex_n >= 12 {
            return Some(textured_score(m.inliers, m.n, m.tex_inliers, m.tex_n, m.mad as f64));
        }
    }
    let mut sum_a = 0f64;
    let mut sum_b = 0f64;
    let mut sum_aa = 0f64;
    let mut sum_bb = 0f64;
    let mut sum_ab = 0f64;
    let mut t_mad = 0f64;
    let mut inliers = 0usize;
    let mut tex_inliers = 0usize;
    let mut tex_n = 0usize;
    let mut n = 0usize;

    let mut py = py_lo as usize;
    let py_end = py_hi as usize;
    let px_start = px_lo as usize;
    let px_end = px_hi as usize;

    while py < py_end {
        let cy = (py as isize - dy) as usize;
        let prow = py * dw;
        let crow = cy * dw;
        let mut px = px_start;
        while px < px_end {
            let cx = (px as isize - dx) as usize;
            let pidx = prow + px;
            let cidx = crow + cx;
            if !static_mask[pidx]
                && !static_mask[cidx]
                && !is_in_exclude_rect(px, py, exclude_ds)
                && !is_in_exclude_rect(cx, cy, exclude_ds)
            {
                let a = prev[pidx] as i32;
                let b = cur[cidx] as i32;
                let diff = (a - b).abs();
                if diff <= 8 {
                    inliers += 1;
                }
                if prev_grad[pidx] >= 10 {
                    tex_n += 1;
                    if diff <= 11 {
                        tex_inliers += 1;
                    }
                }
                t_mad += diff.min(32) as f64;
                let af = a as f64;
                let bf = b as f64;
                sum_a += af;
                sum_b += bf;
                sum_aa += af * af;
                sum_bb += bf * bf;
                sum_ab += af * bf;
                n += 1;
            }
            px += step;
        }
        py += step;
    }

    if n < 48 {
        return None;
    }

    if tex_n >= 12 {
        return Some(textured_score(inliers, n, tex_inliers, tex_n, t_mad));
    }
    let nf = n as f64;
    let ma = sum_a / nf;
    let mb = sum_b / nf;
    let va = (sum_aa - nf * ma * ma).max(0.0);
    let vb = (sum_bb - nf * mb * mb).max(0.0);
    let denom = (va * vb).sqrt();
    let ncc = if denom < 1e-3 {
        if t_mad / nf < 3.5 { 0.80 } else { 0.0 }
    } else {
        ((sum_ab - nf * ma * mb) / denom) as f32
    };

    let inlier = inliers as f32 / n as f32;
    let tex_inlier = if tex_n >= 10 {
        tex_inliers as f32 / tex_n as f32
    } else {
        inlier
    };
    let t_mad_f = (t_mad / nf) as f32;
    let score = inlier * 65.0 + ncc.max(0.0) * 35.0 - t_mad_f * 1.6;
    Some(CoarseScore {
        inlier,
        tex_inlier,
        tex_n,
        score,
    })
}

/// Robust 1D Scroll evaluator on 1/4 grid using full overlapping non-static content band
/// (excluding rightmost 12% scrollbar / floating-button strip) with Textured Inlier Ratio + Truncated MAD + NCC.
fn eval_1d_shift_ds_robust(
    prev: &[u8],
    prev_grad: &[u8],
    cur: &[u8],
    static_mask: &[bool],
    dw: usize,
    content_top: usize,
    content_bot: usize,
    exclude_ds: Option<(usize, usize, usize, usize)>,
    dy: isize,
) -> Option<MatchMetrics> {
    if dy <= 0 {
        return None;
    }
    let dyu = dy as usize;
    let py_start = content_top + dyu;
    if py_start + 6 >= content_bot {
        return None;
    }

    // Exclude outer 6% left and 12% right (where browser scrollbars and right-side floating buttons live)
    let x_lo = (dw as f32 * 0.06) as usize;
    let x_hi = (dw as f32 * 0.88) as usize;
    if x_hi <= x_lo + 8 {
        return None;
    }

    let ov_h = content_bot - py_start;
    let ov_w = x_hi - x_lo;
    let step = if ov_w * ov_h > 4500 { 2 } else { 1 };

    let mut sum_a = 0f64;
    let mut sum_b = 0f64;
    let mut sum_aa = 0f64;
    let mut sum_bb = 0f64;
    let mut sum_ab = 0f64;
    let mut t_mad = 0f64;
    let mut inliers = 0usize;
    let mut tex_inliers = 0usize;
    let mut tex_n = 0usize;
    let mut n = 0usize;

    let mut py = py_start;
    while py < content_bot {
        let cy = py - dyu;
        let prow = py * dw;
        let crow = cy * dw;
        let mut px = x_lo;
        while px < x_hi {
            let pidx = prow + px;
            let cidx = crow + px;
            if !static_mask[pidx]
                && !static_mask[cidx]
                && !is_in_exclude_rect(px, py, exclude_ds)
                && !is_in_exclude_rect(px, cy, exclude_ds)
            {
                let a = prev[pidx] as i32;
                let b = cur[cidx] as i32;
                let diff = (a - b).abs();
                if diff <= 8 {
                    inliers += 1;
                }
                if prev_grad[pidx] >= 10 {
                    tex_n += 1;
                    if diff <= 11 {
                        tex_inliers += 1;
                    }
                }
                t_mad += diff.min(32) as f64;
                let af = a as f64;
                let bf = b as f64;
                sum_a += af;
                sum_b += bf;
                sum_aa += af * af;
                sum_bb += bf * bf;
                sum_ab += af * bf;
                n += 1;
            }
            px += step;
        }
        py += step;
    }

    if n < 36 {
        return None;
    }

    let nf = n as f64;
    let ma = sum_a / nf;
    let mb = sum_b / nf;
    let va = (sum_aa - nf * ma * ma).max(0.0);
    let vb = (sum_bb - nf * mb * mb).max(0.0);
    let denom = (va * vb).sqrt();
    let ncc = if denom < 1e-3 {
        if t_mad / nf < 3.5 { 0.80 } else { 0.0 }
    } else {
        ((sum_ab - nf * ma * mb) / denom) as f32
    };

    let inlier = inliers as f32 / n as f32;
    let tex_inlier = if tex_n >= 10 {
        tex_inliers as f32 / tex_n as f32
    } else {
        inlier
    };
    let t_mad_f = (t_mad / nf) as f32;
    let score = if tex_n >= 12 {
        tex_inlier * 55.0 + inlier * 45.0 - t_mad_f * 1.4
    } else {
        inlier * 65.0 + ncc.max(0.0) * 35.0 - t_mad_f * 1.6
    };

    Some(MatchMetrics {
        inlier,
        tex_inlier,
        t_mad: t_mad_f,
        ncc,
        tex_n,
        score,
    })
}

/// Full-resolution 1px verification & refinement using Textured Inlier Ratio + Truncated MAD + NCC.
fn refine_full_res_robust(
    prev_rgba: &[u8],
    cur_rgba: &[u8],
    static_mask: &[bool],
    dw: usize,
    dh: usize,
    w: usize,
    h: usize,
    y_min_valid: usize,
    y_max_valid: usize,
    exclude_rect: Option<(usize, usize, usize, usize)>,
    dx0: i32,
    dy0: i32,
    search_r: i32,
    restrict_x_zero: bool,
    hd: bool,
) -> Option<(i32, i32, MatchMetrics)> {
    let stride = w * 4;
    let x_margin = (w as f32 * 0.06).max(6.0) as i32;
    let x_lo = x_margin;
    let x_hi = (w as i32) - x_margin;
    let y_lo = y_min_valid.max((h as f32 * 0.06) as usize) as i32;
    let y_hi = y_max_valid.min((h as f32 * 0.94) as usize) as i32;
    if y_hi <= y_lo + 20 || x_hi <= x_lo + 20 {
        return None;
    }

    let eval = |dx: i32, dy: i32, fine:bool| -> Option<MatchMetrics> {
        let px_lo = x_lo.max(dx + x_lo);
        let px_hi = x_hi.min(dx + x_hi);
        let py_lo = y_lo.max(dy + y_lo);
        let py_hi = y_hi.min(dy + y_hi);
        if px_hi <= px_lo + 20 || py_hi <= py_lo + 20 {
            return None;
        }

        let step_x = (((px_hi - px_lo) / 36).max(3)) as i32;
        let step_y = (((py_hi - py_lo) / 30).max(3)) as i32;

        let (step_x,step_y)=if fine { (step_x.min(8),step_y.min(8)) } else { (step_x,step_y) };
        let mut sum_a = 0f64;
        let mut sum_b = 0f64;
        let mut sum_aa = 0f64;
        let mut sum_bb = 0f64;
        let mut sum_ab = 0f64;
        let mut t_mad = 0f64;
        let mut inliers = 0usize;
        let mut tex_inliers = 0usize;
        let mut tex_n = 0usize;
        let mut n = 0usize;

        let mut py = py_lo;
        while py < py_hi {
            let cy = py - dy;
            let pyu = py as usize;
            let cyu = cy as usize;
            let p_ds_y = (pyu / 4).min(dh - 1);
            let c_ds_y = (cyu / 4).min(dh - 1);
            let mut px = px_lo;
            while px < px_hi {
                let cx = px - dx;
                let pxu = px as usize;
                let cxu = cx as usize;
                let p_ds_x = (pxu / 4).min(dw - 1);
                let c_ds_x = (cxu / 4).min(dw - 1);
                if !static_mask[p_ds_y * dw + p_ds_x]
                    && !static_mask[c_ds_y * dw + c_ds_x]
                    && !is_in_exclude_rect(pxu, pyu, exclude_rect)
                    && !is_in_exclude_rect(cxu, cyu, exclude_rect)
                {
                    let (a, b, diff) =
                        luma_and_color_diff(prev_rgba, stride, pxu, pyu, cur_rgba, stride, cxu, cyu);
                    if diff <= 8 {
                        inliers += 1;
                    }
                    // Local gradient on prev to detect roads/text/edges
                    let ax1 = (pxu + 2).min(w - 1);
                    let ay1 = (pyu + 2).min(h - 1);
                    let g = (a - luma_at(prev_rgba, stride, ax1, pyu)).abs()
                        + (a - luma_at(prev_rgba, stride, pxu, ay1)).abs();
                    if g >= 14 {
                        tex_n += 1;
                        if diff <= 12 {
                            tex_inliers += 1;
                        }
                    }
                    t_mad += diff.min(36) as f64;
                    let af = a as f64;
                    let bf = b as f64;
                    sum_a += af;
                    sum_b += bf;
                    sum_aa += af * af;
                    sum_bb += bf * bf;
                    sum_ab += af * bf;
                    n += 1;
                }
                px += step_x;
            }
            py += step_y;
        }

        if n < 64 {
            return None;
        }
        let nf = n as f64;
        let ma = sum_a / nf;
        let mb = sum_b / nf;
        let va = (sum_aa - nf * ma * ma).max(0.0);
        let vb = (sum_bb - nf * mb * mb).max(0.0);
        let denom = (va * vb).sqrt();
        let ncc = if denom < 1e-3 {
            // Flat-on-flat overlap (e.g. blank white canvas margins) carries zero displacement
            // constraint and must NEVER receive a synthetic 0.85 NCC pass!
            if tex_n >= 8 && t_mad / nf < 3.5 { 0.85 } else { 0.0 }
        } else {
            ((sum_ab - nf * ma * mb) / denom) as f32
        };

        let inlier = inliers as f32 / n as f32;
        let tex_inlier = if tex_n >= 12 {
            tex_inliers as f32 / tex_n as f32
        } else {
            inlier
        };
        let t_mad_f = (t_mad / nf) as f32;
        let score = if tex_n >= 16 {
            tex_inlier * 55.0 + inlier * 45.0 - t_mad_f * 1.5
        } else {
            inlier * 65.0 + ncc.max(0.0) * 35.0 - t_mad_f * 1.6
        };

        Some(MatchMetrics {
            inlier,
            tex_inlier,
            t_mad: t_mad_f,
            ncc,
            tex_n,
            score,
        })
    };

    let mut best: Option<(i32, i32, MatchMetrics)> = None;

    let x_range = if restrict_x_zero { 0..=0 } else { -search_r..=search_r };
    for ovy in (-search_r..=search_r).step_by(2) {
        for ovx in x_range.clone().step_by(2) {
            let dx = if restrict_x_zero { 0 } else { dx0 + ovx };
            let dy = dy0 + ovy;
            if let Some(m) = eval(dx, dy,false) {
                if best.map_or(true, |(_, _, bm)| m.score > bm.score) {
                    best = Some((dx, dy, m));
                }
            }
        }
    }

    let (cx0, cy0, _) = best?;
    if hd {best=None;}
    let x1_range = if restrict_x_zero { 0..=0 } else { -2..=2 };
    for ovy in -2..=2 {
        for ovx in x1_range.clone() {
            let dx = if restrict_x_zero { 0 } else { cx0 + ovx };
            let dy = cy0 + ovy;
            if let Some(m) = eval(dx, dy,hd) {
                if best.map_or(true, |(_, _, bm)| m.score > bm.score) {
                    best = Some((dx, dy, m));
                }
            }
        }
    }

    best
}

/// Dual-half consistency verification on full-res overlap:
/// splits the overlapping non-static region along its longer axis into two halves and checks that
/// BOTH halves independently support `(dx, dy)`. Rejects zoom/scale changes and single-road false locks.
fn verify_dual_half_full_res(
    prev_rgba: &[u8],
    cur_rgba: &[u8],
    static_mask: &[bool],
    dw: usize,
    dh: usize,
    w: usize,
    h: usize,
    exclude_rect: Option<(usize, usize, usize, usize)>,
    dx: i32,
    dy: i32,
) -> bool {
    let stride = w * 4;
    let x_margin = (w as f32 * 0.06).max(6.0) as i32;
    let y_margin = (h as f32 * 0.06).max(6.0) as i32;
    let px_lo = x_margin.max(dx + x_margin);
    let px_hi = ((w as i32) - x_margin).min(dx + (w as i32) - x_margin);
    let py_lo = y_margin.max(dy + y_margin);
    let py_hi = ((h as i32) - y_margin).min(dy + (h as i32) - y_margin);

    let ov_w = px_hi - px_lo;
    let ov_h = py_hi - py_lo;
    if ov_w < 40 || ov_h < 40 {
        return false;
    }

    let split_x = ov_w >= ov_h;
    let mid_x = px_lo + ov_w / 2;
    let mid_y = py_lo + ov_h / 2;

    let step_x = (ov_w / 32).max(3);
    let step_y = (ov_h / 28).max(3);

    let mut n = [0usize; 2];
    let mut inl = [0usize; 2];
    let mut tex_n = [0usize; 2];
    let mut tex_inl = [0usize; 2];

    let mut py = py_lo;
    while py < py_hi {
        let cy = py - dy;
        let pyu = py as usize;
        let cyu = cy as usize;
        let p_ds_y = (pyu / 4).min(dh - 1);
        let c_ds_y = (cyu / 4).min(dh - 1);
        let mut px = px_lo;
        while px < px_hi {
            let cx = px - dx;
            let pxu = px as usize;
            let cxu = cx as usize;
            let p_ds_x = (pxu / 4).min(dw - 1);
            let c_ds_x = (cxu / 4).min(dw - 1);
            if !static_mask[p_ds_y * dw + p_ds_x]
                && !static_mask[c_ds_y * dw + c_ds_x]
                && !is_in_exclude_rect(pxu, pyu, exclude_rect)
                && !is_in_exclude_rect(cxu, cyu, exclude_rect)
            {
                let h_idx = if split_x {
                    if px < mid_x { 0 } else { 1 }
                } else if py < mid_y {
                    0
                } else {
                    1
                };
                let (a, _b, diff) =
                    luma_and_color_diff(prev_rgba, stride, pxu, pyu, cur_rgba, stride, cxu, cyu);
                n[h_idx] += 1;
                if diff <= 10 {
                    inl[h_idx] += 1;
                }
                let ax1 = (pxu + 2).min(w - 1);
                let ay1 = (pyu + 2).min(h - 1);
                let g = (a - luma_at(prev_rgba, stride, ax1, pyu)).abs()
                    + (a - luma_at(prev_rgba, stride, pxu, ay1)).abs();
                if g >= 14 {
                    tex_n[h_idx] += 1;
                    if diff <= 14 {
                        tex_inl[h_idx] += 1;
                    }
                }
            }
            px += step_x;
        }
        py += step_y;
    }

    for k in 0..2 {
        if n[k] >= 28 {
            let r_inl = inl[k] as f32 / n[k] as f32;
            if r_inl < 0.42 {
                return false;
            }
            if tex_n[k] >= 12 {
                let r_tex = tex_inl[k] as f32 / tex_n[k] as f32;
                if r_tex < 0.30 {
                    return false;
                }
            }
        }
    }
    true
}

/// Expand a tightly packed canvas in place. The destination of each row
/// is never before its source, so moving bottom-up preserves unread rows.
fn expand_rows<const N: usize>(
    data: &mut Vec<u8>, old: (usize, usize), new: (usize, usize),
    shift: (usize, usize), background: [u8; N],
) {
    let (w,h) = old;
    let (nw,nh) = new;
    let (x,y) = shift;
    debug_assert!(w+x <= nw && h+y <= nh && data.len() == w*h*N);
    let len = nw*nh*N;
    data.reserve_exact(len-data.len());
    data.resize(len,0);
    let fill = |buf: &mut [u8]| {
        for px in buf.chunks_exact_mut(N) {
            px.copy_from_slice(&background);
        }
    };
    for row in (0..h).rev() {
        let dst = (row+y)*nw*N;
        let src = row*w*N;
        if dst+x*N != src {
            data.copy_within(src..src+w*N, dst+x*N);
        }
        fill(&mut data[dst..dst+x*N]);
        fill(&mut data[dst+(x+w)*N..dst+nw*N]);
    }
    fill(&mut data[..y*nw*N]);
    fill(&mut data[(y+h)*nw*N..]);
}

#[test]
fn growing_canvas_preserves_every_row_and_fills_margins() {
    for (w,h) in [(1,1),(13,9),(129,61)] {
        let original: Vec<u8> = (0..w*h*4).map(|i| (i%251) as u8).collect();
        for (left,top,right,bottom) in [(0,0,0,2),(0,0,7,0),(4,0,0,0),(0,3,0,0),(1,3,2,6)] {
            let (nw,nh)=(left+w+right,top+h+bottom);
            let mut actual=original.clone();
            let bg=[15,23,42,255];
            expand_rows(&mut actual,(w,h),(nw,nh),(left,top),bg);
            let mut expected=bg.repeat(nw*nh);
            for i in 0..h {
                let dst=((i+top)*nw+left)*4;
                expected[dst..dst+w*4].copy_from_slice(&original[i*w*4..(i+1)*w*4]);
            }
            assert_eq!(actual,expected);
        }
    }
}

impl StitchSession {
    pub fn new(
        mode: StitchMode,
        region_x: i32,
        region_y: i32,
        region_w: u32,
        region_h: u32,
        initial_rgba: Vec<u8>,
    ) -> Self {
        let (ds_w, ds_h, ds_gray) = rgba_to_gray_ds(&initial_rgba, region_w, region_h, 4);
        let ds_grad = compute_grad_ds(&ds_gray, ds_w, ds_h);
        let hint = match mode {
            StitchMode::Scroll1d => "向下滚动或选择自动滚动".to_string(),
            StitchMode::Pan2d => "拖动画布后稍作停留".to_string(),
        };

        let mut sess = Self {
            mode,
            region_x,
            region_y,
            region_w,
            region_h,
            paused: false,
            preview_version: 1,
            hd:false,assist_target:(0,0),
            last_hint: hint,
            ds_w,
            ds_h,
            last_gray_ds: ds_gray.clone(),
            last_grad_ds: ds_grad,
            last_gx: 0,
            last_gy: 0,
            static_hits: vec![0u8; ds_w * ds_h],
            live_rebuilt_after_static: false,
            prev_sample_ds: ds_gray,
            saw_motion_since_commit: false,
            stable_ticks: 0,
            motion_ticks_since_commit: 0,
            consecutive_match_failures: 0,
            sticky_header_h: 0,
            sticky_footer_h: 0,
            frames: vec![AcceptedFrame {
                gx: 0,
                gy: 0,
                rgba: initial_rgba,
                exclude_rect: None,
                is_stable: true,
            }],
            min_x: 0,
            min_y: 0,
            canvas_w: region_w,
            canvas_h: region_h,
            canvas_rgba: Vec::new(),
            filled_mask: Vec::new(),
            center_prio: Vec::new(),
            sharp_grid_w: 0,
            sharp_grid_h: 0,
            sharp_scores: Vec::new(),
            preview_jpeg: Vec::new(),
            live_crop_analysis: None,
        };

        sess.rebuild_canvas_from_frames();
        sess.refresh_preview_jpeg();
        sess
    }

    fn current_static_thresh(&self) -> u8 {
        if self.frames.len() <= 2 { 2 } else { 3 }
    }

    fn current_static_mask(&self) -> Vec<bool> {
        dilate_static_mask(
            &self.static_hits,
            self.ds_w,
            self.ds_h,
            self.current_static_thresh(),
            1,
        )
    }

    fn init_canvas_buffers(&mut self, min_x: i32, min_y: i32, w: u32, h: u32) {
        self.min_x = min_x;
        self.min_y = min_y;
        self.canvas_w = w;
        self.canvas_h = h;
        let px_cnt = (w as usize) * (h as usize);
        self.canvas_rgba = vec![0u8; px_cnt * 4];
        for px in self.canvas_rgba.chunks_exact_mut(4) {
            px[0] = 15;
            px[1] = 23;
            px[2] = 42;
            px[3] = 255;
        }
        self.filled_mask = vec![0u8; px_cnt];
        self.center_prio = vec![0u8; px_cnt];
        self.sharp_grid_w = ((w as usize) + SHARP_CELL - 1) / SHARP_CELL;
        self.sharp_grid_h = ((h as usize) + SHARP_CELL - 1) / SHARP_CELL;
        self.sharp_scores = vec![0u16; self.sharp_grid_w * self.sharp_grid_h];
    }

    fn blend_frame_into_canvas(
        &mut self,
        gx: i32,
        gy: i32,
        rgba: &[u8],
        is_first: bool,
        is_stable: bool,
        exclude_rect: Option<(usize, usize, usize, usize)>,
        static_mask: &[bool],
    ) {
        let rw = self.region_w as usize;
        let rh = self.region_h as usize;
        let cw = self.canvas_w as usize;
        let ch = self.canvas_h as usize;

        let off_x = (gx - self.min_x) as isize;
        let off_y = (gy - self.min_y) as isize;
        let src_stride = rw * 4;
        let dst_stride = cw * 4;

        // ---- 1D SCROLL MODE: row-priority clean live blending (per-frame consistency runs at export) ----
        if self.mode == StitchMode::Scroll1d && !is_first {
            let sy_start = self.sticky_header_h.min(rh.saturating_sub(8));
            let sy_end = rh.saturating_sub(self.sticky_footer_h).max(sy_start + 1);

            for sy in sy_start..sy_end {
                let dy = off_y + sy as isize;
                if dy < 0 || dy >= ch as isize {
                    continue;
                }
                let dyu = dy as usize;
                let row_prio = compute_row_priority(sy, sy_start, sy_end);

                for sx in 0..rw {
                    if is_in_exclude_rect(sx, sy, exclude_rect) {
                        continue;
                    }
                    let dx = off_x + sx as isize;
                    if dx < 0 || dx >= cw as isize {
                        continue;
                    }
                    let dxu = dx as usize;
                    let dst_px_idx = dyu * cw + dxu;
                    let s_idx = sy * src_stride + sx * 4;
                    let d_idx = dyu * dst_stride + dxu * 4;

                    let already = self.filled_mask[dst_px_idx] != 0;
                    if !already || row_prio > self.center_prio[dst_px_idx].saturating_add(10) {
                        self.canvas_rgba[d_idx..d_idx + 4].copy_from_slice(&rgba[s_idx..s_idx + 4]);
                        self.filled_mask[dst_px_idx] = 1;
                        self.center_prio[dst_px_idx] = row_prio;
                    }
                }
            }
            if self.sticky_footer_h > 0 {
                let sy_foot_start = rh.saturating_sub(self.sticky_footer_h);
                for sy in sy_foot_start..rh {
                    let dy = off_y + sy as isize;
                    if dy < 0 || dy >= ch as isize {
                        continue;
                    }
                    let dyu = dy as usize;
                    let dst_off = dyu * dst_stride;
                    let src_off = sy * src_stride;
                    let copy_len = (rw * 4).min(dst_stride);
                    self.canvas_rgba[dst_off..dst_off + copy_len]
                        .copy_from_slice(&rgba[src_off..src_off + copy_len]);
                    for sx in 0..rw.min(cw) {
                        self.filled_mask[dyu * cw + sx] = 1;
                        self.center_prio[dyu * cw + sx] = 1;
                    }
                }
            }
            return;
        }

        // ---- 2D PAN MODE (and Frame 0): Static-UI-Free Live Preview Blending ----
        let cells_x = (rw + SHARP_CELL - 1) / SHARP_CELL;
        let mut frame_sharp = vec![0u16; cells_x];
        let feather = if is_first { 0usize } else { 18usize };
        let has_static_knowledge = self.frames.len() >= 2;
        // Center priority is symmetric about both axes and saturates beyond
        // the margin. Only the edge strips require distinct rows.
        let max_x = (priority_margin(rw).ceil() as usize).min(rw.saturating_sub(1) / 2);
        let max_y = priority_margin(rh).ceil() as usize;
        let mut priorities = vec![0u8; rw];
        let mut previous_y = usize::MAX;

        for sy in 0..rh {
            let dy = off_y + sy as isize;
            if dy < 0 || dy >= ch as isize {
                continue;
            }
            let dyu = dy as usize;
            let ds_y = (sy / 4).min(self.ds_h - 1);
            if sy % SHARP_CELL == 0 || sy as isize + off_y == 0 {
                for (cx, score) in frame_sharp.iter_mut().enumerate() {
                    *score = block_sharpness(
                        rgba,
                        rw,
                        rh,
                        cx * SHARP_CELL,
                        sy / SHARP_CELL * SHARP_CELL,
                        SHARP_CELL,
                        SHARP_CELL,
                    );
                }
            }
            let cell_dy = dyu / SHARP_CELL;
            let edge_y = sy.min(rh - 1 - sy).min(max_y);
            if edge_y != previous_y {
                for (x, dst) in priorities[..=max_x].iter_mut().enumerate() {
                    let p = compute_center_priority(x, edge_y, rw, rh);
                    *dst = if is_stable { p } else { (p / 2).max(1) };
                }
                let center = priorities[max_x];
                priorities[max_x..rw - max_x].fill(center);
                for x in 0..max_x {
                    priorities[rw - 1 - x] = priorities[x];
                }
                previous_y = edge_y;
            }

            for start in (0..rw).step_by(SHARP_CELL) {
                let end = (start + SHARP_CELL).min(rw);
                let new_sharp = frame_sharp[start / SHARP_CELL];
                #[cfg(target_arch = "x86_64")]
                if end - start == 16
                    && off_x + start as isize >= 0
                    && off_x + end as isize <= cw as isize
                {
                    let from = sy * src_stride + start * 4;
                    let ds_w = self.ds_w;
                    let clear = || {
                        if exclude_rect.is_some_and(|(ex, ey, ew, eh)| {
                            sy >= ey && sy < ey + eh && end > ex && start < ex + ew
                        }) {
                            return false;
                        }
                        let ds = ds_y * ds_w;
                        !has_static_knowledge
                            || !static_mask[ds + (start / 4).min(ds_w - 1)
                                ..=ds + ((end - 1) / 4).min(ds_w - 1)]
                                .contains(&true)
                    };
                    if self.blend_run(
                        (off_x + start as isize) as usize,
                        dyu,
                        &rgba[from..from + 64],
                        &priorities[start..end],
                        new_sharp,
                        clear,
                    ) {
                        continue;
                    }
                }
                for sx in start..end {
                    if is_in_exclude_rect(sx, sy, exclude_rect) {
                        continue;
                    }
                    let dx = off_x + sx as isize;
                    if dx < 0 || dx >= cw as isize {
                        continue;
                    }
                    let dxu = dx as usize;
                    let dst_px_idx = dyu * cw + dxu;
                    let ds_x = (sx / 4).min(self.ds_w - 1);
                    let is_static_ui = has_static_knowledge && static_mask[ds_y * self.ds_w + ds_x];

                    // P0 CRITICAL FIX: NEVER write detected static UI pixels into ANY pixel (filled OR unfilled)!
                    if is_static_ui {
                        continue;
                    }

                    let existing_mask = self.filled_mask[dst_px_idx];
                    let cell_dx = dxu / SHARP_CELL;
                    let old_sharp_idx = cell_dy * self.sharp_grid_w + cell_dx;
                    let old_sharp = self.sharp_scores[old_sharp_idx];

                    // Even maximum center priority cannot beat a sufficiently
                    // strong existing pixel unless the new tile repairs blur.
                    let old_prio = self.center_prio[dst_px_idx];
                    let max_prio: u8 = if is_stable { 255 } else { 127 };
                    if existing_mask == 1
                        && old_prio >= max_prio - 16
                        && (old_sharp > 4 || new_sharp < 8)
                    {
                        continue;
                    }
                    let new_prio = priorities[sx];

                    let s_idx = sy * src_stride + sx * 4;
                    let d_idx = dyu * dst_stride + dxu * 4;

                    if existing_mask != 1 {
                        // Empty (0) or provisional static fallback (2) -> immediately write clean map pixel
                        self.canvas_rgba[d_idx..d_idx + 4].copy_from_slice(&rgba[s_idx..s_idx + 4]);
                        self.filled_mask[dst_px_idx] = 1;
                        self.center_prio[dst_px_idx] = new_prio;
                        if new_sharp > old_sharp {
                            self.sharp_scores[old_sharp_idx] = new_sharp;
                        }
                    } else {
                        let replaces_blurry_tile =
                            old_sharp <= 4 && new_sharp >= 8 && new_prio >= 24;
                        let much_closer_to_center = new_prio > old_prio.saturating_add(16);

                        if replaces_blurry_tile || much_closer_to_center {
                            let edge_dist = sx
                                .min(rw.saturating_sub(1).saturating_sub(sx))
                                .min(sy)
                                .min(rh.saturating_sub(1).saturating_sub(sy));
                            if feather > 0 && edge_dist < feather && !replaces_blurry_tile {
                                let t = ((edge_dist + 1) as f32) / ((feather + 1) as f32);
                                let alpha = 0.5 - 0.5 * (t * std::f32::consts::PI).cos();
                                let inv = 1.0 - alpha;
                                for c in 0..3 {
                                    let v = self.canvas_rgba[d_idx + c] as f32 * inv
                                        + rgba[s_idx + c] as f32 * alpha;
                                    self.canvas_rgba[d_idx + c] = v.round().clamp(0.0, 255.0) as u8;
                                }
                                self.canvas_rgba[d_idx + 3] = 255;
                            } else {
                                self.canvas_rgba[d_idx..d_idx + 4]
                                    .copy_from_slice(&rgba[s_idx..s_idx + 4]);
                            }
                            self.center_prio[dst_px_idx] = old_prio.max(new_prio);
                            if new_sharp > old_sharp {
                                self.sharp_scores[old_sharp_idx] = new_sharp;
                            }
                        }
                    }
                }
            }
        }
    }

    // A source run belongs to one 16px sharpness cell, and intersects at
    // most two destination cells. Mixed runs use the original pixel loop:
    // a single blur repair can change eligibility for the very next pixel.
    #[cfg(target_arch = "x86_64")]
    #[inline]
    fn blend_run(
        &mut self,
        x: usize,
        y: usize,
        pixels: &[u8],
        priorities: &[u8],
        sharp: u16,
        clear: impl FnOnce() -> bool,
    ) -> bool {
        use safe_arch::*;
        const {
            assert!(SHARP_CELL == 16);
        }
        let pos = y * self.canvas_w as usize + x;
        let grid = y / SHARP_CELL * self.sharp_grid_w;
        let first = grid + x / SHARP_CELL;
        let last = grid + (x + 15) / SHARP_CELL;
        let load = |a: &[u8]| load_unaligned_m128i(a[..16].try_into().unwrap());
        let filled = load(&self.filled_mask[pos..]);
        let occupied = move_mask_i8_m128i(cmp_eq_mask_i8_m128i(filled, set_splat_i8_m128i(1)));
        if occupied == 0xffff
            && (sharp < 8 || (self.sharp_scores[first] > 4 && self.sharp_scores[last] > 4))
        {
            let old = load(&self.center_prio[pos..]);
            let gain = sub_saturating_u8_m128i(load(priorities), old);
            let diff = sub_saturating_u8_m128i(gain, set_splat_i8_m128i(16));
            return move_mask_i8_m128i(cmp_eq_mask_i8_m128i(diff, set_splat_i8_m128i(0))) == 0xffff;
        }
        if occupied != 0 || !clear() {
            return false;
        }
        self.canvas_rgba[pos * 4..pos * 4 + 64].copy_from_slice(pixels);
        self.filled_mask[pos..pos + 16].fill(1);
        self.center_prio[pos..pos + 16].copy_from_slice(priorities);
        self.sharp_scores[first] = self.sharp_scores[first].max(sharp);
        self.sharp_scores[last] = self.sharp_scores[last].max(sharp);
        true
    }

    fn prepare_canvas(&mut self, gx: i32, gy: i32, rebuild: bool) -> Result<(), String> {
        let new_min_x = self.min_x.min(gx);
        let new_min_y = self.min_y.min(gy);
        let cur_max_x = self.min_x + self.canvas_w as i32;
        let cur_max_y = self.min_y + self.canvas_h as i32;
        let new_max_x = cur_max_x.max(gx + self.region_w as i32);
        let new_max_y = cur_max_y.max(gy + self.region_h as i32);

        let new_w = (new_max_x - new_min_x) as u32;
        let new_h = (new_max_y - new_min_y) as u32;
        if new_w > MAX_CANVAS_DIM || new_h > MAX_CANVAS_DIM {
            return Err(format!(
                "已达全景安全尺寸上限 ({MAX_CANVAS_DIM}×{MAX_CANVAS_DIM} px)，请保存当前成果"
            ));
        }

        // A full rebuild reinitializes every plane below. Still enforce the
        // size limit before accepting a frame, but skip the discarded copy.
        if rebuild {
            return Ok(());
        }

        if new_min_x == self.min_x
            && new_min_y == self.min_y
            && new_w == self.canvas_w
            && new_h == self.canvas_h
        {
            return Ok(());
        }

        let old_w = self.canvas_w as usize;
        let old_h = self.canvas_h as usize;
        let old_min_x = self.min_x;
        let old_min_y = self.min_y;
        let old_sw = self.sharp_grid_w;
        let old_sh = self.sharp_grid_h;
        let old_sharp = std::mem::take(&mut self.sharp_scores);
        let shift_x = (old_min_x - new_min_x) as usize;
        let shift_y = (old_min_y - new_min_y) as usize;
        let old = (old_w, old_h);
        let new = (new_w as usize, new_h as usize);
        let shift = (shift_x, shift_y);
        expand_rows(&mut self.canvas_rgba, old, new, shift, [15, 23, 42, 255]);
        expand_rows(&mut self.filled_mask, old, new, shift, [0]);
        expand_rows(&mut self.center_prio, old, new, shift, [0]);
        self.min_x = new_min_x;
        self.min_y = new_min_y;
        self.canvas_w = new_w;
        self.canvas_h = new_h;
        self.sharp_grid_w = new.0.div_ceil(SHARP_CELL);
        self.sharp_grid_h = new.1.div_ceil(SHARP_CELL);
        self.sharp_scores = vec![0; self.sharp_grid_w * self.sharp_grid_h];

        for cy in 0..old_sh {
            for cx in 0..old_sw {
                let v = old_sharp[cy * old_sw + cx];
                if v > 0 {
                    let nx = (cx * SHARP_CELL + shift_x) / SHARP_CELL;
                    let ny = (cy * SHARP_CELL + shift_y) / SHARP_CELL;
                    if nx < self.sharp_grid_w && ny < self.sharp_grid_h {
                        let idx = ny * self.sharp_grid_w + nx;
                        self.sharp_scores[idx] = self.sharp_scores[idx].max(v);
                    }
                }
            }
        }

        Ok(())
    }

    fn rebuild_canvas_from_frames(&mut self) {
        if self.frames.is_empty() {
            return;
        }
        let min_x = self.frames.iter().map(|f| f.gx).min().unwrap_or(0);
        let min_y = self.frames.iter().map(|f| f.gy).min().unwrap_or(0);
        let max_x = self
            .frames
            .iter()
            .map(|f| f.gx + self.region_w as i32)
            .max()
            .unwrap_or(self.region_w as i32);
        let max_y = self
            .frames
            .iter()
            .map(|f| f.gy + self.region_h as i32)
            .max()
            .unwrap_or(self.region_h as i32);

        self.init_canvas_buffers(min_x, min_y, (max_x - min_x) as u32, (max_y - min_y) as u32);
        let static_mask = self.current_static_mask();
        for idx in 0..self.frames.len() {
            self.blend_stored_frame(idx, &static_mask);
        }
    }

    fn blend_stored_frame(&mut self, idx: usize, static_mask: &[bool]) {
        // Blending reads the frame count, but never the stored pixels.
        let frame = &mut self.frames[idx];
        let (gx, gy, stable, excl) = (frame.gx, frame.gy, frame.is_stable, frame.exclude_rect);
        let rgba = std::mem::take(&mut frame.rgba);
        self.blend_frame_into_canvas(gx, gy, &rgba, idx == 0, stable, excl, static_mask);
        self.frames[idx].rgba = rgba;
    }

    /// Global canvas loop-closure refinement (±4px) + contradiction rejection.
    /// Returns `None` if the proposed global position strongly contradicts already-stitched clean map pixels,
    /// preventing a single bad jump from permanently creating duplicated city clusters!
    fn refine_and_verify_global_canvas(
        &self,
        cand_gx: i32,
        cand_gy: i32,
        cur_rgba: &[u8],
        static_mask: &[bool],
        exclude_rect: Option<(usize, usize, usize, usize)>,
    ) -> Option<(i32, i32)> {
        let rw = self.region_w as usize;
        let rh = self.region_h as usize;
        let cw = self.canvas_w as usize;
        let ch = self.canvas_h as usize;
        let src_stride = rw * 4;
        let dst_stride = cw * 4;

        let x_lo = (rw as f32 * 0.10) as usize;
        let x_hi = (rw as f32 * 0.90) as usize;
        let y_lo = self.sticky_header_h.max((rh as f32 * 0.10) as usize);
        let y_hi = rh
            .saturating_sub(self.sticky_footer_h)
            .min((rh as f32 * 0.90) as usize);
        if y_hi <= y_lo + 16 {
            return Some((cand_gx, cand_gy));
        }
        let step_x = ((x_hi - x_lo) / if self.hd {90} else {30}).max(4);
        let step_y = ((y_hi - y_lo) / if self.hd {78} else {26}).max(4);

        let mut best_gx = cand_gx;
        let mut best_gy = cand_gy;
        let mut best_tmad = f64::INFINITY;
        let mut best_inlier = 1.0f32;
        let mut best_n = 0usize;

        let xr = if self.mode == StitchMode::Scroll1d { 0..=0 } else { -4..=4 };
        for oy in -4..=4 {
            for ox in xr.clone() {
                let gx = cand_gx + ox;
                let gy = cand_gy + oy;
                let mut tmad = 0f64;
                let mut inl = 0usize;
                let mut n = 0usize;

                let mut sy = y_lo;
                while sy < y_hi {
                    let dy = gy + sy as i32 - self.min_y;
                    if dy >= 0 && (dy as usize) < ch {
                        let dyu = dy as usize;
                        let ds_y = (sy / 4).min(self.ds_h - 1);
                        let mut sx = x_lo;
                        while sx < x_hi {
                            let ds_x = (sx / 4).min(self.ds_w - 1);
                            if !static_mask[ds_y * self.ds_w + ds_x]
                                && !is_in_exclude_rect(sx, sy, exclude_rect)
                            {
                                let dx = gx + sx as i32 - self.min_x;
                                if dx >= 0 && (dx as usize) < cw {
                                    let dxu = dx as usize;
                                    if self.filled_mask[dyu * cw + dxu] == 1 {
                                        let (_a, _b, diff) = luma_and_color_diff(
                                            cur_rgba,
                                            src_stride,
                                            sx,
                                            sy,
                                            &self.canvas_rgba,
                                            dst_stride,
                                            dxu,
                                            dyu,
                                        );
                                        if diff <= 12 {
                                            inl += 1;
                                        }
                                        tmad += diff.min(32) as f64;
                                        n += 1;
                                    }
                                }
                            }
                            sx += step_x;
                        }
                    }
                    sy += step_y;
                }

                if n >= 50 {
                    let avg = tmad / n as f64;
                    if avg < best_tmad {
                        best_tmad = avg;
                        best_gx = gx;
                        best_gy = gy;
                        best_inlier = inl as f32 / n as f32;
                        best_n = n;
                    }
                }
            }
        }

        // In 2D Pan mode, if the candidate substantially overlaps existing clean canvas pixels
        // AND severely contradicts them, reject the bad jump instead of corrupting the session!
        if self.mode == StitchMode::Pan2d && best_n >= 75 && best_inlier < 0.42 && best_tmad > 16.0 {
            return None;
        }

        Some((best_gx, best_gy))
    }

    pub fn process_frame(
        &mut self,
        cur_rgba: Vec<u8>,
        meta: StitchFrameMeta,
    ) -> Result<bool, String> {
        if cur_rgba.len() != (self.region_w as usize) * (self.region_h as usize) * 4 {
            return Err("Incoming frame size mismatch".to_string());
        }

        let (dw, dh, cur_ds) = rgba_to_gray_ds(&cur_rgba, self.region_w, self.region_h, 4);
        let cur_grad_ds = compute_grad_ds(&cur_ds, dw, dh);
        let exclude_ds = exclude_to_ds(meta.exclude_rect, dw, dh);

        // 1. Inter-sample motion check (for Stop-and-Shoot stability gating in live loop)
        let mut diff_sum = 0u64;
        let mut inter_diff_sum = 0u64;
        let mut inter_diff_cnt = 0u64;
        for y in 0..dh {
            for x in 0..dw {
                if is_in_exclude_rect(x, y, exclude_ds) {
                    continue;
                }
                let i = y * dw + x;
                inter_diff_sum +=
                    (cur_ds[i] as i32 - self.prev_sample_ds[i] as i32).unsigned_abs() as u64;
                diff_sum += (cur_ds[i] as i32 - self.last_gray_ds[i] as i32).unsigned_abs() as u64;
                inter_diff_cnt += 1;
            }
        }
        let inter_sample_mad = inter_diff_sum as f32 / (inter_diff_cnt.max(1) as f32);
        self.prev_sample_ds.clone_from(&cur_ds);
        // Same valid cells; compare the new sample to the last accepted one.
        let global_mad = diff_sum as f32 / (inter_diff_cnt.max(1) as f32);

        // At rest replace an in-transit frame only at the same validated pose.
        // Preserve undo depth, never add duplicates on repeated idle ticks.
        if self.mode==StitchMode::Pan2d && meta.live_stability_gate && !meta.is_dragging
            && !meta.force_refresh_sharpness && inter_sample_mad<1.2 && global_mad<1.8
            && self.stable_ticks>=2 && self.stable_ticks<6 && meta.exclude_rect.is_none() {
            let sharp=|grad:&[u8]|grad.iter().map(|&p|p as u64).sum::<u64>();
            let last=self.frames.last().expect("initial frame");
            let improved=sharp(&cur_grad_ds)*100>sharp(&self.last_grad_ds)*104;
            if (!last.is_stable || improved) && last.exclude_rect.is_none() {
                let mask=self.current_static_mask();
                let pose=self.refine_and_verify_global_canvas(self.last_gx,self.last_gy,&cur_rgba,&mask,None);
                if pose==Some((self.last_gx,self.last_gy)) {
                    let last=self.frames.last_mut().unwrap();
                    last.rgba=cur_rgba;
                    last.is_stable=true;
                    self.last_gray_ds=cur_ds;
                    self.last_grad_ds=cur_grad_ds;
                    self.stable_ticks=6;
                    self.preview_version+=1;
                    self.blend_stored_frame(self.frames.len()-1,&mask);
                    self.refresh_preview_jpeg();
                    return Ok(true);
                }
            }
        }
        if global_mad < 1.8 && !meta.force_refresh_sharpness {
            if self.mode == StitchMode::Pan2d && !meta.is_dragging {
                self.consecutive_match_failures = 0;
                self.saw_motion_since_commit = false;
                self.last_hint = if self.frames.len()>1 { "已拼接，可继续移动" } else { "拖动画面开始拼接" }.into();
            }
            self.stable_ticks = self.stable_ticks.saturating_add(1).min(10);
            self.motion_ticks_since_commit = 0;
            return Ok(false);
        }

        // Track live motion / settlement for Pan2d Stop-and-Shoot dual-track gating
        let is_settled_frame = if self.mode == StitchMode::Pan2d && meta.live_stability_gate && !meta.force_refresh_sharpness {
            if meta.is_dragging || inter_sample_mad >= 1.7 {
                self.saw_motion_since_commit = true;
                self.stable_ticks = 0;
                self.motion_ticks_since_commit = self.motion_ticks_since_commit.saturating_add(1);

                // Continuous-drag safety net: commit mid-drag if mouse drag exceeded 34% of viewport,
                // OR (for scroll-wheel / trackpad / scaled infinite-canvas panning without 1:1 mouse prior)
                // after >= 3 motion ticks with clear visual displacement so we never lose overlap!
                let large_drag_safety = meta.mouse_prior.map_or(false, |(pdx, pdy)| {
                    pdx.abs() >= (self.region_w as f32 * 0.34) as i32
                        || pdy.abs() >= (self.region_h as f32 * 0.34) as i32
                });
                let motion_transit_safety =
                    self.motion_ticks_since_commit >= 3 && global_mad >= 5.5;
                if !large_drag_safety && !motion_transit_safety {
                    return Ok(false);
                }
                false
            } else {
                // Scene stopped moving & mouse released: wait 1 settle tick (~120-240ms) for map tiles to sharpen
                self.stable_ticks = self.stable_ticks.saturating_add(1).min(10);
                if self.saw_motion_since_commit && self.stable_ticks < 2 {
                    return Ok(false);
                }
                true
            }
        } else {
            true
        };

        // 3. Auto-detect sticky header/footer in 1D Scroll mode
        if self.mode == StitchMode::Scroll1d && global_mad > 2.5 {
            if inter_sample_mad < 1.5 {
                self.stable_ticks = self.stable_ticks.saturating_add(1).min(10);
            } else {
                self.stable_ticks = 0;
            }
            let (top_h, bot_h) = detect_sticky_bars(
                &self.frames.last().expect("initial frame").rgba,
                &cur_rgba,
                self.region_w as usize,
                self.region_h as usize,
            );
            if self.sticky_header_h == 0 && top_h > 0 {
                self.sticky_header_h = top_h;
            } else if top_h > 0 {
                self.sticky_header_h = self.sticky_header_h.min(top_h);
            }
            if self.sticky_footer_h == 0 && bot_h > 0 {
                self.sticky_footer_h = bot_h;
            } else if bot_h > 0 {
                self.sticky_footer_h = self.sticky_footer_h.min(bot_h);
            }
        }

        // Manual crisp recapture in-place
        if meta.force_refresh_sharpness && global_mad < 2.5 {
            let gx = self.last_gx;
            let gy = self.last_gy;
            let static_mask = self.current_static_mask();
            self.blend_frame_into_canvas(gx, gy, &cur_rgba, false, true, meta.exclude_rect, &static_mask);
            self.frames.push(AcceptedFrame {
                gx,
                gy,
                rgba: cur_rgba,
                exclude_rect: meta.exclude_rect,
                is_stable: true,
            });
            self.last_gray_ds = cur_ds;
            self.last_grad_ds = cur_grad_ds;
            self.preview_version += 1;
            self.last_hint = "已补拍".to_string();
            self.refresh_preview_jpeg();
            return Ok(true);
        }

        // 4. Texture guard in 2D Pan mode (reject uniform pure-color / unloaded grey screens)
        let static_mask = self.current_static_mask();
        if self.mode == StitchMode::Pan2d {
            let mut tex_cells = 0usize;
            for y in 0..dh {
                for x in 0..dw {
                    let i = y * dw + x;
                    if !static_mask[i]
                        && !is_in_exclude_rect(x, y, exclude_ds)
                        && cur_grad_ds[i] >= 8
                    {
                        tex_cells += 1;
                    }
                }
            }
            if tex_cells < 32 {
                self.last_hint = "请移到有文字或图案的位置".to_string();
                return Ok(false);
            }
        }

        // 5. Registration (consecutive match first; Pan2d falls back to multi-keyframe re-localization
        //    so panning across blank infinite-canvas gaps or returning to earlier areas immediately recovers!)
        let mut relocalized_base: Option<(i32, i32)> = None;
        let match_res = match self.mode {
            StitchMode::Scroll1d => self.match_scroll_1d(
                &cur_ds,
                &cur_grad_ds,
                &cur_rgba,
                dw,
                dh,
                meta.exclude_rect,
                exclude_ds,
            ),
            StitchMode::Pan2d => {
                if let Some(res) = self.match_pan_2d(
                    &cur_ds,
                    &cur_rgba,
                    &static_mask,
                    dw,
                    dh,
                    meta.exclude_rect,
                    exclude_ds,
                    meta.mouse_prior,
                ) {
                    Some(res)
                } else if self.frames.len() >= 2 {
                    if let Some((base_gx, base_gy, rdx, rdy, conf)) = self.relocalize_pan_2d(
                        &cur_ds,
                        &cur_rgba,
                        &static_mask,
                        dw,
                        dh,
                        meta.exclude_rect,
                        exclude_ds,
                    ) {
                        relocalized_base = Some((base_gx, base_gy));
                        Some((rdx, rdy, conf))
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
        };

        let Some((dx, dy, confidence)) = match_res else {
            self.consecutive_match_failures = self.consecutive_match_failures.saturating_add(1);
            if self.mode == StitchMode::Pan2d
                && global_mad > 6.0
                && (self.consecutive_match_failures >= 2 || (!meta.is_dragging && meta.mouse_prior.is_none()))
            {
                self.last_hint = "请移回已拍区域，保留部分重叠".to_string();
            } else {
                self.last_hint = match self.mode {
                    StitchMode::Scroll1d => "请匀速滚动或慢拖滚动条，保持至少 15% 重叠".to_string(),
                    StitchMode::Pan2d => "拖动过快或重叠不足，请拖回已拍区域附近稍停".to_string(),
                };
            }
            return Ok(false);
        };

        let (base_gx, base_gy) = relocalized_base.unwrap_or((self.last_gx, self.last_gy));
        let min_step = if self.mode == StitchMode::Scroll1d { 14 } else { 8 };
        if relocalized_base.is_none()
            && dx.abs() < min_step
            && dy.abs() < min_step
            && !meta.force_refresh_sharpness
        {
            return Ok(false);
        }

        // Avoid chaining weak or contradictory matches into subsequent frames.
        if self.mode == StitchMode::Pan2d && meta.live_stability_gate {
            let delta = (base_gx + dx - self.last_gx, base_gy + dy - self.last_gy);
            let conflict = meta.mouse_prior.is_some_and(|(x,y)| {
                (delta.0-x).abs() > 32.max(x.abs()/2) || (delta.1-y).abs() > 32.max(y.abs()/2)
            });
            if confidence < 0.65 || (conflict && confidence < 0.85) {
                self.consecutive_match_failures = self.consecutive_match_failures.saturating_add(1);
                self.last_hint = "请移回已拍区域，保留部分重叠".into();
                return Ok(false);
            }
        }

        // 1D Keyframe Interval (Item 5): in live loop, wait until scroll reaches >= 18% of content height
        // (reduces 25+ dense strips down to ~7-9 crisp keyframes!) OR until scrolling settles at page bottom.
        if self.mode == StitchMode::Scroll1d && meta.live_stability_gate && !meta.force_refresh_sharpness {
            let content_h_px = (self.region_h as usize)
                .saturating_sub(self.sticky_header_h + self.sticky_footer_h)
                .max(120);
            let min_kf_dy = ((content_h_px as f32 * 0.18) as i32).clamp(48, 220);
            let settled = inter_sample_mad < 1.5 && self.stable_ticks >= 2;
            if dy < min_kf_dy && !settled {
                return Ok(false);
            }
        }

        // 6. Global canvas loop-closure refinement + contradiction check
        let raw_gx = base_gx + dx;
        let raw_gy = base_gy + dy;
        let Some((gx, gy)) = self.refine_and_verify_global_canvas(
            raw_gx,
            raw_gy,
            &cur_rgba,
            &static_mask,
            meta.exclude_rect,
        ) else {
            self.consecutive_match_failures = self.consecutive_match_failures.saturating_add(1);
            self.last_hint = "请慢慢移回已拍区域，保持缩放比例不变".to_string();
            return Ok(false);
        };

        self.consecutive_match_failures = 0;
        self.saw_motion_since_commit = false;
        self.stable_ticks = 0;
        self.motion_ticks_since_commit = 0;

        // 7. Update movement-aware static UI hits for Pan2d (only for direct consecutive frame pairs)
        if self.mode == StitchMode::Pan2d
            && relocalized_base.is_none()
            && (dx.abs() >= 10 || dy.abs() >= 10)
        {
            update_static_hits_from_pair(
                &self.last_gray_ds,
                &cur_ds,
                &cur_grad_ds,
                &self.frames.last().expect("initial frame").rgba,
                &cur_rgba,
                self.region_w as usize,
                self.region_h as usize,
                dw,
                dh,
                dx,
                dy,
                exclude_ds,
                &mut self.static_hits,
            );
        }

        let rebuild = self.mode == StitchMode::Pan2d
            && (!self.live_rebuilt_after_static || self.frames.len() == 2)
            && !self.frames.is_empty();
        let updated_static_mask = (!rebuild).then(|| self.current_static_mask());
        self.prepare_canvas(gx, gy, rebuild)?;

        self.frames.push(AcceptedFrame {
            gx,
            gy,
            rgba: cur_rgba,
            exclude_rect: meta.exclude_rect,
            is_stable: is_settled_frame,
        });

        // Once static mask warms up (on Frame 1 or Frame 2) in Pan2d, retroactively scrub Frame 0's
        // static UI out of the live preview canvas so even the minimap stays clean!
        if let Some(mask) = updated_static_mask {
            self.blend_stored_frame(self.frames.len() - 1, &mask);
        } else {
            self.live_rebuilt_after_static = true;
            self.rebuild_canvas_from_frames();
        }

        self.last_gray_ds = cur_ds;
        self.last_grad_ds = cur_grad_ds;
        self.last_gx = gx;
        self.last_gy = gy;
        self.preview_version += 1;
        self.last_hint = "已拼接，可继续移动".to_string();
        self.refresh_preview_jpeg();
        Ok(true)
    }

    fn match_scroll_1d(
        &self,
        cur_ds: &[u8],
        cur_grad_ds: &[u8],
        cur_rgba: &[u8],
        dw: usize,
        dh: usize,
        exclude_rect: Option<(usize, usize, usize, usize)>,
        exclude_ds: Option<(usize, usize, usize, usize)>,
    ) -> Option<(i32, i32, f32)> {
        let header_ds = (self.sticky_header_h / 4).min(dh / 3);
        let footer_ds = (self.sticky_footer_h / 4).min(dh / 5);
        let content_top = header_ds + 2;
        let content_bot = dh.saturating_sub(footer_ds + 2);
        if content_bot <= content_top + 12 {
            return None;
        }
        let content_h = content_bot - content_top;
        // Support brisk scrollbar dragging up to 86% viewport jump per sample!
        let max_dy = ((content_h as f32 * 0.86) as isize).max(4);

        // Build an instant per-pair mask of textured pixels that stayed screen-fixed between `last` and `cur`
        // (sticky sidebars like Baidu Hot Search once frozen, floating buttons, fixed TOCs) so they NEVER
        // drag down tex_inlier/NCC during 1D registration, without affecting export history!
        let mut raw_fixed_now = vec![false; dw * dh];
        for i in 0..(dw * dh) {
            if cur_grad_ds[i] >= 6 && (cur_ds[i] as i32 - self.last_gray_ds[i] as i32).abs() <= 2 {
                raw_fixed_now[i] = true;
            }
        }
        let mut pair_mask = clean_and_dilate_mask(&raw_fixed_now, dw, dh, 1);
        // Also mask rightmost 12% (scrollbar & floating buttons)
        let sb_ds_start = (dw as f32 * 0.88) as usize;
        for y in 0..dh {
            for x in sb_ds_start..dw {
                pair_mask[y * dw + x] = true;
            }
        }

        let mut candidates: Vec<(isize, f32)> = Vec::new();
        for dy in 3..=max_dy {
            if let Some(m) = eval_1d_shift_ds_robust(
                &self.last_gray_ds,
                &self.last_grad_ds,
                cur_ds,
                &pair_mask,
                dw,
                content_top,
                content_bot,
                exclude_ds,
                dy,
            ) {
                if m.inlier >= 0.42 && (m.tex_n < 10 || m.tex_inlier >= 0.30) && m.t_mad <= 20.0 {
                    candidates.push((dy, m.score));
                }
            }
        }

        candidates.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        let y_min_valid = self.sticky_header_h + 4;
        let y_max_valid = (self.region_h as usize).saturating_sub(self.sticky_footer_h + 4);

        let mut tested: Vec<isize> = Vec::new();
        let mut best_final: Option<(i32, MatchMetrics)> = None;

        for (dy_c, _) in candidates.into_iter().take(10) {
            if tested.iter().any(|&p| (p - dy_c).abs() <= 2) {
                continue;
            }
            tested.push(dy_c);
            if tested.len() > 5 {
                break;
            }

            if let Some((_, best_dy, m)) = refine_full_res_robust(
                &self.frames.last()?.rgba,
                cur_rgba,
                &pair_mask,
                dw,
                dh,
                self.region_w as usize,
                self.region_h as usize,
                y_min_valid,
                y_max_valid,
                exclude_rect,
                0,
                (dy_c * 4) as i32,
                6,
                true,
                self.hd,
            ) {
                let tex_ok = m.tex_n < 14 || m.tex_inlier >= 0.44;
                if best_dy >= 12 && m.inlier >= 0.62 && tex_ok && m.t_mad <= 14.5 && m.ncc >= 0.52 {
                    if best_final.map_or(true, |(_, bm)| m.score > bm.score) {
                        best_final = Some((best_dy, m));
                    }
                }
            }
        }

        best_final.map(|(dy, m)| (0, dy, m.inlier))
    }

    fn match_pan_2d(
        &self,
        cur_ds: &[u8],
        cur_rgba: &[u8],
        static_mask: &[bool],
        dw: usize,
        dh: usize,
        exclude_rect: Option<(usize, usize, usize, usize)>,
        exclude_ds: Option<(usize, usize, usize, usize)>,
        mouse_prior: Option<(i32, i32)>,
    ) -> Option<(i32, i32, f32)> {
        let max_dx = ((dw as f32 * 0.68) as isize).max(6);
        let max_dy = ((dh as f32 * 0.68) as isize).max(6);
        let y_min_valid = (self.region_h as f32 * 0.06) as usize;
        let y_max_valid = (self.region_h as f32 * 0.94) as usize;

        // ---- Fast-Path: Mouse-Drag Soft Prior (±24px around cursor drag delta) ----
        if let Some((pdx, pdy)) = mouse_prior {
            if pdx.abs() >= 6 || pdy.abs() >= 6 {
                let cx_ds = (pdx as f32 / 4.0).round() as isize;
                let cy_ds = (pdy as f32 / 4.0).round() as isize;
                if cx_ds.abs() <= max_dx + 6 && cy_ds.abs() <= max_dy + 6 {
                    // An odd-pixel move can lose its correlation peak at quarter resolution.
                    // Check the pointer hypothesis against both halves at native resolution first.
                    let prev = &self.frames.last()?.rgba;
                    let (w, h) = (self.region_w as usize, self.region_h as usize);
                    if let Some((x, y, m)) = refine_full_res_robust(
                        prev, cur_rgba, static_mask, dw, dh, w, h, y_min_valid,
                        y_max_valid, exclude_rect, pdx, pdy, 0, false, self.hd,
                    ) {
                        if m.inlier >= 0.90 && m.tex_n >= 8 && m.tex_inlier >= 0.80
                            && m.t_mad <= 5.0 && m.ncc >= 0.85
                            && verify_dual_half_full_res(
                                prev, cur_rgba, static_mask, dw, dh, w, h, exclude_rect, x, y,
                            )
                        {
                            return Some((x, y, m.inlier));
                        }
                    }
                    // The 13x13 neighborhood uses every sampling phase, so
                    // reuse the phase-independent SSE2 scorer on x86-64.
                    #[cfg(target_arch = "x86_64")]
                    let prior_mask = coarse_simd::validity(static_mask, dw, exclude_ds);
                    #[cfg(target_arch = "x86_64")]
                    let prior_valid = Some(prior_mask.as_slice());
                    #[cfg(not(target_arch = "x86_64"))]
                    let prior_valid = None;
                    let mut best_prior: Option<(isize, isize, CoarseScore)> = None;
                    for oy in -6..=6 {
                        for ox in -6..=6 {
                            let dx = (cx_ds + ox).clamp(-max_dx, max_dx);
                            let dy = (cy_ds + oy).clamp(-max_dy, max_dy);
                            if dx == 0 && dy == 0 {
                                continue;
                            }
                            if let Some(m) = eval_ds_shift_robust(
                                prior_valid,
                                &self.last_gray_ds,
                                &self.last_grad_ds,
                                cur_ds,
                                static_mask,
                                dw,
                                dh,
                                exclude_ds,
                                dx,
                                dy,
                            ) {
                                if best_prior.map_or(true, |(_, _, bm)| m.score > bm.score) {
                                    best_prior = Some((dx, dy, m));
                                }
                            }
                        }
                    }

                    if let Some((sdx, sdy, _)) = best_prior {
                        if let Some((fdx, fdy, m)) = refine_full_res_robust(
                            &self.frames.last()?.rgba,
                            cur_rgba,
                            static_mask,
                            dw,
                            dh,
                            self.region_w as usize,
                            self.region_h as usize,
                            y_min_valid,
                            y_max_valid,
                            exclude_rect,
                            (sdx * 4) as i32,
                            (sdy * 4) as i32,
                            6,
                            false,
                            self.hd,
                        ) {
                            let tex_ok = m.tex_n >= 8 && (m.tex_n < 16 || m.tex_inlier >= 0.52);
                            if m.inlier >= 0.65
                                && tex_ok
                                && m.t_mad <= 11.5
                                && m.ncc >= 0.55
                                && verify_dual_half_full_res(
                                    &self.frames.last()?.rgba,
                                    cur_rgba,
                                    static_mask,
                                    dw,
                                    dh,
                                    self.region_w as usize,
                                    self.region_h as usize,
                                    exclude_rect,
                                    fdx,
                                    fdy,
                                )
                            {
                                return Some((fdx, fdy, m.inlier));
                            }
                        }
                    }
                }
            }
        }

        if let Some((dx, dy)) = pan_hint::pan_hint(
            &self.last_gray_ds, &self.last_grad_ds, cur_ds, static_mask,
            dw, dh, max_dx, max_dy, exclude_ds,
        ) {
            if let Some((fx, fy, m)) = refine_full_res_robust(
                &self.frames.last()?.rgba, cur_rgba, static_mask, dw, dh,
                self.region_w as usize, self.region_h as usize,
                y_min_valid, y_max_valid, exclude_rect, dx, dy, 6, false, self.hd,
            ) {
                if m.tex_n >= 32 && m.tex_inlier >= 0.85 &&
                    m.inlier >= 0.9 && m.t_mad <= 4.0 && m.ncc >= 0.9 &&
                    verify_dual_half_full_res(&self.frames.last()?.rgba, cur_rgba, static_mask,
                        dw, dh, self.region_w as usize, self.region_h as usize,
                        exclude_rect, fx, fy)
                {
                    return Some((fx, fy, m.inlier));
                }
            }
        }

        // ---- Fallback: Wide Coarse-to-Fine Robust Search ----
        let mut top_candidates = Vec::with_capacity(12);
        #[cfg(target_arch = "x86_64")]
        let packed = packed::Inputs {
            prev: &self.last_gray_ds, cur: cur_ds, grad: &self.last_grad_ds,
            mask: static_mask, w: dw, h: dh, exclude: exclude_ds,
        }.search(max_dx, max_dy, &mut top_candidates);
        #[cfg(not(target_arch = "x86_64"))]
        let packed = false;
        #[cfg(target_arch = "x86_64")]
        let valid = coarse_simd::validity(static_mask, dw, exclude_ds);
        #[cfg(not(target_arch = "x86_64"))]
        let valid: Vec<u8> = Vec::new();
        if !packed {
            let mut dy = -max_dy;
            while dy <= max_dy {
                let mut dx = -max_dx;
                while dx <= max_dx {
                    if dx != 0 || dy != 0 {
                        if let Some(m) = eval_ds_shift_robust(
                            Some(&valid),
                            &self.last_gray_ds,
                            &self.last_grad_ds,
                            cur_ds,
                            static_mask,
                            dw,
                            dh,
                            exclude_ds,
                            dx,
                            dy,
                        ) {
                            if m.inlier >= 0.35 && (m.tex_n < 10 || m.tex_inlier >= 0.28) {
                                retain_peak(&mut top_candidates, (dx, dy, m.score));
                            }
                        }
                    }
                    dx += 2;
                }
                dy += 2;
            }
        }

        let mut tested_peaks: Vec<(isize, isize)> = Vec::new();
        let mut best_final: Option<(i32, i32, MatchMetrics)> = None;

        for (cdx, cdy, _) in top_candidates {
            if tested_peaks
                .iter()
                .any(|&(px, py)| (px - cdx).abs() <= 2 && (py - cdy).abs() <= 2)
            {
                continue;
            }
            tested_peaks.push((cdx, cdy));
            if tested_peaks.len() > 8 {
                break;
            }

            let mut sub_dx = cdx;
            let mut sub_dy = cdy;
            let mut sub_score = f32::NEG_INFINITY;
            for oy in -1..=1 {
                for ox in -1..=1 {
                    let nx = (cdx + ox).clamp(-max_dx, max_dx);
                    let ny = (cdy + oy).clamp(-max_dy, max_dy);
                    if let Some(m) = eval_ds_shift_robust(
                        Some(&valid),
                        &self.last_gray_ds,
                        &self.last_grad_ds,
                        cur_ds,
                        static_mask,
                        dw,
                        dh,
                        exclude_ds,
                        nx,
                        ny,
                    ) {
                        if m.score > sub_score {
                            sub_score = m.score;
                            sub_dx = nx;
                            sub_dy = ny;
                        }
                    }
                }
            }

            if let Some((fdx, fdy, m)) = refine_full_res_robust(
                &self.frames.last()?.rgba,
                cur_rgba,
                static_mask,
                dw,
                dh,
                self.region_w as usize,
                self.region_h as usize,
                y_min_valid,
                y_max_valid,
                exclude_rect,
                (sub_dx * 4) as i32,
                (sub_dy * 4) as i32,
                6,
                false,
                self.hd,
            ) {
                let tex_ok = m.tex_n >= 8 && (m.tex_n < 16 || m.tex_inlier >= 0.42);
                if m.inlier >= 0.55 && tex_ok && m.t_mad <= 14.0 && m.ncc >= 0.52 {
                    if verify_dual_half_full_res(
                        &self.frames.last()?.rgba,
                        cur_rgba,
                        static_mask,
                        dw,
                        dh,
                        self.region_w as usize,
                        self.region_h as usize,
                        exclude_rect,
                        fdx,
                        fdy,
                    ) {
                        if best_final.map_or(true, |(_, _, bm)| m.score > bm.score) {
                            best_final = Some((fdx, fdy, m));
                        }
                    }
                }
            }
        }

        best_final.map(|(dx, dy, m)| (dx, dy, m.inlier))
    }

    /// Multi-keyframe re-localization fallback when consecutive matching against `frames.last()` fails.
    /// Searches up to 6 spatially diverse earlier keyframes with strict dual-half & global-canvas checks
    /// so panning across blank infinite-canvas gaps or revisiting earlier areas recovers seamlessly.
    fn relocalize_pan_2d(
        &self,
        cur_ds: &[u8],
        cur_rgba: &[u8],
        static_mask: &[bool],
        dw: usize,
        dh: usize,
        exclude_rect: Option<(usize, usize, usize, usize)>,
        exclude_ds: Option<(usize, usize, usize, usize)>,
    ) -> Option<(i32, i32, i32, i32, f32)> {
        let max_dx = ((dw as f32 * 0.68) as isize).max(6);
        let max_dy = ((dh as f32 * 0.68) as isize).max(6);
        let y_min_valid = (self.region_h as f32 * 0.06) as usize;
        let y_max_valid = (self.region_h as f32 * 0.94) as usize;

        let mut picked_indices: Vec<usize> = Vec::with_capacity(6);
        let mut picked_pos: Vec<(i32, i32)> = Vec::with_capacity(6);
        for idx in (0..self.frames.len().saturating_sub(1)).rev() {
            let f = &self.frames[idx];
            if picked_pos
                .iter()
                .any(|&(px, py)| (px - f.gx).abs() < 100 && (py - f.gy).abs() < 100)
            {
                continue;
            }
            picked_indices.push(idx);
            picked_pos.push((f.gx, f.gy));
            if picked_indices.len() >= 5 {
                break;
            }
        }
        if !picked_indices.contains(&0) {
            picked_indices.push(0);
        }

        let mut best_match: Option<(i32, i32, i32, i32, MatchMetrics)> = None;
        for idx in picked_indices {
            let kf = &self.frames[idx];
            let (_, _, kf_ds) = rgba_to_gray_ds(&kf.rgba, self.region_w, self.region_h, 4);
            let kf_grad = compute_grad_ds(&kf_ds, dw, dh);

            // Fast anchor hint first
            let mut candidates: Vec<(i32, i32)> = Vec::with_capacity(6);
            if let Some((hdx, hdy)) = pan_hint::pan_hint(
                &kf_ds, &kf_grad, cur_ds, static_mask, dw, dh, max_dx, max_dy, exclude_ds,
            ) {
                candidates.push((hdx, hdy));
            }
            if candidates.is_empty() {
                let mut top = Vec::with_capacity(12);
                #[cfg(target_arch = "x86_64")]
                let used_packed = packed::Inputs {
                    prev: &kf_ds,
                    cur: cur_ds,
                    grad: &kf_grad,
                    mask: static_mask,
                    w: dw,
                    h: dh,
                    exclude: exclude_ds,
                }
                .search(max_dx, max_dy, &mut top);
                #[cfg(not(target_arch = "x86_64"))]
                let used_packed = false;
                if !used_packed {
                    let mut dy = -max_dy;
                    while dy <= max_dy {
                        let mut dx = -max_dx;
                        while dx <= max_dx {
                            if dx != 0 || dy != 0 {
                                if let Some(m) = eval_ds_shift_robust(
                                    None, &kf_ds, &kf_grad, cur_ds, static_mask, dw, dh, exclude_ds, dx, dy,
                                ) {
                                    if m.inlier >= 0.42 && (m.tex_n < 10 || m.tex_inlier >= 0.34) {
                                        retain_peak(&mut top, (dx, dy, m.score));
                                    }
                                }
                            }
                            dx += 2;
                        }
                        dy += 2;
                    }
                }
                for (cdx, cdy, _) in top.into_iter().take(4) {
                    candidates.push(((cdx * 4) as i32, (cdy * 4) as i32));
                }
            }

            for (cdx, cdy) in candidates {
                if let Some((fdx, fdy, m)) = refine_full_res_robust(
                    &kf.rgba,
                    cur_rgba,
                    static_mask,
                    dw,
                    dh,
                    self.region_w as usize,
                    self.region_h as usize,
                    y_min_valid,
                    y_max_valid,
                    exclude_rect,
                    cdx,
                    cdy,
                    6,
                    false,
                    self.hd,
                ) {
                    let tex_ok = m.tex_n >= 12 && (m.tex_n < 16 || m.tex_inlier >= 0.48);
                    if m.inlier >= 0.65
                        && tex_ok
                        && m.t_mad <= 11.5
                        && m.ncc >= 0.60
                        && verify_dual_half_full_res(
                            &kf.rgba,
                            cur_rgba,
                            static_mask,
                            dw,
                            dh,
                            self.region_w as usize,
                            self.region_h as usize,
                            exclude_rect,
                            fdx,
                            fdy,
                        )
                    {
                        if best_match.map_or(true, |(_, _, _, _, bm)| m.score > bm.score) {
                            best_match = Some((kf.gx, kf.gy, fdx, fdy, m));
                        }
                    }
                }
            }
        }

        best_match.map(|(gx, gy, dx, dy, m)| (gx, gy, dx, dy, m.inlier))
    }

    pub fn undo_last_frame(&mut self) -> bool {
        if self.frames.len() <= 1 {
            return false;
        }
        self.frames.pop();
        if let Some(last) = self.frames.last() {
            self.last_gx = last.gx;
            self.last_gy = last.gy;
            let (_, _, ds) = rgba_to_gray_ds(&last.rgba, self.region_w, self.region_h, 4);
            self.last_grad_ds = compute_grad_ds(&ds, self.ds_w, self.ds_h);
            self.last_gray_ds = ds.clone();
            self.prev_sample_ds = ds;
        }
        self.rebuild_canvas_from_frames();
        self.preview_version += 1;
        self.last_hint = format!("已撤销上一帧，当前剩余 {} 帧", self.frames.len());
        self.refresh_preview_jpeg();
        true
    }

    /// Export-time 64x64 tiled Weighted Inlier-Consensus reconstruction for 2D Pan mode.
    ///
    /// 1. Re-derives the full-session static UI mask across ALL accepted frame pairs + 8px dilation;
    /// 2. Streams 64x64 tiles with stack-allocated per-pixel observation buffers (zero heap churn);
    /// 3. Excludes static UI & per-frame HUD `exclude_rect`, then elects the highest-weight RGB consensus
    ///    cluster (eliminating hover popups, half-loaded tiles, transient labels, and staircase UI);
    /// 4. Crops to the tight bounding box of clean-covered map pixels.
    fn build_export_canvas_pan2d_with_mask<const TRACK_OWNERS: bool>(
        &self,
        compositor: StitchCompositor,
    ) -> (u32, u32, Vec<u8>, Vec<u8>, Vec<u16>) {
        self.compose_panorama::<TRACK_OWNERS>(compositor, None)
    }

    fn compose_panorama<const TRACK_OWNERS: bool>(
        &self, compositor: StitchCompositor, bounds: Option<CropRect>,
    ) -> (u32, u32, Vec<u8>, Vec<u8>, Vec<u16>) {
        let rw = self.region_w as usize;
        let rh = self.region_h as usize;
        let dw = self.ds_w;
        let dh = self.ds_h;

        let final_static_mask = self.export_static_mask(rw, rh, dw, dh);

        // Step 2: Precompute 16x16 sharpness grids for all frames
        let cells_x = (rw + SHARP_CELL - 1) / SHARP_CELL;
        let cells_y = (rh + SHARP_CELL - 1) / SHARP_CELL;
        let score_frame=|f:&AcceptedFrame| {
                let mut g = vec![0u16; cells_x * cells_y];
                for cy in 0..cells_y {
                    for cx in 0..cells_x {
                        g[cy * cells_x + cx] = block_sharpness(
                            &f.rgba,
                            rw,
                            rh,
                            cx * SHARP_CELL,
                            cy * SHARP_CELL,
                            SHARP_CELL,
                            SHARP_CELL,
                        );
                    }
                }
                g
            };
        let workers=std::thread::available_parallelism().map_or(1,usize::from).min(4);
        let frame_sharps:Vec<Vec<u16>>=if workers>1 && self.frames.len()>=4 && rw*rh>=180_000 {
            std::thread::scope(|scope| {
                let jobs:Vec<_>=self.frames.chunks(self.frames.len().div_ceil(workers))
                    .map(|chunk|scope.spawn(move ||chunk.iter().map(score_frame).collect::<Vec<_>>())).collect();
                jobs.into_iter().flat_map(|job|job.join().expect("frame scoring")).collect()
            })
        } else {self.frames.iter().map(score_frame).collect()};

        // Step 3: Bounding box & output buffers
        let min_x = self.frames.iter().map(|f| f.gx).min().unwrap_or(0);
        let min_y = self.frames.iter().map(|f| f.gy).min().unwrap_or(0);
        let max_x = self
            .frames
            .iter()
            .map(|f| f.gx + self.region_w as i32)
            .max()
            .unwrap_or(self.region_w as i32);
        let max_y = self
            .frames
            .iter()
            .map(|f| f.gy + self.region_h as i32)
            .max()
            .unwrap_or(self.region_h as i32);

        let cw = (max_x - min_x).max(1) as usize;
        let ch = (max_y - min_y).max(1) as usize;
        let dst_stride = cw * 4;

        let (mut out_rgba, mut invalid_px, mut owner_frame) = match compositor {
            StitchCompositor::ExperimentalBlockSeam => seam_blend::composite_pan2d_block_seam(
                &self.frames,
                rw,
                rh,
                dw,
                dh,
                &final_static_mask,
                &frame_sharps,
                min_x,
                min_y,
                cw,
                ch,
            ),
            StitchCompositor::LegacyPerPixel | StitchCompositor::HighDetail => {
                let mut out_rgba = vec![0u8; cw * ch * 4];
                let mut invalid_px = vec![1u8; cw * ch];
                // Pixel provenance is consumed only by seam-quality diagnostics.
                let mut owner_frame = if TRACK_OWNERS { vec![u16::MAX; cw * ch] } else { Vec::new() };
                for px in out_rgba.chunks_exact_mut(4) {
                    px[0] = 15;
                    px[1] = 23;
                    px[2] = 42;
                    px[3] = 255;
                }

                let src_stride = rw * 4;
                let render_rows=|y_start:usize, out_rgba:&mut [u8], invalid_px:&mut [u8],owner_frame:&mut [u16]| {
                let y_end=y_start+invalid_px.len()/cw;
                let mut tile_frames: Vec<usize> = Vec::with_capacity(self.frames.len());

                // Step 4: 64x64 tiled zero-allocation consensus voting
                for ty in (y_start..y_end).step_by(EXPORT_TILE) {
                    let ty_end = (ty + EXPORT_TILE).min(y_end);
                    for tx in (0..cw).step_by(EXPORT_TILE) {
                        let tx_end = (tx + EXPORT_TILE).min(cw);

                        tile_frames.clear();
                        for (fi, f) in self.frames.iter().enumerate() {
                            let fx0 = (f.gx - min_x) as usize;
                            let fy0 = (f.gy - min_y) as usize;
                            let fx1 = fx0 + rw;
                            let fy1 = fy0 + rh;
                            if fx1 > tx && fx0 < tx_end && fy1 > ty && fy0 < ty_end {
                                tile_frames.push(fi);
                            }
                        }
                        if tile_frames.is_empty() {
                            continue;
                        }

                        for cy in ty..ty_end {
                            let d_row = (cy-y_start) * dst_stride;
                            for cx in tx..tx_end {
                                let mut obs = [PixelObs::default(); 48];
                                let mut obs_fi = [u16::MAX; 48];
                                let mut count = 0usize;

                                for &fi in &tile_frames {
                                    let f = &self.frames[fi];
                                    let fx0 = (f.gx - min_x) as usize;
                                    let fy0 = (f.gy - min_y) as usize;
                                    if cx < fx0 || cx >= fx0 + rw || cy < fy0 || cy >= fy0 + rh {
                                        continue;
                                    }
                                    let sx = cx - fx0;
                                    let sy = cy - fy0;

                                    if is_in_exclude_rect(sx, sy, f.exclude_rect) {
                                        continue;
                                    }
                                    let ds_x = (sx / 4).min(dw - 1);
                                    let ds_y = (sy / 4).min(dh - 1);
                                    if final_static_mask[ds_y * dw + ds_x] {
                                        continue;
                                    }

                                    let prio = compute_center_priority(sx, sy, rw, rh) as u32;
                                    let sharp = frame_sharps[fi]
                                        [(sy / SHARP_CELL) * cells_x + (sx / SHARP_CELL)]
                                        as u32;

                                    let sharp_mult = if compositor == StitchCompositor::HighDetail {1 + sharp.min(32) / 4} else if sharp <= 3 { 1 } else { 2 };
                                    let stab_mult = if f.is_stable { 3 } else { 1 };
                                    let weight = prio.max(1) * sharp_mult * stab_mult;

                                    let s_idx = sy * src_stride + sx * 4;
                                    if count < obs.len() {
                                        obs[count] = PixelObs {
                                            r: f.rgba[s_idx],
                                            g: f.rgba[s_idx + 1],
                                            b: f.rgba[s_idx + 2],
                                            detail:0,
                                            weight,
                                        };
                                        obs_fi[count] = fi as u16;
                                        count += 1;
                                    }
                                }

                                if count == 0 {
                                    continue;
                                }

                                let win_idx = if count == 1 || (!TRACK_OWNERS && count>2 && obs[1..count].iter().all(|p| (p.r,p.g,p.b)==(obs[0].r,obs[0].g,obs[0].b))) {
                                    0
                                } else if count == 2 {
                                    let l1 = (obs[0].r as i32 - obs[1].r as i32).abs()
                                        + (obs[0].g as i32 - obs[1].g as i32).abs()
                                        + (obs[0].b as i32 - obs[1].b as i32).abs();
                                    if l1 > 20 {
                                        for k in 0..2 {
                                            let f=&self.frames[obs_fi[k] as usize];
                                            obs[k].detail=local_detail_1px(&f.rgba,rw,rh,cx-(f.gx-min_x) as usize,cy-(f.gy-min_y) as usize);
                                        }
                                        if obs[0].detail <= 2 && obs[1].detail >= 6 {
                                            1
                                        } else if obs[1].detail <= 2 && obs[0].detail >= 6 {
                                            0
                                        } else if obs[0].weight >= obs[1].weight {
                                            0
                                        } else {
                                            1
                                        }
                                    } else if obs[0].weight >= obs[1].weight {
                                        0
                                    } else {
                                        1
                                    }
                                } else {
                                    let mut best_i = 0usize;
                                    let mut best_sup_cnt = 0usize;
                                    let mut best_support = 0u64;
                                    let mut best_w = 0u32;
                                    for i in 0..count {
                                        let oi = obs[i];
                                        let mut sup_cnt = 0usize;
                                        let mut sup_w = 0u64;
                                        for j in 0..count {
                                            let oj = obs[j];
                                            let l1 = (oi.r as i32 - oj.r as i32).abs()
                                                + (oi.g as i32 - oj.g as i32).abs()
                                                + (oi.b as i32 - oj.b as i32).abs();
                                            if l1 <= 20 {
                                                sup_cnt += 1;
                                                sup_w += oj.weight as u64;
                                            }
                                        }
                                        if (sup_cnt, sup_w, oi.weight)
                                            > (best_sup_cnt, best_support, best_w)
                                        {
                                            best_sup_cnt = sup_cnt;
                                            best_support = sup_w;
                                            best_w = oi.weight;
                                            best_i = i;
                                        }
                                    }
                                    best_i
                                };

                                let winner = obs[win_idx];
                                let d_idx = d_row + cx * 4;
                                out_rgba[d_idx] = winner.r;
                                out_rgba[d_idx + 1] = winner.g;
                                out_rgba[d_idx + 2] = winner.b;
                                out_rgba[d_idx + 3] = 255;
                                invalid_px[(cy-y_start) * cw + cx] = 0;
                                if TRACK_OWNERS {
                                    owner_frame[(cy-y_start) * cw + cx] = obs_fi[win_idx];
                                }
                            }
                        }
                    }
                }
                };
                if workers>1 && cw*ch>=1_000_000 && !TRACK_OWNERS {
                    let rows=ch.div_ceil(workers).div_ceil(EXPORT_TILE)*EXPORT_TILE;
                    std::thread::scope(|scope|{
                        for (i,(pixels,valid)) in out_rgba.chunks_mut(rows*dst_stride)
                            .zip(invalid_px.chunks_mut(rows*cw)).enumerate(){
                            let render=&render_rows;
                            scope.spawn(move ||render(i*rows,pixels,valid,&mut []));
                        }
                    });
                } else {
                    render_rows(0,&mut out_rgba,&mut invalid_px,&mut owner_frame);
                }
                (out_rgba, invalid_px, owner_frame)
            }
        };

        if compositor == StitchCompositor::HighDetail {
            seam_blend::preserve_detail_runs(
                &self.frames, rw, rh, dw, dh, &final_static_mask, min_x, min_y, cw, ch,
                &mut out_rgba, &invalid_px, &mut owner_frame,
            );
        }

        // Interactive exports keep the exact rectangle shown in the HUD.
        // The final static mask may exclude pixels already confirmed in the preview.
        if let Some(r) = bounds {
            debug_assert_eq!((min_x, min_y, cw, ch), (self.min_x, self.min_y, self.canvas_w as usize, self.canvas_h as usize));
            for y in r.y..r.y+r.h {
                for i in y*cw+r.x..y*cw+r.x+r.w {
                    if invalid_px[i] != 0 && self.filled_mask[i] == 1 {
                        out_rgba[i*4..i*4+4].copy_from_slice(&self.canvas_rgba[i*4..i*4+4]);
                        invalid_px[i] = 0;
                    }
                }
            }
            if r.w != cw || r.h != ch {
                crop_inpaint::crop_rows(&mut out_rgba, cw, r, 4);
                crop_inpaint::crop_rows(&mut invalid_px, cw, r, 1);
                if TRACK_OWNERS { crop_inpaint::crop_rows(&mut owner_frame, cw, r, 1); }
            }
            return (r.w as u32, r.h as u32, out_rgba, invalid_px, owner_frame);
        }

        // Step 5: Tight crop to clean-covered bounding box so outer static-only strips are cleanly trimmed
        let mut clean_min_x = cw;
        let mut clean_min_y = ch;
        let mut clean_max_x = 0usize;
        let mut clean_max_y = 0usize;
        let mut any_clean = false;
        for y in 0..ch {
            let row = y * cw;
            for x in 0..cw {
                if invalid_px[row + x] == 0 {
                    any_clean = true;
                    if x < clean_min_x { clean_min_x = x; }
                    if x > clean_max_x { clean_max_x = x; }
                    if y < clean_min_y { clean_min_y = y; }
                    if y > clean_max_y { clean_max_y = y; }
                }
            }
        }

        if !any_clean || clean_max_x < clean_min_x || clean_max_y < clean_min_y {
            let fallback_inv: Vec<u8> = self
                .filled_mask
                .iter()
                .map(|&m| if m == 1 { 0 } else { 1 })
                .collect();
            let fallback_own = if TRACK_OWNERS {
                vec![u16::MAX; (self.canvas_w as usize) * (self.canvas_h as usize)]
            } else {
                Vec::new()
            };
            return (
                self.canvas_w,
                self.canvas_h,
                self.canvas_rgba.clone(),
                fallback_inv,
                fallback_own,
            );
        }

        let crop_w = clean_max_x - clean_min_x + 1;
        let crop_h = clean_max_y - clean_min_y + 1;
        if crop_w == cw && crop_h == ch {
            return (cw as u32, ch as u32, out_rgba, invalid_px, owner_frame);
        }

        let rect = CropRect { x: clean_min_x, y: clean_min_y, w: crop_w, h: crop_h };
        crop_inpaint::crop_rows(&mut out_rgba, cw, rect, 4);
        crop_inpaint::crop_rows(&mut invalid_px, cw, rect, 1);
        if TRACK_OWNERS {
            crop_inpaint::crop_rows(&mut owner_frame, cw, rect, 1);
        } else {
            owner_frame = Vec::new();
        }
        (crop_w as u32, crop_h as u32, out_rgba, invalid_px, owner_frame)
    }

    // Release per-frame grayscale planes before allocating the export image.
    fn export_static_mask(&self, rw: usize, rh: usize, dw: usize, dh: usize) -> Vec<bool> {
        // Step 1: Full-session statistical static UI mask (computed fresh from all moving pairs—zero double-counting!)
        // A screen cell is static UI iff it stays RGB-identical in >= 70% of moving frame pairs AND has
        // genuine evidence (contradicts shifted map OR carries UI edge contrast), followed by 1-step UI closing,
        // 4-neighbor speckle removal, and tight 4px dilation.
        let frame_ds: Vec<Vec<u8>> = self
            .frames
            .iter()
            .map(|f| rgba_to_gray_ds(&f.rgba, self.region_w, self.region_h, 4).2)
            .collect();

        let cell_cnt = dw * dh;
        let mut valid_pairs = vec![0u16; cell_cnt];
        let mut same_cnt = vec![0u16; cell_cnt];
        let mut testable_cnt = vec![0u16; cell_cnt];
        let mut evidence_cnt = vec![0u16; cell_cnt];
        let stride = rw * 4;

        for i in 1..self.frames.len() {
            let dx = self.frames[i].gx - self.frames[i - 1].gx;
            let dy = self.frames[i].gy - self.frames[i - 1].gy;
            if dx.abs() < 10 && dy.abs() < 10 {
                continue;
            }
            let excl_ds = exclude_to_ds(self.frames[i].exclude_rect, dw, dh);
            let dx_ds = (dx as f32 / 4.0).round() as isize;
            let dy_ds = (dy as f32 / 4.0).round() as isize;
            let prev_ds = &frame_ds[i - 1];
            let cur_ds = &frame_ds[i];
            let prev_rgba = &self.frames[i - 1].rgba;
            let cur_rgba = &self.frames[i].rgba;

            for y in 0..dh {
                let sy = (y * 4 + 2).min(rh.saturating_sub(1));
                for x in 0..dw {
                    if is_in_exclude_rect(x, y, excl_ds) {
                        continue;
                    }
                    let idx = y * dw + x;
                    valid_pairs[idx] = valid_pairs[idx].saturating_add(1);
                    let a = prev_ds[idx] as i32;
                    let b = cur_ds[idx] as i32;
                    if (a - b).abs() <= 2 {
                        let sx = (x * 4 + 2).min(rw.saturating_sub(1));
                        let p_off = sy * stride + sx * 4;
                        let rgb_diff = (prev_rgba[p_off] as i32 - cur_rgba[p_off] as i32).abs()
                            + (prev_rgba[p_off + 1] as i32 - cur_rgba[p_off + 1] as i32).abs()
                            + (prev_rgba[p_off + 2] as i32 - cur_rgba[p_off + 2] as i32).abs();
                        if rgb_diff <= 12 {
                            same_cnt[idx] = same_cnt[idx].saturating_add(1);
                            // Check BOTH forward (world point in prev) and reverse (world point in cur)
                            // so edge/corner UI buttons are still testable when panning toward their corner!
                            let px = x as isize + dx_ds;
                            let py = y as isize + dy_ds;
                            let fwd_in = px >= 0
                                && (px as usize) < dw
                                && py >= 0
                                && (py as usize) < dh;
                            let rx = x as isize - dx_ds;
                            let ry = y as isize - dy_ds;
                            let rev_in = rx >= 0
                                && (rx as usize) < dw
                                && ry >= 0
                                && (ry as usize) < dh;
                            if fwd_in || rev_in {
                                testable_cnt[idx] = testable_cnt[idx].saturating_add(1);
                                let fwd_diff = fwd_in
                                    && (b - prev_ds[(py as usize) * dw + (px as usize)] as i32).abs() > 6;
                                let rev_diff = rev_in
                                    && (a - cur_ds[(ry as usize) * dw + (rx as usize)] as i32).abs() > 6;
                                if fwd_diff || rev_diff {
                                    evidence_cnt[idx] = evidence_cnt[idx].saturating_add(1);
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut is_same_enough = vec![false; cell_cnt];
        let mut seed_static = vec![false; cell_cnt];
        let mut has_internal_edge = vec![false; cell_cnt];
        for idx in 0..cell_cnt {
            let vp = valid_pairs[idx] as u32;
            let sc = same_cnt[idx] as u32;
            let tc = testable_cnt[idx] as u32;
            let ec = evidence_cnt[idx] as u32;
            if vp > 0 && sc * 100 >= vp * 75 && (vp < 2 || sc >= 2) {
                is_same_enough[idx] = true;
                // Require genuine repeated contradiction against moving map content (measured over
                // testable in-bounds pairs) so flat lake/land NEVER seeds a false black hole, while
                // corner/edge static UI widgets achieve high contradiction ratio!
                let strong_evidence = if tc >= 3 {
                    ec >= 2 && ec * 100 >= tc * 42
                } else if tc > 0 {
                    ec >= tc
                } else {
                    false
                };
                if strong_evidence {
                    seed_static[idx] = true;
                }
            }
        }

        // Also seed pixels with sharp INTERNAL UI contrast verified stationary across first, middle & last frames:
        // real UI bars/buttons keep identical borders/icons/text at the same screen coords, whereas flat lakes/parks don't!
        let ref_ds = &frame_ds[0];
        let mid_ds = &frame_ds[frame_ds.len() / 2];
        let last_ds = frame_ds.last().unwrap_or(ref_ds);
        let ref_rgba = &self.frames[0].rgba;
        for y in 0..dh {
            for x in 0..dw {
                let idx = y * dw + x;
                if !is_same_enough[idx] {
                    continue;
                }
                let c0 = ref_ds[idx] as i32;
                let cm = mid_ds[idx] as i32;
                let c1 = last_ds[idx] as i32;
                if (c0 - cm).abs() > 3 || (c0 - c1).abs() > 3 {
                    continue;
                }
                let mut internal_g = 0i32;
                for nidx in [
                    (x + 1 < dw).then_some(idx + 1),
                    (x > 0).then_some(idx.saturating_sub(1)),
                    (y + 1 < dh).then_some(idx + dw),
                    (y > 0).then_some(idx.saturating_sub(dw)),
                ]
                .into_iter()
                .flatten()
                {
                    if is_same_enough[nidx] {
                        let g0 = (c0 - ref_ds[nidx] as i32).abs();
                        let gm = (cm - mid_ds[nidx] as i32).abs();
                        let g1 = (c1 - last_ds[nidx] as i32).abs();
                        internal_g = internal_g.max(g0.min(gm).min(g1));
                    }
                }
                if internal_g >= 8 {
                    has_internal_edge[idx] = true;
                    seed_static[idx] = true;
                }
            }
        }

        // Component-bounded same-RGB flood-fill from verified UI seeds through `is_same_enough` cells:
        // - Fills uniform interiors of genuine static UI widgets (search boxes, floating buttons,
        //   and full-width copyright bars up to 256px between glyphs) with `l1 <= 9`;
        // - Rejects any connected component that spills into a huge flat lake or map background
        //   (e.g. Chao Lake water or `#F7F8FA` light-grey land), preventing false black holes!
        let mut filled_static = seed_static.clone();
        let mut visited = vec![false; cell_cnt];
        let max_widget_cells = (cell_cnt / 8).max(400);
        let max_widget_w = (dw * 55 / 100).max(20);
        let max_widget_h = (dh * 30 / 100).max(16);
        let max_bar_thickness = 14usize; // 56px thick horizontal/vertical UI strip
        let mut queue: std::collections::VecDeque<(usize, usize, u8)> = std::collections::VecDeque::new();
        let mut comp: Vec<usize> = Vec::new();

        for sy0 in 0..dh {
            for sx0 in 0..dw {
                let start = sy0 * dw + sx0;
                if !seed_static[start] || visited[start] {
                    continue;
                }
                visited[start] = true;
                queue.clear();
                comp.clear();
                queue.push_back((sx0, sy0, 0));
                comp.push(start);
                let (mut min_x, mut max_x) = (sx0, sx0);
                let (mut min_y, mut max_y) = (sy0, sy0);
                let mut overflowed = false;

                while let Some((x, y, dist)) = queue.pop_front() {
                    if dist >= 32 {
                        continue;
                    }
                    let sy = (y * 4 + 2).min(rh.saturating_sub(1));
                    let sx = (x * 4 + 2).min(rw.saturating_sub(1));
                    let c_off = sy * stride + sx * 4;
                    let cr = ref_rgba[c_off] as i32;
                    let cg = ref_rgba[c_off + 1] as i32;
                    let cb = ref_rgba[c_off + 2] as i32;

                    let neighbors: [(isize, isize); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
                    for (ox, oy) in neighbors {
                        let nx = x as isize + ox;
                        let ny = y as isize + oy;
                        if nx < 0 || nx >= dw as isize || ny < 0 || ny >= dh as isize {
                            continue;
                        }
                        let nxu = nx as usize;
                        let nyu = ny as usize;
                        let nidx = nyu * dw + nxu;
                        if visited[nidx] || !is_same_enough[nidx] {
                            continue;
                        }
                        let nsy = (nyu * 4 + 2).min(rh.saturating_sub(1));
                        let nsx = (nxu * 4 + 2).min(rw.saturating_sub(1));
                        let n_off = nsy * stride + nsx * 4;
                        let l1 = (cr - ref_rgba[n_off] as i32).abs()
                            + (cg - ref_rgba[n_off + 1] as i32).abs()
                            + (cb - ref_rgba[n_off + 2] as i32).abs();
                        if l1 <= 9 {
                            visited[nidx] = true;
                            comp.push(nidx);
                            min_x = min_x.min(nxu);
                            max_x = max_x.max(nxu);
                            min_y = min_y.min(nyu);
                            max_y = max_y.max(nyu);
                            if comp.len() > max_widget_cells * 2 {
                                overflowed = true;
                            } else {
                                let next_dist = if seed_static[nidx] { 0 } else { dist + 1 };
                                queue.push_back((nxu, nyu, next_dist));
                            }
                        }
                    }
                }

                let cw_c = max_x - min_x + 1;
                let ch_c = max_y - min_y + 1;
                let is_thin_bar = ch_c <= max_bar_thickness || cw_c <= max_bar_thickness;
                let is_compact_widget =
                    cw_c <= max_widget_w && ch_c <= max_widget_h && comp.len() <= max_widget_cells;

                if !overflowed && (is_thin_bar || is_compact_widget) {
                    for &idx in &comp {
                        filled_static[idx] = true;
                    }
                } else {
                    // Spilled into a huge flat map region (lake / light-grey land): reject flood-fill
                    // and strip non-edge false seeds so flat terrain NEVER becomes a black hole.
                    for &idx in &comp {
                        filled_static[idx] = has_internal_edge[idx];
                    }
                }
            }
        }

        clean_and_dilate_mask(&filled_static, dw, dh, 1)
    }

    /// Clean 1D Scroll export reconstruction (v2.3.2):
    /// 1. **Per-Frame Motion Consistency Block Classification** (16x16 full-res blocks, NO cross-frame
    ///    permanent mask!):
    ///    - `Flat` (< MIN_TEXTURED textured pixels, e.g. white page margins): ALWAYS written -> zero
    ///      false holes, zero horizontal colored streaks, zero black wedges;
    ///    - `Scroll` (agrees with this frame's `dy`): written -> sticky-after-scroll sidebars like
    ///      Baidu Hot Search are 100% preserved during their scrolling phase!
    ///    - `Fixed` / `Other` (stays fixed or moves opposite to `dy`): skipped ONLY on the frames where
    ///      it is frozen/inconsistent -> permanently fixed "下载/辅助" buttons never write, and frozen
    ///      sticky sidebars never repeat down the page or erase Frame 0!
    /// 2. Right-edge browser scrollbar strip detection & clean auto-trim;
    /// 3. Row-distance center priority (`compute_row_priority`) compositing;
    /// 4. Safe Push-Pull pyramid fallback (NEVER horizontal row copying!) for any rare unfilled patch.
    fn build_export_canvas_scroll1d(&self) -> (u32, u32, Vec<u8>, ExportMetrics) {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum BlockKind {
            Flat,
            Scroll,
            Fixed,
            Other,
        }

        let t0 = std::time::Instant::now();
        let rw = self.region_w as usize;
        let rh = self.region_h as usize;
        let stride = rw * 4;

        let sy_start = self.sticky_header_h.min(rh.saturating_sub(8));
        let sy_end = rh.saturating_sub(self.sticky_footer_h).max(sy_start + 1);

        const BS: usize = 8;
        const T_GRAD: i32 = 10;
        const MIN_TEX: usize = 4;
        let gw = (rw + BS - 1) / BS;
        let gh = (rh + BS - 1) / BS;

        // Helper: classifies every 8x8 block of `cur` relative to `prev` with verified scroll `dy`.
        // Returns `(skip_block, halo_fixed_block, raw_kinds)`:
        // - `skip_block`: block is Fixed or Other -> skip all pixels;
        // - `halo_fixed_block`: 1-block (8px) ring around Fixed blocks -> skip ONLY pixel-exact
        //   screen-fixed pixels (`diff0 <= 12`), cleanly erasing straddling button edges without clipping
        //   adjacent scrolling content or punching holes in white margins!
        let classify_pair =
            |prev_rgba: &[u8], cur_rgba: &[u8], dy: usize| -> (Vec<bool>, Vec<bool>, Vec<BlockKind>) {
                let mut kinds = vec![BlockKind::Flat; gw * gh];
                let mut block_all_fixed = vec![false; gw * gh];

                for by in 0..gh {
                    let y0 = (by * BS).max(sy_start);
                    let y1 = ((by + 1) * BS).min(sy_end);
                    if y1 <= y0 {
                        continue;
                    }
                    for bx in 0..gw {
                        let x0 = bx * BS;
                        let x1 = ((bx + 1) * BS).min(rw);
                        let mut n_tex = 0usize;
                        let mut e0_tex = 0usize;
                        let mut ns_tex = 0usize;
                        let mut es_tex = 0usize;
                        let mut tot_px = 0usize;
                        let mut e0_all = 0usize;

                        for y in y0..y1 {
                            let y_dn = (y + 1).min(rh - 1);
                            for x in x0..x1 {
                                let x_rt = (x + 1).min(rw - 1);
                                let c_l = luma_at(cur_rgba, stride, x, y);
                                let g = (c_l - luma_at(cur_rgba, stride, x_rt, y)).abs()
                                    + (c_l - luma_at(cur_rgba, stride, x, y_dn)).abs();
                                let o = y * stride + x * 4;
                                let diff0 = (cur_rgba[o] as i32 - prev_rgba[o] as i32).abs()
                                    + (cur_rgba[o + 1] as i32 - prev_rgba[o + 1] as i32).abs()
                                    + (cur_rgba[o + 2] as i32 - prev_rgba[o + 2] as i32).abs();
                                tot_px += 1;
                                if diff0 <= 12 {
                                    e0_all += 1;
                                }

                                if g >= T_GRAD {
                                    n_tex += 1;
                                    if diff0 <= 12 {
                                        e0_tex += 1;
                                    }
                                    // Don't compare against prev's outermost 6px bottom edge (may hold bottom-edge shadows/lines!)
                                    if y + dy < sy_end.saturating_sub(6) {
                                        ns_tex += 1;
                                        let os = (y + dy) * stride + x * 4;
                                        let diffs = (cur_rgba[o] as i32 - prev_rgba[os] as i32).abs()
                                            + (cur_rgba[o + 1] as i32 - prev_rgba[os + 1] as i32).abs()
                                            + (cur_rgba[o + 2] as i32 - prev_rgba[os + 2] as i32).abs();
                                        if diffs <= 16 {
                                            es_tex += 1;
                                        }
                                    }
                                }
                            }
                        }

                        let idx = by * gw + bx;
                        if tot_px > 0 && e0_all * 10 >= tot_px * 9 {
                            block_all_fixed[idx] = true;
                        }

                        kinds[idx] = if n_tex < MIN_TEX {
                            BlockKind::Flat
                        } else if ns_tex >= MIN_TEX && es_tex * 10 >= ns_tex * 6 {
                            BlockKind::Scroll
                        } else if e0_tex * 10 >= n_tex * 6 {
                            BlockKind::Fixed
                        } else if ns_tex < MIN_TEX {
                            BlockKind::Scroll
                        } else {
                            BlockKind::Other
                        };
                    }
                }

                // Propagate Fixed into adjacent solid interior blocks of a floating widget (non-white, >= 90% screen-fixed)
                // and downward into bottom newly-exposed strip for vertically contiguous fixed widgets.
                for _ in 0..3 {
                    let prev_k = kinds.clone();
                    for by in 0..gh {
                        for bx in 0..gw {
                            let idx = by * gw + bx;
                            if prev_k[idx] != BlockKind::Flat || !block_all_fixed[idx] {
                                continue;
                            }
                            let sx = (bx * BS + BS / 2).min(rw - 1);
                            let sy = (by * BS + BS / 2).min(rh - 1);
                            let o = sy * stride + sx * 4;
                            let is_pure_white = cur_rgba[o] >= 250 && cur_rgba[o + 1] >= 250 && cur_rgba[o + 2] >= 250;
                            if is_pure_white {
                                continue;
                            }
                            let touches_fixed = (bx > 0 && prev_k[idx - 1] == BlockKind::Fixed)
                                || (bx + 1 < gw && prev_k[idx + 1] == BlockKind::Fixed)
                                || (by > 0 && prev_k[idx - gw] == BlockKind::Fixed)
                                || (by + 1 < gh && prev_k[idx + gw] == BlockKind::Fixed);
                            if touches_fixed {
                                kinds[idx] = BlockKind::Fixed;
                            }
                        }
                    }
                }

                let mut skip = vec![false; gw * gh];
                let mut halo = vec![false; gw * gh];
                for by in 0..gh {
                    for bx in 0..gw {
                        let idx = by * gw + bx;
                        if kinds[idx] == BlockKind::Fixed || kinds[idx] == BlockKind::Other {
                            skip[idx] = true;
                            if kinds[idx] == BlockKind::Fixed {
                                let y0 = by.saturating_sub(1);
                                let y1 = (by + 1).min(gh - 1);
                                let x0 = bx.saturating_sub(1);
                                let x1 = (bx + 1).min(gw - 1);
                                for ny in y0..=y1 {
                                    for nx in x0..=x1 {
                                        halo[ny * gw + nx] = true;
                                    }
                                }
                            }
                        }
                    }
                }
                (skip, halo, kinds)
            };

        // Compute per-frame skip + halo masks (Frame 0 uses Frame 0->1 lookahead so permanently fixed floating
        // buttons are skipped on Frame 0 while sticky-after-scroll sidebars that move on Frame 0->1 are KEPT!)
        let mut frame_skips: Vec<Vec<bool>> = Vec::with_capacity(self.frames.len());
        let mut frame_halos: Vec<Vec<bool>> = Vec::with_capacity(self.frames.len());
        let mut frame_kinds: Vec<Vec<BlockKind>> = Vec::with_capacity(self.frames.len());

        let dy01 = (self.frames[1].gy - self.frames[0].gy).max(1) as usize;
        let (_skip0, halo0, kinds0) = classify_pair(&self.frames[0].rgba, &self.frames[1].rgba, dy01);
        let mut f0_skip = vec![false; gw * gh];
        for i in 0..(gw * gh) {
            if kinds0[i] == BlockKind::Fixed {
                f0_skip[i] = true;
            }
        }
        frame_skips.push(f0_skip);
        frame_halos.push(halo0);
        frame_kinds.push(kinds0);

        for i in 1..self.frames.len() {
            let dy = (self.frames[i].gy - self.frames[i - 1].gy).max(1) as usize;
            let (sk, hl, kd) = classify_pair(&self.frames[i - 1].rgba, &self.frames[i].rgba, dy);
            frame_skips.push(sk);
            frame_halos.push(hl);
            frame_kinds.push(kd);
        }

        // Step 2: Detect right-edge browser scrollbar strip (static rail/arrows OR reverse-moving thumb)
        let max_sb_w = 28usize.min(rw / 8);
        let mut scrollbar_trim_w = 0usize;
        if max_sb_w >= 8 && sy_end > sy_start + 32 {
            let x_check_start = rw - max_sb_w;
            let mut col_abn = vec![0usize; max_sb_w];
            let mut col_tot = vec![0usize; max_sb_w];
            let y_step = ((sy_end - sy_start) / 60).max(2);

            for i in 1..self.frames.len() {
                let dy = (self.frames[i].gy - self.frames[i - 1].gy).max(0) as usize;
                if dy < 12 {
                    continue;
                }
                let prev_rgba = &self.frames[i - 1].rgba;
                let cur_rgba = &self.frames[i].rgba;
                let kinds_i = &frame_kinds[i];
                let mut sy = sy_start + 4;
                while sy + dy < sy_end.saturating_sub(4) {
                    let by = (sy / BS).min(gh - 1);
                    for k in 0..max_sb_w {
                        let x = x_check_start + k;
                        let bx = (x / BS).min(gw - 1);
                        col_tot[k] += 1;
                        let c_luma = luma_at(cur_rgba, stride, x, sy);
                        let p_fixed = luma_at(prev_rgba, stride, x, sy);
                        let p_scroll = luma_at(prev_rgba, stride, x, sy + dy);
                        let fails_scroll = (c_luma - p_scroll).abs() > 10;
                        let moves_independently = fails_scroll && (c_luma - p_fixed).abs() > 4;
                        let static_non_bg = fails_scroll && (c_luma - p_fixed).abs() <= 2;
                        let blk_bad = matches!(kinds_i[by * gw + bx], BlockKind::Fixed | BlockKind::Other);
                        if blk_bad || moves_independently || static_non_bg {
                            col_abn[k] += 1;
                        }
                    }
                    sy += y_step;
                }
            }

            let mut detected = 0usize;
            let mut clean_gap = 0usize;
            for offset in 0..max_sb_w {
                let k = max_sb_w - 1 - offset;
                let frac = if col_tot[k] > 0 {
                    col_abn[k] as f32 / col_tot[k] as f32
                } else {
                    0.0
                };
                if frac >= 0.14 {
                    detected = offset + 1;
                    clean_gap = 0;
                } else {
                    clean_gap += 1;
                    if clean_gap >= 3 {
                        break;
                    }
                }
            }
            if detected >= 8 && detected <= 26 {
                scrollbar_trim_w = (detected + 2).min(max_sb_w);
            }
        }

        // Step 3: Per-frame motion-consistent + row-priority clean 1D compositing
        let min_y = self.frames.iter().map(|f| f.gy).min().unwrap_or(0);
        let max_y = self
            .frames
            .iter()
            .map(|f| f.gy + self.region_h as i32)
            .max()
            .unwrap_or(self.region_h as i32);
        let out_w = rw.saturating_sub(scrollbar_trim_w).max(16);
        let out_h = (max_y - min_y).max(1) as usize;
        let dst_stride = out_w * 4;

        let mut out_rgba = vec![255u8; out_w * out_h * 4];
        let mut filled = vec![0u8; out_w * out_h];
        let mut prio_buf = vec![0u8; out_w * out_h];

        // Stamp Frame 0 sticky header cleanly once at top
        if sy_start > 0 {
            let f0 = &self.frames[0];
            for sy in 0..sy_start.min(out_h) {
                out_rgba[sy * dst_stride..(sy + 1) * dst_stride]
                    .copy_from_slice(&f0.rgba[sy * stride..sy * stride + dst_stride]);
                for x in 0..out_w {
                    filled[sy * out_w + x] = 1;
                    prio_buf[sy * out_w + x] = 255;
                }
            }
        }

        for (fi, f) in self.frames.iter().enumerate() {
            let off_y = (f.gy - min_y) as isize;
            let skip_blocks = &frame_skips[fi];
            let halo_blocks = &frame_halos[fi];
            let peer_rgba = if fi == 0 {
                &self.frames[1].rgba
            } else {
                &self.frames[fi - 1].rgba
            };

            for sy in sy_start..sy_end {
                let dy = off_y + sy as isize;
                if dy < 0 || dy >= out_h as isize {
                    continue;
                }
                let dyu = dy as usize;
                let by = (sy / BS).min(gh - 1);
                let rp = compute_row_priority(sy, sy_start, sy_end);

                for sx in 0..out_w {
                    if is_in_exclude_rect(sx, sy, f.exclude_rect) {
                        continue;
                    }
                    let bx = (sx / BS).min(gw - 1);
                    let bidx = by * gw + bx;
                    if skip_blocks[bidx] {
                        continue;
                    }
                    let s_idx = sy * stride + sx * 4;
                    if halo_blocks[bidx] {
                        let diff0 = (f.rgba[s_idx] as i32 - peer_rgba[s_idx] as i32).abs()
                            + (f.rgba[s_idx + 1] as i32 - peer_rgba[s_idx + 1] as i32).abs()
                            + (f.rgba[s_idx + 2] as i32 - peer_rgba[s_idx + 2] as i32).abs();
                        let is_pure_white =
                            f.rgba[s_idx] >= 250 && f.rgba[s_idx + 1] >= 250 && f.rgba[s_idx + 2] >= 250;
                        if diff0 <= 12 && !is_pure_white {
                            continue;
                        }
                    }
                    let p_idx = dyu * out_w + sx;
                    if filled[p_idx] == 0 || rp > prio_buf[p_idx] {
                        let d_idx = dyu * dst_stride + sx * 4;
                        out_rgba[d_idx..d_idx + 4].copy_from_slice(&f.rgba[s_idx..s_idx + 4]);
                        filled[p_idx] = 1;
                        prio_buf[p_idx] = rp;
                    }
                }
            }
        }

        // Stamp sticky footer cleanly once at very bottom from last frame
        if self.sticky_footer_h > 0 {
            if let Some(last) = self.frames.last() {
                let foot_start = rh.saturating_sub(self.sticky_footer_h);
                let off_y = (last.gy - min_y) as isize;
                for sy in foot_start..rh {
                    let dy = off_y + sy as isize;
                    if dy < 0 || dy >= out_h as isize {
                        continue;
                    }
                    let dyu = dy as usize;
                    out_rgba[dyu * dst_stride..(dyu + 1) * dst_stride]
                        .copy_from_slice(&last.rgba[sy * stride..sy * stride + dst_stride]);
                    for x in 0..out_w {
                        filled[dyu * out_w + x] = 1;
                    }
                }
            }
        }

        // Step 4: Safe Push-Pull pyramid fill ONLY for rare unfilled patches (e.g., behind a floating
        // button at the very bottom of the last frame). NEVER horizontally smears neighboring text!
        let mut invalid_px = vec![0u8; out_w * out_h];
        let mut unfilled_px = 0usize;
        for i in 0..(out_w * out_h) {
            if filled[i] == 0 {
                invalid_px[i] = 1;
                unfilled_px += 1;
            }
        }
        let inpainted_px = if unfilled_px > 0 {
            crop_inpaint::inpaint_holes_push_pull(&mut out_rgba, &invalid_px, &invalid_px, out_w, out_h)
        } else {
            0
        };

        let metrics = ExportMetrics {
            raw_w: rw as u32,
            raw_h: out_h as u32,
            out_w: out_w as u32,
            out_h: out_h as u32,
            retained_area_pct: (out_w as f32 * 100.0) / (rw.max(1) as f32),
            border_invalid_px: 0,
            inpainted_px,
            inpainted_pct: (inpainted_px as f32 * 100.0) / ((out_w * out_h).max(1) as f32),
            unrepaired_hole_px: 0,
            unrepaired_hole_pct: 0.0,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        };
        (out_w as u32, out_h as u32, out_rgba, metrics)
    }

    pub fn detail(&self,x:f64,y:f64)->(Vec<u8>,u32,u32) {
        let (cw,ch)=(self.canvas_w as usize,self.canvas_h as usize);
        let (w,h)=(cw.min(960),ch.min(720));
        let left=((x*cw as f64) as usize).saturating_sub(w/2).min(cw-w);
        let top=((y*ch as f64) as usize).saturating_sub(h/2).min(ch-h);
        let mut pixels=Vec::with_capacity(w*h*4);
        for row in top..top+h {
            let offset=(row*cw+left)*4;
            pixels.extend_from_slice(&self.canvas_rgba[offset..offset+w*4]);
        }
        (pixels,w as u32,h as u32)
    }

    fn refresh_preview_jpeg(&mut self) {
        if self.mode == StitchMode::Pan2d {
            self.live_crop_analysis = crop_inpaint::analyze_live(
                &self.canvas_rgba,
                &self.filled_mask,
                self.canvas_w as usize,
                self.canvas_h as usize,
            );
            if let Some(ca) = &mut self.live_crop_analysis {
                let w = self.canvas_w as usize;
                if !crop_inpaint::preserves_panorama(&self.filled_mask, 1, w, ca.rect) {
                    ca.rect = crop_inpaint::CropRect { x: 0, y: 0, w, h: self.canvas_h as usize };
                    ca.retained_area_pct = 100.0;
                }
            }
        } else {
            self.live_crop_analysis = None;
        }

        let Some(rgb) = crate::image_util::fit_rgb(
            &self.canvas_rgba, self.canvas_w, self.canvas_h, 340, FilterType::Triangle,
        ) else {
            return;
        };
        let mut cursor = Cursor::new(Vec::new());
        if rgb.write_to(&mut cursor, image::ImageFormat::Jpeg).is_ok() {
            self.preview_jpeg = cursor.into_inner();
        }
    }

    pub fn preview_jpeg_bytes(&self) -> &[u8] {
        &self.preview_jpeg
    }

    pub fn export_preview(&self, auto_crop: bool, transparent: bool, compositor: StitchCompositor)
        -> (u32, u32, Vec<u8>, ExportMetrics)
    {
        if self.mode != StitchMode::Pan2d || self.frames.len() < 2 {
            return self.export_rgba_with_compositor(auto_crop, transparent, compositor);
        }
        let full = CropRect { x: 0, y: 0, w: self.canvas_w as usize, h: self.canvas_h as usize };
        let r = self.live_crop_analysis.as_ref().filter(|_| auto_crop).map_or(full, |a| a.rect);
        let (_, _, rgba, invalid, _) = self.compose_panorama::<false>(compositor, Some(r));
        // Repair holes inside the chosen bounds without a second automatic crop.
        crop_inpaint::finish_owned(rgba, invalid, r.w, r.h, false, transparent)
    }

    /// Exports the final composited panorama with chosen compositor (`LegacyPerPixel` default vs
    /// `ExperimentalBlockSeam` v2.3.0), optional auto-crop, smooth-ring Push-Pull inpainting, and metrics.
    pub fn export_rgba_with_compositor(
        &self,
        auto_crop: bool,
        transparent_exterior: bool,
        compositor: StitchCompositor,
    ) -> (u32, u32, Vec<u8>, ExportMetrics) {
        if self.mode == StitchMode::Pan2d && self.frames.len() >= 2 {
            let (cw, ch, raw_rgba, invalid_px, _) = self.build_export_canvas_pan2d_with_mask::<false>(compositor);
            crop_inpaint::finish_owned(
                raw_rgba,
                invalid_px,
                cw as usize,
                ch as usize,
                auto_crop,
                transparent_exterior,
            )
        } else if self.mode == StitchMode::Scroll1d && self.frames.len() >= 2 {
            self.build_export_canvas_scroll1d()
        } else {
            let metrics = ExportMetrics {
                raw_w: self.canvas_w,
                raw_h: self.canvas_h,
                out_w: self.canvas_w,
                out_h: self.canvas_h,
                retained_area_pct: 100.0,
                ..Default::default()
            };
            (self.canvas_w, self.canvas_h, self.canvas_rgba.clone(), metrics)
        }
    }

    pub fn export_rgba(
        &self,
        auto_crop: bool,
        transparent_exterior: bool,
    ) -> (u32, u32, Vec<u8>, ExportMetrics) {
        self.export_rgba_with_compositor(auto_crop, transparent_exterior, StitchCompositor::LegacyPerPixel)
    }

    /// Reconstructs a `StitchSession` deterministically from a disk-recorded frame sequence for offline replay.
    pub fn from_loaded_recording(rec: replay::LoadedRecording) -> Result<Self, String> {
        let first = rec
            .frames
            .first()
            .ok_or_else(|| "回放包为空".to_string())?;
        let mut sess = Self::new(rec.mode, 0, 0, rec.region_w, rec.region_h, first.rgba.clone());
        sess.frames = rec.frames;
        if let Some(last) = sess.frames.last() {
            sess.last_gx = last.gx;
            sess.last_gy = last.gy;
            let (_, _, ds) = rgba_to_gray_ds(&last.rgba, sess.region_w, sess.region_h, 4);
            sess.last_grad_ds = compute_grad_ds(&ds, sess.ds_w, sess.ds_h);
            sess.last_gray_ds = ds.clone();
            sess.prev_sample_ds = ds;
        }
        sess.rebuild_canvas_from_frames();
        sess.refresh_preview_jpeg();
        Ok(sess)
    }

    /// Saves the current frame sequence to `out_dir` AND runs an instant offline A/B comparison
    /// exporting `out_legacy.png`, `out_experimental_seam.png`, and `ab_report.txt` for side-by-side review!
    pub fn save_recording_and_ab_compare(
        &self,
        out_dir: &Path,
        auto_crop: bool,
    ) -> Result<String, String> {
        replay::save_recording(out_dir, self.mode, self.region_w, self.region_h, &self.frames)?;

        let (lw, lh, l_rgba, l_m) =
            self.export_rgba_with_compositor(auto_crop, false, StitchCompositor::LegacyPerPixel);
        if let Some(img) = ImageBuffer::<Rgba<u8>, _>::from_raw(lw, lh, l_rgba) {
            let _ = img.save(out_dir.join("out_legacy.png"));
        }

        let (ew, eh, e_rgba, e_m) = self.export_rgba_with_compositor(
            auto_crop,
            false,
            StitchCompositor::ExperimentalBlockSeam,
        );
        if let Some(img) = ImageBuffer::<Rgba<u8>, _>::from_raw(ew, eh, e_rgba) {
            let _ = img.save(out_dir.join("out_experimental_seam.png"));
        }

        let report = format!(
            "YeahShot Stitch A/B Replay Report\n\
             Frames: {} ({}x{})\n\
             AutoCrop: {}\n\n\
             [Legacy Per-Pixel Consensus]\n\
             - Output: {}x{} (retained {:.1}%, border_invalid={}px, inpainted={}px/{:.2}%, unrepaired={}px, post_ms={}ms)\n\n\
             [Experimental Block-MRF + Micro-Align + Gain-Comp + DP Seam]\n\
             - Output: {}x{} (retained {:.1}%, border_invalid={}px, inpainted={}px/{:.2}%, unrepaired={}px, post_ms={}ms)\n",
            self.frames.len(),
            self.region_w,
            self.region_h,
            auto_crop,
            l_m.out_w,
            l_m.out_h,
            l_m.retained_area_pct,
            l_m.border_invalid_px,
            l_m.inpainted_px,
            l_m.inpainted_pct,
            l_m.unrepaired_hole_px,
            l_m.elapsed_ms,
            e_m.out_w,
            e_m.out_h,
            e_m.retained_area_pct,
            e_m.border_invalid_px,
            e_m.inpainted_px,
            e_m.inpainted_pct,
            e_m.unrepaired_hole_px,
            e_m.elapsed_ms,
        );
        let _ = std::fs::write(out_dir.join("ab_report.txt"), report);
        Ok(out_dir.to_string_lossy().into_owned())
    }

    pub fn final_rgba(&self) -> (u32, u32, Vec<u8>) {
        let (w, h, rgba, _) = self.export_rgba(false, false);
        (w, h, rgba)
    }

    pub fn status(&self) -> StitchStatusDto {
        let cw = self.canvas_w.max(1) as f32;
        let ch = self.canvas_h.max(1) as f32;
        let (crop_norm_x, crop_norm_y, crop_norm_w, crop_norm_h, crop_width, crop_height, crop_area_pct, bad_ratio_pct, hole_markers) =
            if let Some(ca) = &self.live_crop_analysis {
                let markers: Vec<HoleMarkerDto> = ca
                    .holes
                    .iter()
                    .take(24)
                    .map(|h| HoleMarkerDto {
                        norm_x: (h.x0 as f32 / cw).clamp(0.0, 1.0),
                        norm_y: (h.y0 as f32 / ch).clamp(0.0, 1.0),
                        norm_w: ((h.x1.saturating_sub(h.x0) + 1) as f32 / cw).clamp(0.015, 1.0),
                        norm_h: ((h.y1.saturating_sub(h.y0) + 1) as f32 / ch).clamp(0.015, 1.0),
                        repairable: h.repairable,
                    })
                    .collect();
                (
                    (ca.rect.x as f32 / cw).clamp(0.0, 1.0),
                    (ca.rect.y as f32 / ch).clamp(0.0, 1.0),
                    (ca.rect.w as f32 / cw).clamp(0.0, 1.0),
                    (ca.rect.h as f32 / ch).clamp(0.0, 1.0),
                    ca.rect.w as u32,
                    ca.rect.h as u32,
                    ca.retained_area_pct,
                    ca.bad_ratio_pct,
                    markers,
                )
            } else {
                (0.0, 0.0, 1.0, 1.0, self.canvas_w, self.canvas_h, 100.0, 0.0, Vec::new())
            };

        StitchStatusDto {
            active: true,
            mode: self.mode,
            paused: self.paused,
            frame_count: self.frames.len(),
            canvas_width: self.canvas_w,
            canvas_height: self.canvas_h,
            preview_version: self.preview_version,
            vp_norm_x: ((self.last_gx - self.min_x) as f32 / cw).clamp(0.0, 1.0),
            vp_norm_y: ((self.last_gy - self.min_y) as f32 / ch).clamp(0.0, 1.0),
            vp_norm_w: (self.region_w as f32 / cw).clamp(0.02, 1.0),
            vp_norm_h: (self.region_h as f32 / ch).clamp(0.02, 1.0),
            crop_norm_x,
            crop_norm_y,
            crop_norm_w,
            crop_norm_h,
            crop_width,
            crop_height,
            crop_area_pct,
            bad_ratio_pct,
            hole_markers,
            hint: self.last_hint.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Private recording stays outside the repository. These are regression
    /// fingerprints for the baseline without a mouse prior, not ground truth.
    #[test]
    #[ignore = "requires the 14-frame 1783x761 YEAHSHOT_PAN_REPLAY fixture"]
    fn recorded_pan_equivalence() {
        fn fingerprint(bytes: &[u8]) -> u64 {
            bytes.iter().fold(0xcbf29ce484222325, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))
        }
        let path = std::env::var("YEAHSHOT_PAN_REPLAY").unwrap();
        let rec = replay::load_recording(Path::new(&path)).unwrap();
        assert_eq!((rec.region_w, rec.region_h, rec.frames.len()), (1783, 761, 14));
        let mut session = StitchSession::new(rec.mode, 0, 0, rec.region_w, rec.region_h, rec.frames[0].rgba.clone());
        let positions = [(0,-134),(-2,-156),(-2,-174),(-3,-195),(-4,-207),(-5,-220),
                         (6,-29),(17,168),(17,245),(13,300),(11,315),(2,368),(14,408)];
        for (f, expected) in rec.frames.iter().skip(1).zip(positions) {
            let meta = StitchFrameMeta { exclude_rect: f.exclude_rect, ..Default::default() };
            assert!(session.process_frame(f.rgba.clone(), meta).unwrap());
            assert_eq!((session.last_gx, session.last_gy), expected);
        }
        let (_, _, pixels, _) = session.export_rgba(true, false);
        // Keep the original fixture checks. The December recording’s
        // fast and block-seam baselines were reproduced with v2.12.1.
        let december = fingerprint(&rec.frames[0].rgba) == 0xc254228e1b68117e;
        let (processed, fast, seam) = if december {
            (0xc0e5f6744b3e9ab7, 0x4c7a85b456fd2b9c, 0x75e89e22fafb9acb)
        } else {
            (0x4b876f1d396645ae, 0x8acd5d199e94692f, 0xe478075e073f1e5e)
        };
        assert_eq!(fingerprint(&pixels), processed);
        let replay = StitchSession::from_loaded_recording(rec).unwrap();
        if december {
            let (w, h, hd, _) = replay.export_rgba_with_compositor(true, false, StitchCompositor::HighDetail);
            assert_eq!((w, h), (1758, 1226));
            assert_eq!(fingerprint(&hd), 0x716a0d03174c22ce);
        }
        for (experimental, expected) in [(false, fast), (true, seam)] {
            let (_, _, pixels, _) = replay.export_rgba_with_compositor(true, false, StitchCompositor::from_flag(experimental));
            assert_eq!(fingerprint(&pixels), expected);
        }
    }

    #[test]
    #[ignore = "interactive desktop, sustained memory and resource trial"]
    fn sustained_capture_trial() {
        use crate::board::{BoardLod, BoardStore};
        use crate::gif_rec::{encode_buffered, GifRecConfig, GifRecPhase, GifRecSession};
        use std::time::{Duration, Instant};
        let board = BoardStore::open_at(std::env::temp_dir().join(format!("ys-test-{}", std::process::id())));
        let started = Instant::now();
        let seconds = std::env::var("YS_TRIAL_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(1800u64);
        let map = make_synthetic_map(3640, 2160);
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::from_raw(1920, 1080, crop_synthetic(&map, 3640, 0, 0, 1920, 1080))
            .unwrap().write_to(&mut png, image::ImageFormat::Png).unwrap();
        for n in 1.. {
            // Desktop pixels are discarded immediately. Only synthetic pixels
            // enter the GIF, panorama and private in-memory board.
            for _ in 0..if n == 1 { 100 } else { 1 } {
                assert_eq!(crate::capture::capture_region_rgba(0, 0, 256, 144).unwrap().len(), 256*144*4);
            }
            {
                let mut gif = GifRecSession::new(0, 0, 320, 180, GifRecConfig::default());
                gif.phase = GifRecPhase::Recording;
                for x in 0..12 {
                    gif.push_raw_frame(crop_synthetic(&map, 3640, x*10, 0, 320, 180), 67, None);
                }
                let data = encode_buffered(320, 180, &mut gif.take_frames(), 10, None).unwrap();
                assert!(data.starts_with(b"GIF"));
                gif.reset_for_rerecord();
                let mut frames = vec![];
                for y in [0, 960] {
                    for x in [0, 920, 1840] {
                        frames.push(AcceptedFrame {gx:x as i32,gy:y as i32,
                            rgba:crop_synthetic(&map,3640,x,y,1800,1200), exclude_rect:None,is_stable:true});
                    }
                }
                let session = StitchSession::from_loaded_recording(replay::LoadedRecording {
                    mode:StitchMode::Pan2d, region_w:1800, region_h:1200, frames
                }).unwrap();
                let (w,h,_,_) = session.export_rgba_with_compositor(false, true, StitchCompositor::HighDetail);
                assert_eq!((w,h),(3640,2160));
                for _ in 0..24 {
                    board.push_image(1920,1080,png.get_ref().clone(),1,false,None,true);
                }
                let id = &board.state_dto(true).items[0].id;
                for lod in [BoardLod::Low,BoardLod::Mid,BoardLod::Full] {
                    assert!(board.read_media_bytes(id,lod,true).is_some());
                }
                board.clear_all(true);
                assert_eq!(board.count(true),0);
            }
            println!("idle {n} {}", started.elapsed().as_secs());
            if started.elapsed().as_secs() >= seconds { break; }
            std::thread::sleep(Duration::from_secs(8));
        }
    }

    fn make_synthetic_map(w: u32, h: u32) -> Vec<u8> {
        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) as usize) * 4;
                let xf = x as f32;
                let yf = y as f32;
                let h_val = ((x.wrapping_mul(2654435761) ^ y.wrapping_mul(2246822519)) >> 24) as u8;
                let wave = ((xf * 0.031 + (yf * 0.017).sin() * 2.5).sin() * 50.0
                    + (yf * 0.027 + (xf * 0.013).cos() * 2.2).cos() * 50.0)
                    as i32;
                let road = if (x % 73 < 4) || (y % 89 < 4) || ((x + y) % 131 < 3) {
                    230
                } else {
                    (110 + wave / 2 + (h_val as i32 / 5)).clamp(20, 210)
                };
                buf[idx] = road as u8;
                buf[idx + 1] = ((road + (x % 57) as i32).clamp(20, 240)) as u8;
                buf[idx + 2] = ((road + (y % 61) as i32).clamp(20, 240)) as u8;
                buf[idx + 3] = 255;
            }
        }
        buf
    }

    fn crop_synthetic(src: &[u8], sw: u32, x0: u32, y0: u32, cw: u32, ch: u32) -> Vec<u8> {
        let mut out = vec![0u8; (cw as usize) * (ch as usize) * 4];
        for y in 0..ch {
            let src_off = (((y0 + y) * sw + x0) as usize) * 4;
            let dst_off = ((y * cw) as usize) * 4;
            out[dst_off..dst_off + (cw as usize) * 4]
                .copy_from_slice(&src[src_off..src_off + (cw as usize) * 4]);
        }
        out
    }

    fn paint_rect(
        frame: &mut [u8],
        w: u32,
        h: u32,
        rx: u32,
        ry: u32,
        rw: u32,
        rh: u32,
        rgb: [u8; 3],
    ) {
        for y in ry..(ry + rh).min(h) {
            for x in rx..(rx + rw).min(w) {
                let idx = ((y * w + x) as usize) * 4;
                frame[idx] = rgb[0];
                frame[idx + 1] = rgb[1];
                frame[idx + 2] = rgb[2];
                frame[idx + 3] = 255;
            }
        }
    }

    /// Stamps realistic fixed map UI onto a viewport frame:
    /// top-left search box (bright white + dark text stripes), right-bottom layer button, bottom copyright bar.
    fn stamp_map_static_ui(frame: &mut [u8], w: u32, h: u32) {
        // Top-left search bar (8, 8, 130, 28)
        paint_rect(frame, w, h, 8, 8, 130, 28, [252, 252, 254]);
        paint_rect(frame, w, h, 18, 18, 80, 6, [40, 48, 60]);
        // Bottom-right floating layer button
        paint_rect(frame, w, h, w - 44, h - 56, 32, 32, [250, 240, 20]);
        // Bottom copyright strip (full width, 16px tall) with realistic dark text glyphs
        paint_rect(frame, w, h, 0, h - 16, w, 16, [248, 15, 220]);
        paint_rect(frame, w, h, 12, h - 10, 96, 4, [30, 30, 35]);
        paint_rect(frame, w, h, w - 110, h - 10, 88, 4, [30, 30, 35]);
    }

    fn stamp_sticky_header(frame: &mut [u8], w: u32, header_h: u32) {
        paint_rect(frame, w, header_h + 1, 0, 0, w, header_h, [245, 247, 250]);
    }

    #[test]
    fn test_scroll_1d_exact_stitch() {
        let full = make_synthetic_map(320, 760);
        let f0 = crop_synthetic(&full, 320, 0, 0, 320, 280);
        let f1 = crop_synthetic(&full, 320, 0, 140, 320, 280);
        let f2 = crop_synthetic(&full, 320, 0, 280, 320, 280);
        let f3 = crop_synthetic(&full, 320, 0, 440, 320, 280);

        let mut sess = StitchSession::new(StitchMode::Scroll1d, 0, 0, 320, 280, f0);
        assert!(sess.process_frame(f1, StitchFrameMeta::default()).unwrap());
        assert!(sess.process_frame(f2, StitchFrameMeta::default()).unwrap());
        assert!(sess.process_frame(f3, StitchFrameMeta::default()).unwrap());

        let (cw, ch, _) = sess.final_rgba();
        assert_eq!(cw, 320);
        assert!((ch as i32 - 720).abs() <= 2, "Expected ~720px height, got {ch}");
    }

    #[test]
    fn test_scroll_1d_with_sticky_header() {
        let full = make_synthetic_map(320, 760);
        let mut f0 = crop_synthetic(&full, 320, 0, 0, 320, 300);
        let mut f1 = crop_synthetic(&full, 320, 0, 120, 320, 300);
        let mut f2 = crop_synthetic(&full, 320, 0, 240, 320, 300);
        stamp_sticky_header(&mut f0, 320, 60);
        stamp_sticky_header(&mut f1, 320, 60);
        stamp_sticky_header(&mut f2, 320, 60);

        let mut sess = StitchSession::new(StitchMode::Scroll1d, 0, 0, 320, 300, f0);
        assert!(sess.process_frame(f1, StitchFrameMeta::default()).unwrap());
        assert!(sess.process_frame(f2, StitchFrameMeta::default()).unwrap());
        assert!(
            sess.sticky_header_h >= 55,
            "sticky header should be detected: {}",
            sess.sticky_header_h
        );
        let (_, ch, _) = sess.final_rgba();
        assert!((ch as i32 - 540).abs() <= 4, "Expected ~540px height, got {ch}");
    }

    #[test]
    fn hd_preserves_transit_then_refreshes_in_place() {
        let full = make_synthetic_map(900, 800);
        let first = crop_synthetic(&full, 900, 120, 120, 360, 280);
        let next = crop_synthetic(&full, 900, 260, 120, 360, 280);
        let mut sess = StitchSession::new(StitchMode::Pan2d, 0, 0, 360, 280, first);
        sess.hd = true;
        let mut meta = StitchFrameMeta {
            live_stability_gate: true,
            mouse_prior: Some((140, 0)),
            is_dragging: true,
            ..Default::default()
        };
        assert!(sess.process_frame(next.clone(), meta.clone()).unwrap());
        assert!(!sess.frames.last().unwrap().is_stable);
        meta.is_dragging = false;
        meta.mouse_prior = None;
        for _ in 0..5 {sess.process_frame(next.clone(),meta.clone()).unwrap();}
        assert_eq!(sess.frames.len(),2);
        assert_eq!((sess.last_gx,sess.last_gy),(140,0));
        assert!(sess.frames.last().unwrap().is_stable);
    }

    #[test]
    fn pan_tracks_turns_rejects_blank_and_recovers() {
        let map = make_synthetic_map(1200,900);
        let frame = |x:u32,y:u32| crop_synthetic(&map,1200,x+50,y+50,360,280);
        for hd in [false,true] {
            let mut session=StitchSession::new(StitchMode::Pan2d,0,0,360,280,frame(0,0));
            session.hd=hd;
            for (x,y) in [(140,0),(280,0),(420,0),(420,105),(420,210),(280,210),(140,210),(140,105)] {
                let meta=StitchFrameMeta{live_stability_gate:true,is_dragging:true,
                    mouse_prior:Some((x-session.last_gx,y-session.last_gy)),..Default::default()};
                assert!(session.process_frame(frame(x as u32,y as u32),meta).unwrap(),"{hd} {x} {y}");
                assert_eq!((session.last_gx,session.last_gy),(x,y));
            }
            let s = session.status();
            let mode = if hd { StitchCompositor::HighDetail } else { StitchCompositor::LegacyPerPixel };
            for crop in [true, false] {
                let (w,h,pixels,_) = session.export_preview(crop, false, mode);
                let expected = if crop { (s.crop_width,s.crop_height) } else { (s.canvas_width,s.canvas_height) };
                assert_eq!((w,h), expected);
                assert_eq!(pixels.len(), (w*h*4) as usize);
            }
            let before=session.preview_version;
            let meta=StitchFrameMeta{live_stability_gate:true,..Default::default()};
            for _ in 0..5 {assert!(!session.process_frame(vec![255;360*280*4],meta.clone()).unwrap());}
            assert_eq!(session.preview_version,before);
            for _ in 0..4 {session.process_frame(frame(200,105),meta.clone()).unwrap();}
            assert_eq!((session.last_gx,session.last_gy),(200,105));
        }
    }

    #[test]
    fn detail_preserves_pixels_at_canvas_edges() {
        let full = make_synthetic_map(1000, 780);
        let expected = crop_synthetic(&full, 1000, 40, 60, 960, 720);
        let sess = StitchSession::new(StitchMode::Pan2d, 0, 0, 1000, 780, full);
        let (pixels, w, h) = sess.detail(1., 1.);
        assert_eq!((w, h), (960, 720));
        assert!(pixels == expected);
    }

    #[test]
    fn hd_pan_tracks_stationary_content_and_parallel_rows_agree() {
        let map=make_synthetic_map(1660,1060);
        let area=|x|crop_synthetic(&map,1660,x,0,1100,980);
        let mut session=StitchSession::new(StitchMode::Pan2d,0,0,1100,980,area(0));
        session.hd=true;
        for x in [110,220,330] {
            assert!(session.process_frame(area(x),StitchFrameMeta::default()).unwrap());
        }
        let a=session.build_export_canvas_pan2d_with_mask::<false>(StitchCompositor::LegacyPerPixel);
        let b=session.build_export_canvas_pan2d_with_mask::<true>(StitchCompositor::LegacyPerPixel);
        assert_eq!((a.0,a.1),(1430,980));
        assert!(a.2==b.2 && a.3==b.3);
        let sharp=session.build_export_canvas_pan2d_with_mask::<false>(StitchCompositor::HighDetail);
        assert_eq!((sharp.0,sharp.1),(a.0,a.1));
        assert!(sharp.3.iter().all(|&v|v==0));
    }

    #[test]
    fn test_pan_2d_map_roam_stitch() {
        let full = make_synthetic_map(900, 800);
        let f0 = crop_synthetic(&full, 900, 120, 120, 360, 280);
        let f1 = crop_synthetic(&full, 900, 260, 120, 360, 280);
        let f2 = crop_synthetic(&full, 900, 260, 230, 360, 280);
        let f3 = crop_synthetic(&full, 900, 120, 230, 360, 280);
        let f4 = crop_synthetic(&full, 900, 40, 150, 360, 280);

        let mut sess = StitchSession::new(StitchMode::Pan2d, 0, 0, 360, 280, f0);
        assert!(sess.process_frame(f1, StitchFrameMeta::default()).unwrap());
        assert!(sess.process_frame(f2, StitchFrameMeta::default()).unwrap());
        assert!(sess.process_frame(f3, StitchFrameMeta::default()).unwrap());
        assert!(sess.process_frame(f4, StitchFrameMeta::default()).unwrap());

        let (cw, ch, _) = sess.final_rgba();
        assert!(
            (cw as i32 - 580).abs() <= 4 && (ch as i32 - 390).abs() <= 4,
            "Expected ~580x390 panorama, got {cw}x{ch}"
        );
        assert!(sess.undo_last_frame());
        assert_eq!(sess.frames.len(), 4);
    }

    /// Ground-truth synthetic stress test verifying Wave 1 P0+P1 fixes:
    /// - Fixed search bar, floating yellow layer button, and magenta copyright bar on EVERY frame;
    /// - A temporary bright-red hover popup appearing ONLY on Frame 2;
    /// - A grey half-loaded tile patch appearing ONLY on Frame 3;
    /// - Loop trajectory covering the interior with >= 3 overlapping frames.
    /// Verifies: 0% magenta copyright / yellow button / red hover popup contamination in exported panorama!
    #[test]
    fn test_pan_2d_eliminates_static_ui_hover_popup_and_half_loaded_tiles() {
        let full = make_synthetic_map(920, 780);
        let rw = 360u32;
        let rh = 280u32;

        // Loop trajectory around the map center with generous overlap + mouse soft priors
        let coords: &[(u32, u32)] = &[
            (120, 120),
            (220, 120),
            (320, 120),
            (320, 210),
            (220, 210),
            (120, 210),
            (170, 165),
        ];

        let mut frames: Vec<Vec<u8>> = coords
            .iter()
            .map(|&(x, y)| {
                let mut f = crop_synthetic(&full, 920, x, y, rw, rh);
                stamp_map_static_ui(&mut f, rw, rh);
                f
            })
            .collect();

        // Inject a temporary hover popup (bright red [255, 20, 20]) on Frame 2 only
        paint_rect(&mut frames[2], rw, rh, 80, 60, 110, 85, [255, 20, 20]);
        // Inject an unloaded grey tile ([220, 220, 220]) on Frame 3 only
        paint_rect(&mut frames[3], rw, rh, 140, 90, 80, 80, [220, 220, 220]);

        let mut sess = StitchSession::new(StitchMode::Pan2d, 0, 0, rw, rh, frames[0].clone());
        for i in 1..frames.len() {
            let prior_dx = coords[i].0 as i32 - coords[i - 1].0 as i32;
            let prior_dy = coords[i].1 as i32 - coords[i - 1].1 as i32;
            // Deliberately add slight +/-6px mouse noise to verify soft-prior refinement
            let meta = StitchFrameMeta {
                mouse_prior: Some((prior_dx + 5, prior_dy - 4)),
                ..Default::default()
            };
            assert!(
                sess.process_frame(frames[i].clone(), meta).unwrap(),
                "Frame {i} should match cleanly with static UI + noise"
            );
        }

        let (cw, ch, out_rgba) = sess.final_rgba();
        assert!(cw >= 500 && ch >= 330, "Unexpected exported size: {cw}x{ch}");

        // Scan entire exported panorama for any leaked magenta copyright bar ([248,15,220]),
        // yellow layer button ([250,240,20]), or temporary red hover popup ([255,20,20])!
        let mut leaked_ui_px = 0usize;
        let mut leaked_hover_px = 0usize;
        for px in out_rgba.chunks_exact(4) {
            let is_magenta =
                (px[0] as i32 - 248).abs() <= 8 && px[1] <= 25 && (px[2] as i32 - 220).abs() <= 8;
            let is_yellow =
                (px[0] as i32 - 250).abs() <= 8 && (px[1] as i32 - 240).abs() <= 8 && px[2] <= 30;
            let is_red_hover = (px[0] as i32 - 255).abs() <= 8 && px[1] <= 30 && px[2] <= 30;
            if is_magenta || is_yellow {
                leaked_ui_px += 1;
            }
            if is_red_hover {
                leaked_hover_px += 1;
            }
        }

        assert_eq!(
            leaked_ui_px, 0,
            "Static UI (copyright/button) leaked {leaked_ui_px} pixels into exported panorama!"
        );
        assert_eq!(
            leaked_hover_px, 0,
            "Temporary hover popup leaked {leaked_hover_px} pixels into exported panorama!"
        );

        // Also check the grey half-loaded tile patch ([220,220,220]) injected at Frame 3 (320+140..320+220, 210+90..210+170)
        let mut leaked_grey_tile = 0usize;
        for px in out_rgba.chunks_exact(4) {
            if px[0] == 220 && px[1] == 220 && px[2] == 220 {
                leaked_grey_tile += 1;
            }
        }
        assert!(
            leaked_grey_tile < 16,
            "Half-loaded grey tile leaked {leaked_grey_tile} pixels into exported panorama!"
        );
    }

    /// Verifies Stop-and-Shoot live stability gating: mid-drag small moves wait for settle,
    /// while a continuous large drag (>38% viewport) still commits a transit safety-net frame.
    #[test]
    fn test_pan_2d_live_stability_gate_and_transit_safety_net() {
        let full = make_synthetic_map(900, 600);
        let rw = 320u32;
        let rh = 240u32;
        let f0 = crop_synthetic(&full, 900, 100, 100, rw, rh);
        let f_mid = crop_synthetic(&full, 900, 160, 100, rw, rh); // +60px (<38% of 320)
        let f_big = crop_synthetic(&full, 900, 240, 100, rw, rh); // +140px (>38% of 320)

        let mut sess = StitchSession::new(StitchMode::Pan2d, 0, 0, rw, rh, f0);
        // 1. Mid-drag small step should defer until user settles
        let m_mid = StitchFrameMeta {
            mouse_prior: Some((60, 0)),
            is_dragging: true,
            live_stability_gate: true,
            ..Default::default()
        };
        assert!(!sess.process_frame(f_mid.clone(), m_mid).unwrap());
        assert_eq!(sess.frames.len(), 1);

        // 2. Once user releases and stays still for 2 ticks, clean settled keyframe commits!
        let m_settle = StitchFrameMeta {
            mouse_prior: Some((60, 0)),
            is_dragging: false,
            live_stability_gate: true,
            ..Default::default()
        };
        assert!(!sess.process_frame(f_mid.clone(), m_settle).unwrap()); // tick 1 (settle wait)
        assert!(sess.process_frame(f_mid, m_settle).unwrap()); // tick 2 (settled!)
        assert_eq!(sess.frames.len(), 2);
        assert!(sess.frames[1].is_stable);

        // 3. Large continuous drag >38% viewport triggers safety-net transit frame even while dragging
        let m_big = StitchFrameMeta {
            mouse_prior: Some((140, 0)),
            is_dragging: true,
            live_stability_gate: true,
            ..Default::default()
        };
        assert!(sess.process_frame(f_big.clone(), m_big).unwrap());
        assert_eq!(sess.frames.len(), 3);
        assert!(!sess.frames[2].is_stable);
        let settled=StitchFrameMeta{live_stability_gate:true,..Default::default()};
        for _ in 0..6 {sess.process_frame(f_big.clone(),settled.clone()).unwrap();}
        assert_eq!(sess.frames.len(),3);
        assert!(sess.frames[2].is_stable);
        assert!(sess.undo_last_frame());
        assert_eq!(sess.frames.len(),2);
    }

    /// Verifies that a zoom/scale change is cleanly rejected instead of causing a catastrophic false jump.
    #[test]
    fn test_pan_2d_rejects_zoom_scale_change() {
        let full = make_synthetic_map(800, 600);
        let rw = 320u32;
        let rh = 240u32;
        let f0 = crop_synthetic(&full, 800, 160, 120, rw, rh);

        // Simulate a 1.5x zoom-in around the same center
        let zoomed_src = crop_synthetic(&full, 800, 210, 160, 214, 160);
        let img = ImageBuffer::<Rgba<u8>, _>::from_raw(214, 160, zoomed_src).unwrap();
        let zoomed_frame = image::DynamicImage::ImageRgba8(img)
            .resize_exact(rw, rh, FilterType::Triangle)
            .to_rgba8()
            .into_raw();

        let mut sess = StitchSession::new(StitchMode::Pan2d, 0, 0, rw, rh, f0);
        let accepted = sess
            .process_frame(zoomed_frame, StitchFrameMeta::default())
            .unwrap();
        assert!(!accepted, "Zoomed/scaled frame must be rejected instead of false-matching");
        assert_eq!(sess.frames.len(), 1);
    }

    /// Regression test for the outer-border moth-eaten dark holes artifact:
    /// Constructs a map with a huge uniform flat green park along the entire top/right edge +
    /// real fixed search bar & copyright bar, drags horizontally across it, and verifies:
    /// 1) 0 leaked static UI pixels;
    /// 2) 0 moth-eaten dark `#0F172A` holes punched into the flat green park outer border!
    #[test]
    fn test_pan_2d_flat_green_park_edge_no_moth_eaten_holes() {
        let mut full = make_synthetic_map(960, 500);
        // Paint a huge uniform flat green park across the top 90px of the entire world
        paint_rect(&mut full, 960, 500, 0, 0, 960, 120, [168, 232, 146]);

        let rw = 360u32;
        let rh = 280u32;
        let coords: &[(u32, u32)] = &[
            (40, 20),
            (150, 20),
            (260, 20),
            (370, 20),
            (480, 20),
        ];

        let frames: Vec<Vec<u8>> = coords
            .iter()
            .map(|&(x, y)| {
                let mut f = crop_synthetic(&full, 960, x, y, rw, rh);
                // Put realistic copyright bar with text at bottom (real static UI), keep top park clean
                paint_rect(&mut f, rw, rh, 0, rh - 16, rw, 16, [248, 15, 220]);
                paint_rect(&mut f, rw, rh, 20, rh - 10, 90, 4, [30, 30, 35]);
                paint_rect(&mut f, rw, rh, rw - 110, rh - 10, 80, 4, [30, 30, 35]);
                f
            })
            .collect();

        let mut sess = StitchSession::new(StitchMode::Pan2d, 0, 0, rw, rh, frames[0].clone());
        for i in 1..frames.len() {
            let meta = StitchFrameMeta {
                mouse_prior: Some((110, 0)),
                ..Default::default()
            };
            assert!(sess.process_frame(frames[i].clone(), meta).unwrap());
        }

        let (cw, ch, out_rgba) = sess.final_rgba();
        let mut leaked_ui = 0usize;
        let mut dark_holes_in_park = 0usize;
        for y in 0..ch {
            for x in 0..cw {
                let idx = ((y * cw + x) as usize) * 4;
                let (r, g, b) = (out_rgba[idx], out_rgba[idx + 1], out_rgba[idx + 2]);
                if (r as i32 - 248).abs() <= 8 && g <= 25 && (b as i32 - 220).abs() <= 8 {
                    leaked_ui += 1;
                }
                if y < 90 && r == 15 && g == 23 && b == 42 {
                    dark_holes_in_park += 1;
                }
            }
        }
        assert_eq!(leaked_ui, 0, "Copyright bar leaked {leaked_ui} pixels!");
        assert_eq!(
            dark_holes_in_park, 0,
            "Flat green park outer edge had {dark_holes_in_park} moth-eaten dark holes!"
        );
    }

    /// Quantitative A/B Benchmark for v2.3.0:
    /// Evaluates Legacy Per-Pixel Consensus vs Experimental Block-MRF + Micro-Align + Gain-Comp + DP Seam
    /// under realistic map distortions: dynamic ±6px drifting POI labels, ±1px jitter, +5/-4 tone shift,
    /// fixed UI, single-frame hover popup, and half-loaded grey tile.
    /// Measures PSNR (dB), seam-crossing-text count, UI leakage, and export latency.
    #[test]
    fn test_v23_ab_benchmark_psnr_and_seam_crossing_text() {
        let world_w = 920u32;
        let world_h = 720u32;
        let mut base_map = vec![0u8; (world_w as usize) * (world_h as usize) * 4];
        // Realistic light city map with green parks and crisp roads
        for y in 0..world_h {
            for x in 0..world_w {
                let o = ((y * world_w + x) as usize) * 4;
                let is_road = (x % 140 < 6) || (y % 130 < 6);
                let is_park = x > 560 && y < 380;
                if is_road {
                    base_map[o] = 250;
                    base_map[o + 1] = 248;
                    base_map[o + 2] = 242;
                } else if is_park {
                    base_map[o] = 172;
                    base_map[o + 1] = 232;
                    base_map[o + 2] = 148;
                } else {
                    base_map[o] = 234;
                    base_map[o + 1] = 238;
                    base_map[o + 2] = 244;
                }
                base_map[o + 3] = 255;
            }
        }

        // Ground-truth POI text label boxes (world x, y, w, h)
        let label_boxes: &[(u32, u32, u32, u32)] = &[
            (180, 170, 76, 14),
            (320, 175, 82, 14),
            (460, 180, 78, 14),
            (210, 290, 84, 14),
            (360, 295, 76, 14),
            (500, 300, 80, 14),
            (195, 420, 80, 14),
            (345, 415, 82, 14),
            (490, 425, 76, 14),
        ];

        let draw_labels = |buf: &mut [u8], w: u32, h: u32, shift_x: i32| {
            for &(lx, ly, lw, lh) in label_boxes {
                let x0 = (lx as i32 + shift_x).max(0) as u32;
                // Simulated high-contrast dark text glyphs spaced every 6px
                let mut gx = x0;
                while gx + 4 < (x0 + lw).min(w) {
                    paint_rect(buf, w, h, gx, ly + 2, 4, lh - 4, [30, 38, 52]);
                    gx += 6;
                }
            }
        };

        let mut gt_world = base_map.clone();
        draw_labels(&mut gt_world, world_w, world_h, 0);

        let rw = 360u32;
        let rh = 280u32;
        let coords: &[(u32, u32)] = &[
            (100, 110),
            (230, 110),
            (360, 110),
            (360, 240),
            (230, 240),
            (100, 240),
            (230, 175), // Center pass giving >= 3-frame coverage over interior
        ];

        let mut accepted_frames = Vec::new();
        for (i, &(cx, cy)) in coords.iter().enumerate() {
            // Simulate dynamic POI label drift (±5px on odd frames)
            let mut world_i = base_map.clone();
            let label_shift = if i % 2 == 1 { 5 } else { 0 };
            draw_labels(&mut world_i, world_w, world_h, label_shift);

            // Simulate ±1px integer registration jitter on frames 1 & 4
            let jx = if i == 1 { 1i32 } else if i == 4 { -1i32 } else { 0 };
            let jy = if i == 3 { 1i32 } else { 0 };
            let crop_x = (cx as i32 + jx).max(0) as u32;
            let crop_y = (cy as i32 + jy).max(0) as u32;
            let mut f = crop_synthetic(&world_i, world_w, crop_x, crop_y, rw, rh);

            // Simulate subtle brightness/tone shift across frames (+5 on frame 2, -4 on frame 3)
            let tone_delta: i32 = match i {
                2 => 5,
                3 => -4,
                4 => 4,
                _ => 0,
            };
            if tone_delta != 0 {
                for px in f.chunks_exact_mut(4) {
                    px[0] = (px[0] as i32 + tone_delta).clamp(0, 255) as u8;
                    px[1] = (px[1] as i32 + tone_delta).clamp(0, 255) as u8;
                    px[2] = (px[2] as i32 + tone_delta).clamp(0, 255) as u8;
                }
            }

            // Stamp fixed static UI on every frame (copyright bar at bottom + search bar at top-left)
            stamp_map_static_ui(&mut f, rw, rh);
            // Single-frame hover popup on frame 1 (world x=330..410, y=230..290 -> covered by >=4 frames!)
            if i == 1 {
                paint_rect(&mut f, rw, rh, 100, 120, 80, 60, [255, 20, 20]);
            }
            // Half-loaded grey tile on frame 3 (world x=440..512, y=310..382 -> covered by >=3 frames!)
            if i == 3 {
                paint_rect(&mut f, rw, rh, 80, 70, 72, 72, [220, 220, 220]);
            }

            accepted_frames.push(AcceptedFrame {
                gx: cx as i32 - coords[0].0 as i32,
                gy: cy as i32 - coords[0].1 as i32,
                rgba: f,
                exclude_rect: None,
                is_stable: true,
            });
        }

        let sess = StitchSession::from_loaded_recording(replay::LoadedRecording {
            mode: StitchMode::Pan2d,
            region_w: rw,
            region_h: rh,
            frames: accepted_frames,
        })
        .expect("reconstruct session");

        let t_leg = std::time::Instant::now();
        let (lw, lh, l_rgba, l_inv, l_own) =
            sess.build_export_canvas_pan2d_with_mask::<true>(StitchCompositor::LegacyPerPixel);
        let leg_ms = t_leg.elapsed().as_millis();

        let t_exp = std::time::Instant::now();
        let (ew, eh, e_rgba, e_inv, e_own) =
            sess.build_export_canvas_pan2d_with_mask::<true>(StitchCompositor::HighDetail);
        let exp_ms = t_exp.elapsed().as_millis();

        // Measure seam-crossing-text boxes & UI leakage for both compositors
        let count_crossed_labels = |w: u32, h: u32, own: &[u16]| -> usize {
            let mut crossed = 0usize;
            for &(lx, ly, b_w, b_h) in label_boxes {
                let rx0 = lx.saturating_sub(coords[0].0) as usize;
                let ry0 = ly.saturating_sub(coords[0].1) as usize;
                if rx0 + (b_w as usize) >= w as usize || ry0 + (b_h as usize) >= h as usize {
                    continue;
                }
                let mut first_f: Option<u16> = None;
                let mut split = false;
                'lbl: for y in ry0..(ry0 + b_h as usize) {
                    for x in rx0..(rx0 + b_w as usize) {
                        let o = own[y * (w as usize) + x];
                        if o == u16::MAX {
                            continue;
                        }
                        if let Some(ff) = first_f {
                            if o != ff {
                                split = true;
                                break 'lbl;
                            }
                        } else {
                            first_f = Some(o);
                        }
                    }
                }
                if split {
                    crossed += 1;
                }
            }
            crossed
        };

        let compute_psnr = |w: u32, h: u32, rgba: &[u8], inv: &[u8]| -> f64 {
            let mut mse = 0f64;
            let mut cnt = 0usize;
            for y in 0..(h as usize) {
                let wy = coords[0].1 as usize + y;
                if wy >= world_h as usize { continue; }
                for x in 0..(w as usize) {
                    let wx = coords[0].0 as usize + x;
                    if wx >= world_w as usize { continue; }
                    if inv[y * (w as usize) + x] != 0 { continue; }
                    let o1 = (y * (w as usize) + x) * 4;
                    let o2 = (wy * (world_w as usize) + wx) * 4;
                    for c in 0..3 {
                        let d = rgba[o1 + c] as f64 - gt_world[o2 + c] as f64;
                        mse += d * d;
                    }
                    cnt += 3;
                }
            }
            if cnt == 0 || mse <= 1e-6 {
                99.0
            } else {
                10.0 * ((255.0 * 255.0) / (mse / cnt as f64)).log10()
            }
        };

        let count_leaks = |rgba: &[u8]| -> (usize, usize) {
            let (mut ui, mut hover) = (0usize, 0usize);
            for px in rgba.chunks_exact(4) {
                if (px[0] as i32 - 248).abs() <= 8 && px[1] <= 25 && (px[2] as i32 - 220).abs() <= 8 {
                    ui += 1;
                }
                if (px[0] as i32 - 255).abs() <= 8 && px[1] <= 30 && px[2] <= 30 {
                    hover += 1;
                }
            }
            (ui, hover)
        };

        let leg_crossed = count_crossed_labels(lw, lh, &l_own);
        let exp_crossed = count_crossed_labels(ew, eh, &e_own);
        let leg_psnr = compute_psnr(lw, lh, &l_rgba, &l_inv);
        let exp_psnr = compute_psnr(ew, eh, &e_rgba, &e_inv);
        let (leg_ui, leg_hover) = count_leaks(&l_rgba);
        let (exp_ui, exp_hover) = count_leaks(&e_rgba);

        println!(
            "Panorama detail benchmark:\n  LegacyPerPixel       : {}x{} PSNR={:.2}dB | seam_crossed_labels={}/{} | ui_leak={} hover_leak={} | {}ms\n  HighDetail           : {}x{} PSNR={:.2}dB | seam_crossed_labels={}/{} | ui_leak={} hover_leak={} | {}ms",
            lw, lh, leg_psnr, leg_crossed, label_boxes.len(), leg_ui, leg_hover, leg_ms,
            ew, eh, exp_psnr, exp_crossed, label_boxes.len(), exp_ui, exp_hover, exp_ms
        );

        assert_eq!(exp_ui, 0, "Static UI leaked");
        assert_eq!(exp_hover, 0, "Hover popup leaked");
        assert!(exp_crossed * 2 < leg_crossed, "Too many split labels: {exp_crossed}");
        assert!(exp_psnr >= leg_psnr, "HD degraded the reference: {exp_psnr:.2}dB");
    }

    #[test]
    fn test_v23_recording_roundtrip_replay() {
        let full = make_synthetic_map(600, 480);
        let f0 = crop_synthetic(&full, 600, 40, 40, 240, 200);
        let f1 = crop_synthetic(&full, 600, 140, 40, 240, 200);
        let mut sess = StitchSession::new(StitchMode::Pan2d, 0, 0, 240, 200, f0);
        assert!(sess.process_frame(f1, StitchFrameMeta::default()).unwrap());

        let tmp = std::env::temp_dir().join(format!(
            "yeahshot_replay_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis()
        ));
        let saved = sess.save_recording_and_ab_compare(&tmp, true).unwrap();
        assert!(std::path::Path::new(&saved).join("manifest.json").exists());
        assert!(std::path::Path::new(&saved).join("out_legacy.png").exists());
        assert!(std::path::Path::new(&saved).join("out_experimental_seam.png").exists());
        assert!(std::path::Path::new(&saved).join("ab_report.txt").exists());

        let loaded = replay::load_recording(&tmp).unwrap();
        assert_eq!(loaded.frames.len(), 2);
        let replayed = StitchSession::from_loaded_recording(loaded).unwrap();
        let (w1, h1, b1, _) = sess.export_rgba_with_compositor(true, false, StitchCompositor::ExperimentalBlockSeam);
        let (w2, h2, b2, _) = replayed.export_rgba_with_compositor(true, false, StitchCompositor::ExperimentalBlockSeam);
        assert_eq!((w1, h1), (w2, h2));
        assert_eq!(b1, b2, "Replayed recording must produce bit-identical export!");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Comprehensive 1D Scroll regression test verifying all v2.3.1 fixes:
    /// - Fast scrollbar drags (62% viewport jump per frame);
    /// - Right-edge 17px browser scrollbar (static rail + ▲/▼ arrows + thumb moving DOWN while page scrolls UP);
    /// - Right-side floating "下载/回到顶部" magenta widget repeated on every frame;
    /// - Bottom-edge 2px blue artifact line on every frame (testing row_prio interior overwrite);
    /// - Verifies: 0 leaked floating buttons, right scrollbar trimmed cleanly, 0 bottom-edge blue lines in interior!
    #[test]
    fn test_scroll_1d_eliminates_floating_buttons_trims_scrollbar_and_handles_fast_drag() {
        let full = make_synthetic_map(400, 1200);
        let rw = 400u32;
        let rh = 320u32;
        // Fast scrollbar drag jumps (~180px = 56% of viewport per frame!)
        let ys: &[u32] = &[0, 170, 350, 540, 720];

        let frames: Vec<Vec<u8>> = ys
            .iter()
            .enumerate()
            .map(|(i, &y0)| {
                let mut f = crop_synthetic(&full, 400, 0, y0, rw, rh);
                // Sticky top header (48px)
                paint_rect(&mut f, rw, rh, 0, 0, rw - 17, 48, [248, 250, 252]);
                // Right-side floating widget (bright magenta [248, 15, 220] with dark icon inside)
                paint_rect(&mut f, rw, rh, rw - 54, rh - 108, 28, 60, [248, 15, 220]);
                paint_rect(&mut f, rw, rh, rw - 46, rh - 92, 12, 24, [35, 40, 50]);
                // Right-edge 17px browser scrollbar: light grey rail + top/bottom arrows + dark thumb moving DOWN!
                paint_rect(&mut f, rw, rh, rw - 17, 0, 17, rh, [240, 240, 242]);
                paint_rect(&mut f, rw, rh, rw - 17, 0, 1, rh, [210, 212, 216]); // track divider
                paint_rect(&mut f, rw, rh, rw - 14, 4, 11, 11, [120, 122, 128]); // top ▲ arrow
                paint_rect(&mut f, rw, rh, rw - 14, rh - 15, 11, 11, [120, 122, 128]); // bottom ▼ arrow
                let thumb_y = 24 + (i as u32) * 44; // thumb moves DOWN while page scrolls UP!
                paint_rect(&mut f, rw, rh, rw - 14, thumb_y, 11, 56, [145, 148, 155]);
                // Simulated 2px blue artifact on very bottom edge of each frame (should be overwritten by row_prio!)
                paint_rect(&mut f, rw, rh, 0, rh - 2, rw - 17, 2, [56, 189, 248]);
                f
            })
            .collect();

        let mut sess = StitchSession::new(StitchMode::Scroll1d, 0, 0, rw, rh, frames[0].clone());
        for i in 1..frames.len() {
            assert!(
                sess.process_frame(frames[i].clone(), StitchFrameMeta::default()).unwrap(),
                "Fast scrollbar drag frame {i} (dy ~180px) must register cleanly!"
            );
        }

        let (ow, oh, out_rgba, metrics) = sess.export_rgba(false, false);
        println!(
            "V2.3.1 SCROLL1D BENCHMARK: raw={}x{} -> out={}x{} (trimmed_right={}px) | elapsed={}ms",
            metrics.raw_w,
            metrics.raw_h,
            ow,
            oh,
            rw.saturating_sub(ow),
            metrics.elapsed_ms
        );

        // 1. Exact stitched height (~720 + 320 = 1040px)
        assert!(
            (oh as i32 - 1040).abs() <= 4,
            "Expected ~1040px stitched height, got {oh}"
        );
        // 2. Right-edge 17px scrollbar MUST be detected and trimmed!
        assert!(
            rw - ow >= 15 && rw - ow <= 26,
            "Expected right scrollbar (~17px) to be trimmed, got trimmed={}px (out_w={ow})",
            rw - ow
        );
        // 3. Zero leaked floating magenta button pixels & zero interior blue bottom-edge lines!
        let mut leaked_floating = 0usize;
        let mut leaked_blue_line = 0usize;
        for y in 0..oh {
            for x in 0..ow {
                let o = ((y * ow + x) as usize) * 4;
                let (r, g, b) = (out_rgba[o], out_rgba[o + 1], out_rgba[o + 2]);
                if (r as i32 - 248).abs() <= 8 && g <= 25 && (b as i32 - 220).abs() <= 8 {
                    leaked_floating += 1;
                }
                if y < oh - 4 && (r as i32 - 56).abs() <= 6 && (g as i32 - 189).abs() <= 6 && (b as i32 - 248).abs() <= 6 {
                    leaked_blue_line += 1;
                }
            }
        }
        assert_eq!(leaked_floating, 0, "Floating widget leaked {leaked_floating} pixels!");
        assert_eq!(
            leaked_blue_line, 0,
            "Bottom-edge blue seam line leaked {leaked_blue_line} pixels into interior!"
        );
    }

    /// Exact Baidu-style 1D Scroll regression test:
    /// - Left column: crisp colored text lines & dark thumbnail cards surrounded by pure white `#FFFFFF` margins;
    /// - Right column ("百度热搜"): scrolls normally for Frames 0 -> 1 -> 2, then FREEZES (`position: sticky`)
    ///   for Frames 2 -> 3 -> 4 -> 5!
    /// - Bottom-right: permanently fixed magenta floating widget on EVERY frame!
    /// Verifies:
    /// 1. Right-column Hot Search IS preserved at its natural top position (NOT erased!);
    /// 2. Right-column Hot Search does NOT repeat in the lower frozen half of the page;
    /// 3. Permanently fixed floating widget has 0 leaked pixels;
    /// 4. Pure white margin next to text & dark thumbnails has 0 colored streaks / black wedges!
    #[test]
    fn test_scroll_1d_preserves_sticky_after_scroll_sidebar_and_no_white_margin_streaks() {
        let doc_w = 520u32;
        let doc_h = 1200u32;
        let rw = 520u32;
        let rh = 340u32;

        // Build pure white `#FFFFFF` page with unique left-column colored text + dark thumbnail cards
        let mut doc = vec![255u8; (doc_w as usize) * (doc_h as usize) * 4];
        let mut y = 64u32;
        let mut row_i = 0u32;
        while y + 40 < doc_h {
            // Unique dark thumbnail card on left (x = 40..96) with varying aspect/pattern
            if row_i % 3 != 1 {
                let th_w = 38 + (row_i * 7) % 18;
                paint_rect(&mut doc, doc_w, doc_h, 40, y, th_w, 34, [20, 24, 32]);
            }
            // Unique red/blue simulated text bars (x = 104..220) with pure white margin at x = 0..38 & x = 224..280!
            let col = if row_i % 2 == 0 { [210, 35, 45] } else { [36, 98, 225] };
            let title_end = 152 + (row_i * 19) % 68;
            let body_end = 148 + (row_i * 23) % 72;
            let mut gx = 104u32;
            while gx + 6 < title_end {
                paint_rect(&mut doc, doc_w, doc_h, gx, y + 6, 4, 10, col);
                gx += 7 + ((row_i + gx) % 3);
            }
            let mut bx = 104u32;
            while bx + 6 < body_end {
                paint_rect(&mut doc, doc_w, doc_h, bx, y + 22, 4, 8, [45, 50, 60]);
                bx += 8;
            }
            y += 54 + (row_i % 3) * 8;
            row_i += 1;
        }

        // Scroll positions for 6 frames (dy = 130px per frame)
        let ys: &[u32] = &[0, 130, 260, 390, 520, 650];
        let mut frames = Vec::new();
        for (fi, &y0) in ys.iter().enumerate() {
            let mut f = crop_synthetic(&doc, doc_w, 0, y0, rw, rh);
            // Sticky top search header (44px)
            paint_rect(&mut f, rw, rh, 0, 0, rw, 44, [250, 251, 253]);
            paint_rect(&mut f, rw, rh, 40, 14, 180, 16, [55, 115, 245]);

            // Right-column "百度热搜" (greenish-orange text rows at x = 300..430):
            // Scrolls with page on frames 0 & 1 (doc_y = 90..260), then FREEZES at screen_y = 60..230 on frames 2..5!
            let sidebar_screen_y: i32 = if fi <= 1 {
                190 - (y0 as i32) // frame 0 -> 190, frame 1 -> 60 (scrolled by exact dy=130!)
            } else {
                60 // frozen via position: sticky on frames 2, 3, 4, 5!
            };
            for item in 0..5i32 {
                let sy = sidebar_screen_y + item * 24;
                if sy >= 48 && sy + 10 < rh as i32 {
                    let mut gx = 308u32;
                    while gx + 6 < 424 {
                        paint_rect(&mut f, rw, rh, gx, sy as u32, 4, 10, [18, 160, 95]);
                        gx += 8;
                    }
                }
            }

            // Permanently fixed magenta floating widget at bottom-right (x = 460..492, y = 230..290)
            paint_rect(&mut f, rw, rh, 460, 230, 32, 60, [248, 15, 220]);
            paint_rect(&mut f, rw, rh, 468, 244, 16, 26, [30, 35, 45]);

            frames.push(f);
        }

        let mut sess = StitchSession::new(StitchMode::Scroll1d, 0, 0, rw, rh, frames[0].clone());
        for i in 1..frames.len() {
            assert!(
                sess.process_frame(frames[i].clone(), StitchFrameMeta::default()).unwrap(),
                "Frame {i} must match cleanly"
            );
        }

        let (ow, oh, out_rgba, _) = sess.export_rgba(false, false);

        // 1. Check right-column "百度热搜" green text IS preserved at its natural top position (y = 180..320)
        let mut hot_top_px = 0usize;
        let mut hot_lower_repeat_px = 0usize;
        let mut leaked_floating_px = 0usize;
        let mut white_margin_streak_px = 0usize;

        for py in 0..oh {
            for px in 0..ow {
                let o = ((py * ow + px) as usize) * 4;
                let (r, g, b) = (out_rgba[o], out_rgba[o + 1], out_rgba[o + 2]);

                let is_hot_green =
                    (r as i32 - 18).abs() <= 10 && (g as i32 - 160).abs() <= 10 && (b as i32 - 95).abs() <= 10;
                if is_hot_green && px >= 300 && px <= 430 {
                    if py >= 180 && py <= 320 {
                        hot_top_px += 1;
                    } else if py >= 400 {
                        hot_lower_repeat_px += 1;
                    }
                }

                if (r as i32 - 248).abs() <= 8 && g <= 25 && (b as i32 - 220).abs() <= 8 {
                    leaked_floating_px += 1;
                }

                // Pure white margins (x = 4..32 on left, x = 230..280 between columns) MUST stay pure white (0 streaks/wedges!)
                if py >= 56 && py < oh - 16 && ((px >= 4 && px <= 32) || (px >= 232 && px <= 280)) {
                    if r < 248 || g < 248 || b < 248 {
                        white_margin_streak_px += 1;
                    }
                }
            }
        }

        assert!(
            hot_top_px >= 1200,
            "Right-column Hot Search must be preserved at top natural position, got only {hot_top_px}px!"
        );
        assert_eq!(
            hot_lower_repeat_px, 0,
            "Frozen sticky right-column Hot Search repeated {hot_lower_repeat_px}px in lower half!"
        );
        assert_eq!(
            leaked_floating_px, 0,
            "Permanently fixed floating widget leaked {leaked_floating_px}px!"
        );
        assert_eq!(
            white_margin_streak_px, 0,
            "White page margin had {white_margin_streak_px} streak/wedge pixels!"
        );
    }

    #[test]
    fn test_pan_2d_flat_lake_with_roads_has_zero_false_black_holes() {
        // Simulates a Chao Lake map: huge uniform light-grey land (#F7F8FA) + uniform blue lake (#87D3F5)
        // + non-periodic curved highways/parks/POIs + a fixed dark search bar & white copyright bar on ALL frames.
        let (fw, fh) = (920u32, 680u32);
        let mut full = vec![0u8; (fw * fh * 4) as usize];
        for y in 0..fh {
            for x in 0..fw {
                let i = ((y * fw + x) * 4) as usize;
                let dx = x as f32 - 460.0;
                let dy = y as f32 - 340.0;
                let wobble = ((x as f32 * 0.017).sin() * 28.0) + ((y as f32 * 0.023).cos() * 22.0);
                let in_lake = (dx * dx) / (190.0 * 190.0) + ((dy + wobble) * (dy + wobble)) / (135.0 * 135.0) <= 1.0;
                // Non-periodic curved highways & diagonal arterials so every viewport crop has unique landmarks
                let h1 = (y as f32 - (110.0 + 42.0 * (x as f32 * 0.009).sin())).abs() < 4.5;
                let h2 = (y as f32 - (540.0 + 38.0 * (x as f32 * 0.011 + 1.2).cos())).abs() < 4.5;
                let v1 = (x as f32 - (155.0 + 35.0 * (y as f32 * 0.013).sin())).abs() < 4.5;
                let v2 = (x as f32 - (745.0 + 30.0 * (y as f32 * 0.015 + 0.8).cos())).abs() < 4.5;
                let diag = ((x as f32 * 0.62 - y as f32 + 170.0).abs() < 3.5)
                    || ((x as f32 * 0.45 + y as f32 - 690.0).abs() < 3.5);
                let col = if in_lake {
                    [135u8, 211, 245]
                } else if h1 || h2 || v1 || v2 {
                    [245, 165, 95]
                } else if diag {
                    [232, 198, 120]
                } else {
                    [247, 248, 250]
                };
                full[i] = col[0];
                full[i + 1] = col[1];
                full[i + 2] = col[2];
                full[i + 3] = 255;
            }
        }
        // Scatter distinct green parks and blue/red POI dots around the land so registration is unambiguous
        let landmarks: &[(u32, u32, u32, u32, [u8; 3])] = &[
            (95, 75, 42, 28, [168, 224, 155]),
            (270, 90, 54, 34, [158, 218, 148]),
            (580, 72, 46, 30, [175, 228, 162]),
            (790, 125, 48, 36, [162, 220, 150]),
            (110, 480, 50, 32, [168, 224, 155]),
            (690, 520, 56, 34, [156, 216, 146]),
            (215, 230, 18, 18, [72, 132, 225]),
            (705, 290, 22, 16, [215, 92, 86]),
            (310, 565, 20, 18, [72, 132, 225]),
            (545, 575, 24, 16, [215, 92, 86]),
        ];
        for &(lx, ly, lw, lh, col) in landmarks {
            paint_rect(&mut full, fw, fh, lx, ly, lw, lh, col);
        }

        let (rw, rh) = (400u32, 300u32);
        let coords: &[(u32, u32)] = &[
            (60, 40),
            (190, 40),
            (320, 40),
            (450, 40),
            (450, 180),
            (320, 180),
            (190, 180),
            (60, 180),
        ];

        let stamp_ui = |f: &mut [u8]| {
            // Dark top-left search box
            paint_rect(f, rw, rh, 12, 12, 96, 24, [24, 34, 56]);
            paint_rect(f, rw, rh, 22, 20, 58, 6, [235, 240, 248]);
            // Subtle pure-white bottom copyright bar (#FFFFFF sitting right on #F7F8FA land!)
            paint_rect(f, rw, rh, 0, rh - 16, rw, 16, [255, 255, 255]);
            paint_rect(f, rw, rh, 14, rh - 10, 84, 4, [70, 75, 85]);
        };

        let mut f0 = crop_synthetic(&full, fw, coords[0].0, coords[0].1, rw, rh);
        stamp_ui(&mut f0);
        let mut sess = StitchSession::new(StitchMode::Pan2d, 0, 0, rw, rh, f0);
        for i in 1..coords.len() {
            let mut f = crop_synthetic(&full, fw, coords[i].0, coords[i].1, rw, rh);
            stamp_ui(&mut f);
            let meta = StitchFrameMeta {
                mouse_prior: Some((
                    coords[i].0 as i32 - coords[i - 1].0 as i32,
                    coords[i].1 as i32 - coords[i - 1].1 as i32,
                )),
                ..Default::default()
            };
            assert!(
                sess.process_frame(f, meta).unwrap(),
                "Chao Lake frame {i} should match cleanly"
            );
        }

        let (ow, oh, out, metrics) = sess.export_rgba(true, false);
        // Full union is 790x440 minus top 36px dark search bar & bottom 16px white copyright bar -> ~786x354 clean map
        assert!(ow >= 680 && oh >= 340, "Expected large stitched map, got {ow}x{oh}");
        // Count any pitch-black canvas holes (#0F172A) or leaked dark search box (#182238) inside exported map
        let black_holes = out
            .chunks_exact(4)
            .filter(|px| px[0] <= 28 && px[1] <= 38 && px[2] <= 60)
            .count();
        assert!(
            black_holes == 0 && metrics.unrepaired_hole_pct < 0.2,
            "Flat lake/land must have ZERO false black holes or leaked dark UI (got {black_holes}px, unrepaired={:.2}%)",
            metrics.unrepaired_hole_pct
        );
    }

    #[test]
    fn test_pan_2d_infinite_white_canvas_relocalize_and_canvas_bg_fill() {
        // White infinite design board (1200x760) with distinct colorful textured cards separated by white gaps.
        let fw = 1200u32;
        let fh = 760u32;
        let mut board = vec![255u8; (fw as usize) * (fh as usize) * 4];
        let mut draw_card = |x0: u32, y0: u32, cw: u32, ch: u32, seed: u32, base: [u8; 3]| {
            for y in y0..(y0 + ch).min(fh) {
                for x in x0..(x0 + cw).min(fw) {
                    let o = ((y * fw + x) as usize) * 4;
                    let lx = x - x0;
                    let ly = y - y0;
                    let stripe = ((lx * (seed % 7 + 3) + ly * (seed % 5 + 2)) % 29) < 7;
                    let border = lx < 4 || ly < 4 || lx + 4 >= cw || ly + 4 >= ch;
                    if border {
                        board[o] = 40;
                        board[o + 1] = 70;
                        board[o + 2] = 110;
                    } else if stripe {
                        board[o] = base[0].saturating_sub(60);
                        board[o + 1] = base[1].saturating_sub(40);
                        board[o + 2] = base[2].saturating_sub(20);
                    } else {
                        board[o] = base[0];
                        board[o + 1] = base[1];
                        board[o + 2] = base[2];
                    }
                    board[o + 3] = 255;
                }
            }
        };
        draw_card(40, 40, 220, 260, 11, [160, 220, 190]);
        draw_card(310, 50, 230, 250, 23, [170, 200, 240]);
        draw_card(590, 40, 220, 260, 37, [240, 195, 165]);
        draw_card(860, 50, 240, 250, 53, [215, 180, 235]);
        draw_card(60, 360, 240, 260, 71, [245, 215, 150]);
        draw_card(350, 370, 240, 250, 89, [165, 230, 220]);

        let rw = 420u32;
        let rh = 340u32;
        let f0 = crop_synthetic(&board, fw, 0, 0, rw, rh);
        let mut sess = StitchSession::new(StitchMode::Pan2d, 0, 0, rw, rh, f0);

        // Pan right twice -> last frame is at (460, 0), completely disjoint from Frame 0 at (0, 0)
        for (tx, ty) in [(230u32, 0u32), (460, 0)] {
            let f = crop_synthetic(&board, fw, tx, ty, rw, rh);
            assert!(
                sess.process_frame(f, StitchFrameMeta::default()).unwrap(),
                "Consecutive pan to ({tx},{ty}) should match"
            );
        }
        // Now jump down from Frame 0's neighborhood at (40, 190): ZERO overlap with frames.last() at (460, 0),
        // so only multi-keyframe re-localization can recover it!
        let f_branch = crop_synthetic(&board, fw, 40, 190, rw, rh);
        assert!(
            sess.process_frame(f_branch, StitchFrameMeta::default()).unwrap(),
            "Re-localization against earlier keyframe must recover branch at (40, 190)"
        );
        assert!(
            (sess.last_gx - 40).abs() <= 4 && (sess.last_gy - 190).abs() <= 4,
            "Expected re-localized position ~(40,190), got ({},{})",
            sess.last_gx,
            sess.last_gy
        );

        // Opaque full-silhouette export (L-shape) must fill unvisited exterior with white board color, NOT #0F172A!
        let (ow, oh, out, _) = sess.export_rgba(false, false);
        let br_o = (((oh as usize - 10) * ow as usize) + (ow as usize - 10)) * 4;
        assert!(
            out[br_o] >= 245 && out[br_o + 1] >= 245 && out[br_o + 2] >= 245 && out[br_o + 3] == 255,
            "Unvisited exterior of white board must inherit white canvas background, got {:?}",
            &out[br_o..br_o + 4]
        );
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
#[test]
fn whole_runs_respect_exclusions_sharpness_and_priority_ties() {
    let mut s = StitchSession::new(StitchMode::Pan2d, 0, 0, 128, 96, vec![0; 128 * 96 * 4]);
    let x = 7;
    s.filled_mask[..32].fill(2);
    s.sharp_scores.fill(0);
    let px = [123; 64];
    assert!(!s.blend_run(x, 0, &px, &[200; 16], 9, || false));
    assert!(s.filled_mask[..32].iter().all(|&v| v == 2));
    assert!(s.blend_run(x, 0, &px, &[200; 16], 9, || true));
    assert_eq!(s.canvas_rgba[x * 4..x * 4 + 64], px);
    assert_eq!(&s.sharp_scores[..2], &[9, 9]);
    assert!(s.blend_run(x, 0, &px, &[216; 16], 10, || true));
    assert!(!s.blend_run(x, 0, &px, &[217; 16], 10, || true));
    s.sharp_scores[1] = 4;
    assert!(!s.blend_run(x, 0, &px, &[200; 16], 8, || true));
    assert!(s.blend_run(x, 0, &px, &[200; 16], 7, || true));
    s.filled_mask[x + 3] = 0;
    assert!(!s.blend_run(x, 0, &px, &[200; 16], 7, || true));
}
