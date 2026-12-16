use crate::{capture::RgbaView, ocr::OcrLineBox};
use serde::{Deserialize, Serialize};

fn default_font_size_px() -> f32 {
    14.0
}

fn default_font_weight() -> u16 {
    400
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParagraphBlock {
    pub id: usize,
    /// Tight ink-aligned bounding box relative to the cropped selection in physical pixels
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Median individual OCR line height in physical pixels
    pub avg_line_height_px: f32,
    /// Pixel-measured original CSS font size in physical pixels (derived from actual glyph ink span)
    #[serde(default = "default_font_size_px")]
    pub font_size_px: f32,
    /// Pixel-measured original font weight (400 = regular, 600 = semibold, 700 = bold)
    #[serde(default = "default_font_weight")]
    pub font_weight: u16,
    pub line_count: usize,
    pub raw_text: String,
    pub bg_color: String,
    pub text_color: String,
    pub is_complex_bg: bool,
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

fn join_lines_smart(a: &str, b: &str) -> String {
    let a_trim = a.trim_end();
    let b_trim = b.trim_start();
    if a_trim.is_empty() {
        return b_trim.to_string();
    }
    if b_trim.is_empty() {
        return a_trim.to_string();
    }
    if a_trim.ends_with('-') && b_trim.chars().next().is_some_and(|c| c.is_ascii_lowercase()) {
        return format!("{}{}", &a_trim[..a_trim.len() - 1], b_trim);
    }
    let last = a_trim.chars().last().unwrap_or(' ');
    let first = b_trim.chars().next().unwrap_or(' ');
    if is_cjk(last) && is_cjk(first) {
        format!("{a_trim}{b_trim}")
    } else {
        format!("{a_trim} {b_trim}")
    }
}

fn horizontal_overlap_ratio(a_x: f32, a_w: f32, b_x: f32, b_w: f32) -> f32 {
    let left = a_x.max(b_x);
    let right = (a_x + a_w).min(b_x + b_w);
    if right <= left {
        return 0.0;
    }
    let overlap = right - left;
    overlap / a_w.min(b_w).max(1.0)
}

fn srgb_to_linear(c: u8) -> f32 {
    let v = (c as f32) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn rel_luminance(rgb: [u8; 3]) -> f32 {
    0.2126 * srgb_to_linear(rgb[0])
        + 0.7152 * srgb_to_linear(rgb[1])
        + 0.0722 * srgb_to_linear(rgb[2])
}

fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f32 {
    let la = rel_luminance(a);
    let lb = rel_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn rgb_l_inf(a: [u8; 3], b: [u8; 3]) -> u16 {
    let dr = (a[0] as i16 - b[0] as i16).unsigned_abs();
    let dg = (a[1] as i16 - b[1] as i16).unsigned_abs();
    let db = (a[2] as i16 - b[2] as i16).unsigned_abs();
    dr.max(dg).max(db)
}

fn rgb_dist_euclid(a: [u8; 3], b: [u8; 3]) -> f32 {
    let dr = a[0] as f32 - b[0] as f32;
    let dg = a[1] as f32 - b[1] as f32;
    let db = a[2] as f32 - b[2] as f32;
    (dr * dr + dg * dg + db * db).sqrt()
}

fn analyze_background_rgb(
    image: RgbaView<'_>,
    bx: f32,
    by: f32,
    bw: f32,
    bh: f32,
) -> ([u8; 3], bool) {
    let (img_w, img_h) = image.dimensions();
    let mut rs: Vec<u8> = Vec::with_capacity(256);
    let mut gs: Vec<u8> = Vec::with_capacity(256);
    let mut bs: Vec<u8> = Vec::with_capacity(256);

    let x0 = (bx.floor() as i32 - 3).max(0);
    let y0 = (by.floor() as i32 - 3).max(0);
    let x1 = ((bx + bw).ceil() as i32 + 3).min(img_w as i32 - 1);
    let y1 = ((by + bh).ceil() as i32 + 3).min(img_h as i32 - 1);

    let step_x = (((x1 - x0) / 28).max(1)) as usize;
    let step_y = (((y1 - y0) / 16).max(1)) as usize;

    let mut sample = |px: i32, py: i32| {
        if px >= 0 && py >= 0 && (px as u32) < img_w && (py as u32) < img_h {
            let row = image.row(py as usize);
            let idx = px as usize * 4;
            rs.push(row[idx]);
            gs.push(row[idx + 1]);
            bs.push(row[idx + 2]);
        }
    };

    let mut px = x0;
    while px <= x1 {
        sample(px, y0);
        sample(px, y1);
        px += step_x as i32;
    }
    let mut py = y0;
    while py <= y1 {
        sample(x0, py);
        sample(x1, py);
        py += step_y as i32;
    }

    if rs.is_empty() {
        return ([15, 23, 42], false);
    }

    rs.sort_unstable();
    gs.sort_unstable();
    bs.sort_unstable();
    let len = rs.len();
    let mid = len / 2;
    let mr = rs[mid];
    let mg = gs[mid];
    let mb = bs[mid];

    let q1 = len / 4;
    let q3 = (len * 3 / 4).max(q1 + 1).min(len);
    let mut sq_sum: f32 = 0.0;
    let mut count = 0usize;
    for i in q1..q3 {
        let dr = rs[i] as f32 - mr as f32;
        let dg = gs[i] as f32 - mg as f32;
        let db = bs[i] as f32 - mb as f32;
        sq_sum += (dr * dr + dg * dg + db * db) / 3.0;
        count += 1;
    }
    let iqr_std = if count > 0 {
        (sq_sum / count as f32).sqrt()
    } else {
        0.0
    };
    ([mr, mg, mb], iqr_std >= 18.0)
}

#[derive(Debug, Clone)]
struct MeasuredLine {
    text: String,
    /// Original OCR polygon box
    raw_h: f32,
    /// Tight pixel ink bounds (falls back to OCR box if image empty/noisy)
    ink_x: f32,
    ink_y: f32,
    ink_w: f32,
    ink_h: f32,
    /// Estimated CSS font size in physical pixels
    font_size_px: f32,
    /// Estimated CSS font weight (400 / 600 / 700)
    font_weight: u16,
    /// Sampled foreground ink color RGB (ClearType-cancelled, with contrast guard)
    fg_rgb: [u8; 3],
}

// Pairwise row tolerances are not transitive. Form rows against a fixed anchor.
fn sort_reading_order(lines: &mut [MeasuredLine]) {
    lines.sort_by(|a, b| a.ink_y.total_cmp(&b.ink_y).then(a.ink_x.total_cmp(&b.ink_x)));
    let mut start = 0;
    while start < lines.len() {
        let anchor = &lines[start];
        let mut end = start + 1;
        while let Some(line) = lines.get(end) {
            let tolerance = anchor.font_size_px.min(line.font_size_px) * 0.55;
            if line.ink_y - anchor.ink_y >= tolerance {
                break;
            }
            end += 1;
        }
        lines[start..end].sort_by(|a, b| a.ink_x.total_cmp(&b.ink_x));
        start = end;
    }
}

#[inline]
fn fast_luma(rgb: [u8; 3]) -> f32 {
    0.299 * rgb[0] as f32 + 0.587 * rgb[1] as f32 + 0.114 * rgb[2] as f32
}

/// Estimates exact pixel ink bounds, original CSS font-size, original text color, and font weight
/// directly from the RGBA pixels inside a single OCR line box (ClearType subpixel fringe-proof).
fn inspect_line_typography(
    line: OcrLineBox,
    image: RgbaView<'_>,
) -> MeasuredLine {
    let (img_w, img_h) = image.dimensions();
    let (bg_rgb, is_complex_bg) =
        analyze_background_rgb(image, line.x, line.y, line.width, line.height);
    let bg_luma = fast_luma(bg_rgb);
    let fallback_fg = if rel_luminance(bg_rgb) > 0.42 {
        [15, 23, 42]
    } else {
        [241, 245, 249]
    };

    let x0 = (line.x.floor() as i32).clamp(0, img_w.saturating_sub(1) as i32) as usize;
    let y0 = (line.y.floor() as i32).clamp(0, img_h.saturating_sub(1) as i32) as usize;
    let x1 = ((line.x + line.width).ceil() as i32).clamp(x0 as i32 + 1, img_w as i32) as usize;
    let y1 = ((line.y + line.height).ceil() as i32).clamp(y0 as i32 + 1, img_h as i32) as usize;
    let bw = x1.saturating_sub(x0);
    let bh = y1.saturating_sub(y0);

    if bw < 2 || bh < 4 {
        return MeasuredLine {
            text: line.text,
            raw_h: line.height.max(10.0),
            ink_x: line.x,
            ink_y: line.y,
            ink_w: line.width.max(8.0),
            ink_h: line.height.max(10.0),
            font_size_px: (line.height * 0.66).clamp(10.0, 48.0),
            font_weight: 400,
            fg_rgb: fallback_fg,
        };
    }

    // Pass 1: compute both luma contrast (ClearType-proof stroke core) and RGB max-diff (ink bounds)
    let mut luma_dists = vec![0.0f32; bw * bh];
    let mut rgb_dists = vec![0u16; bw * bh];
    let mut max_luma_d: f32 = 0.0;
    let mut max_rgb_d: u16 = 0;

    for ry in 0..bh {
        let rgba = image.row(y0 + ry);
        for rx in 0..bw {
            let idx = (x0 + rx) * 4;
            let px = [rgba[idx], rgba[idx + 1], rgba[idx + 2]];
            let ld = (fast_luma(px) - bg_luma).abs();
            let rd = rgb_l_inf(px, bg_rgb);
            luma_dists[ry * bw + rx] = ld;
            rgb_dists[ry * bw + rx] = rd;
            if ld > max_luma_d {
                max_luma_d = ld;
            }
            if rd > max_rgb_d {
                max_rgb_d = rd;
            }
        }
    }

    if max_rgb_d < 22 || max_luma_d < 14.0 {
        return MeasuredLine {
            text: line.text,
            raw_h: line.height.max(10.0),
            ink_x: line.x,
            ink_y: line.y,
            ink_w: line.width.max(8.0),
            ink_h: line.height.max(10.0),
            font_size_px: (line.height * 0.66).clamp(10.0, 48.0),
            font_weight: 400,
            fg_rgb: fallback_fg,
        };
    }

    // Pass 2: tight ink bounds + true stroke-core pixel sampling (cancels ClearType red/cyan fringes!)
    let ink_t = ((max_rgb_d as f32) * 0.34).clamp(18.0, 52.0) as u16;
    let mut row_counts = vec![0usize; bh];
    let mut col_counts = vec![0usize; bw];
    // Collect (luma_dist, rgb) for top-contrast stroke-center pixels
    let mut ink_samples: Vec<(f32, [u8; 3])> = Vec::with_capacity(256);

    for ry in 0..bh {
        let rgba = image.row(y0 + ry);
        for rx in 0..bw {
            let rd = rgb_dists[ry * bw + rx];
            if rd >= ink_t {
                row_counts[ry] += 1;
                col_counts[rx] += 1;
                let ld = luma_dists[ry * bw + rx];
                if ld >= max_luma_d * 0.45 {
                    let idx = (x0 + rx) * 4;
                    ink_samples.push((ld, [rgba[idx], rgba[idx + 1], rgba[idx + 2]]));
                }
            }
        }
    }

    let min_row_ink = if bw >= 24 { 2usize } else { 1usize };
    let top_ry = row_counts
        .iter()
        .position(|&c| c >= min_row_ink)
        .unwrap_or(0);
    let bot_ry = row_counts
        .iter()
        .rposition(|&c| c >= min_row_ink)
        .unwrap_or(bh - 1)
        .max(top_ry);
    let left_rx = col_counts.iter().position(|&c| c >= 1).unwrap_or(0);
    let right_rx = col_counts
        .iter()
        .rposition(|&c| c >= 1)
        .unwrap_or(bw - 1)
        .max(left_rx);

    let ink_x = (x0 + left_rx) as f32;
    let ink_y = (y0 + top_ry) as f32;
    let ink_w = (right_rx + 1 - left_rx).max(4) as f32;
    let ink_h = (bot_ry + 1 - top_ry).max(6) as f32;

    // Average the top 20% highest-luminance-contrast stroke-center pixels:
    // ClearType left(warm) & right(cool) fringes cancel out cleanly, while true link blue/red stays vivid!
    let mut fg_rgb = if !ink_samples.is_empty() {
        ink_samples.sort_by(|a, b| b.0.total_cmp(&a.0));
        let take_n = (ink_samples.len() / 5).clamp(4, 120).min(ink_samples.len());
        let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
        for &(_, rgb) in &ink_samples[..take_n] {
            sr += rgb[0] as u32;
            sg += rgb[1] as u32;
            sb += rgb[2] as u32;
        }
        let n = take_n as u32;
        let mut mean_rgb = [(sr / n) as u8, (sg / n) as u8, (sb / n) as u8];
        // Snap near-neutral ClearType residual tint (max-min <= 18) to clean crisp neutral grey/charcoal
        let cmax = mean_rgb[0].max(mean_rgb[1]).max(mean_rgb[2]);
        let cmin = mean_rgb[0].min(mean_rgb[1]).min(mean_rgb[2]);
        if cmax - cmin <= 18 {
            let g = fast_luma(mean_rgb).round().clamp(0.0, 255.0) as u8;
            mean_rgb = [g, g, g];
        }
        mean_rgb
    } else {
        fallback_fg
    };

    if is_complex_bg || contrast_ratio(fg_rgb, bg_rgb) < 2.2 {
        fg_rgb = fallback_fg;
    }

    // Convert measured glyph ink height into exact CSS font-size based on glyph metrics of `line.text`
    let has_cjk = line.text.chars().any(is_cjk);
    let has_descender = line.text.chars().any(|c| matches!(c, 'g' | 'j' | 'p' | 'q' | 'y'));
    let has_ascender_or_cap = line.text.chars().any(|c| {
        c.is_ascii_uppercase()
            || c.is_ascii_digit()
            || matches!(c, 'b' | 'd' | 'f' | 'h' | 'k' | 'l' | 't')
    });

    let glyph_fill_ratio = if has_cjk {
        0.90
    } else if has_ascender_or_cap && has_descender {
        0.94
    } else if has_ascender_or_cap {
        0.74
    } else if has_descender {
        0.74
    } else {
        0.56
    };

    let raw_est_font = ink_h / glyph_fill_ratio;
    let font_size_px = raw_est_font
        .clamp((line.height * 0.48).max(9.5), (line.height * 0.88).max(11.0))
        .clamp(9.5, 56.0);

    // Measure high-contrast LUMINANCE stroke-core width + normalized ink fill density to detect Bold/SemiBold headings
    let mid_y0 = top_ry + (bot_ry - top_ry) / 4;
    let mid_y1 = (bot_ry.saturating_sub((bot_ry - top_ry) / 4)).max(mid_y0);
    let core_luma_t = (max_luma_d * 0.58).max(18.0);
    let mut run_sum = 0usize;
    let mut run_count = 0usize;
    let mut core_ink_px = 0usize;
    let max_run_cap = (font_size_px * 0.36).ceil().max(4.0) as usize;

    for ry in mid_y0..=mid_y1 {
        let mut rx = left_rx;
        while rx <= right_rx {
            if luma_dists[ry * bw + rx] >= core_luma_t {
                let start = rx;
                while rx <= right_rx && luma_dists[ry * bw + rx] >= core_luma_t {
                    rx += 1;
                }
                let run_len = rx - start;
                core_ink_px += run_len;
                if run_len <= max_run_cap {
                    run_sum += run_len;
                    run_count += 1;
                }
            } else {
                rx += 1;
            }
        }
    }

    let mean_stroke = if run_count >= 6 {
        run_sum as f32 / run_count as f32
    } else {
        1.1
    };
    let mid_area = ((mid_y1 + 1 - mid_y0) * (right_rx + 1 - left_rx)).max(1) as f32;
    let core_density = core_ink_px as f32 / mid_area;
    let stroke_ratio = mean_stroke / font_size_px.max(10.0);
    let font_weight: u16 = if (stroke_ratio >= 0.205 && mean_stroke >= 2.35) || core_density >= 0.43 {
        700
    } else if (stroke_ratio >= 0.168 && mean_stroke >= 1.95) || core_density >= 0.35 {
        600
    } else {
        400
    };

    MeasuredLine {
        text: line.text,
        raw_h: line.height.max(10.0),
        ink_x,
        ink_y,
        ink_w,
        ink_h,
        font_size_px,
        font_weight,
        fg_rgb,
    }
}

fn estimate_first_word_width_px(text: &str, font_size: f32) -> f32 {
    let trimmed = text.trim_start();
    if trimmed.is_empty() {
        return font_size;
    }
    let first_ch = trimmed.chars().next().unwrap_or('a');
    if is_cjk(first_ch) {
        return font_size * 1.1;
    }
    let word = trimmed.split_whitespace().next().unwrap_or("");
    let chars = word.chars().count().clamp(1, 16) as f32;
    chars * font_size * 0.54
}

fn strip_overlap_prefix<'a>(prev: &str, next: &'a str) -> Option<&'a str> {
    let prev_end = prev.trim_end();
    let next_trim = next.trim_start();
    if prev_end.is_empty() || next_trim.is_empty() {
        return None;
    }
    // DBNet unclipping can overlap the right edge of box A into the left edge of box B,
    // causing box B to re-read 1–3 trailing characters of box A followed by whitespace
    // (e.g. "YeahShot" + "t 11111" with negative horizontal gap).
    let mut split_at = None;
    for (idx, ch) in next_trim.char_indices() {
        if ch.is_whitespace() {
            split_at = Some(idx);
            break;
        }
    }
    let idx = split_at?;
    let head = &next_trim[..idx];
    let rest = next_trim[idx..].trim_start();
    let head_chars = head.chars().count();
    if (1..=3).contains(&head_chars) && !rest.is_empty() && prev_end.ends_with(head) {
        Some(rest)
    } else {
        None
    }
}

/// Clusters OCR lines into semantic paragraphs while faithfully preserving visual hierarchy:
/// - Separates headings (bold / different font size), muted metadata (grey timestamps), indented items,
///   and independent list entries (short trailing lines / larger paragraph gaps).
/// - Keeps tight ink-aligned boxes so timeline dots, borders, and icons remain 100% untouched.
pub fn build_paragraph_blocks(
    lines: Vec<OcrLineBox>,
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
) -> Vec<ParagraphBlock> {
    let Ok(image) = RgbaView::new(rgba, img_w, img_h) else { return Vec::new() };
    build_blocks_from_view(lines, image)
}

pub(crate) fn build_blocks_from_view(
    mut lines: Vec<OcrLineBox>,
    image: RgbaView<'_>,
) -> Vec<ParagraphBlock> {
    if lines.is_empty() {
        return Vec::new();
    }

    let mut measured: Vec<MeasuredLine> = lines
        .drain(..)
        .map(|l| inspect_line_typography(l, image))
        .collect();

    sort_reading_order(&mut measured);

    struct Cluster {
        x: f32,
        y: f32,
        right: f32,
        bottom: f32,
        first_line_x: f32,
        last_line_x: f32,
        last_line_y: f32,
        last_line_w: f32,
        last_line_bottom: f32,
        last_font_size: f32,
        last_font_weight: u16,
        last_fg_rgb: [u8; 3],
        max_line_w: f32,
        typical_v_gap: Option<f32>,
        raw_heights: Vec<f32>,
        font_sizes: Vec<f32>,
        font_weights: Vec<u16>,
        fg_rgbs: Vec<[u8; 3]>,
        line_count: usize,
        text: String,
    }

    let mut clusters: Vec<Cluster> = Vec::new();

    for line in measured {
        let mut merged = false;

        for c in clusters.iter_mut().rev() {
            let ref_fs = c.last_font_size.max(9.5);
            let fs_ratio = line.font_size_px / ref_fs;
            let same_size = (0.84..=1.18).contains(&fs_ratio);

            // Compare actual sampled text colors (keeps grey timestamps separate from black titles!)
            let color_dist = rgb_dist_euclid(c.last_fg_rgb, line.fg_rgb);
            let same_color = color_dist <= 44.0;

            // Compare bold vs regular weight (keeps bold section headers separate from body text!)
            let same_weight = (c.last_font_weight >= 600) == (line.font_weight >= 600);

            let same_row = (line.ink_y - c.last_line_y).abs() < ref_fs.min(line.font_size_px) * 0.55;

            if same_row && same_size && same_color {
                let h_gap = line.ink_x - c.right;
                let deduped_next = if h_gap < -2.0 && h_gap >= -ref_fs * 1.8 {
                    strip_overlap_prefix(&c.text, &line.text)
                } else {
                    None
                };
                if ((same_weight && h_gap >= -ref_fs * 0.4) || deduped_next.is_some())
                    && h_gap <= ref_fs * 1.45
                {
                    c.x = c.x.min(line.ink_x);
                    c.y = c.y.min(line.ink_y);
                    c.right = c.right.max(line.ink_x + line.ink_w);
                    c.bottom = c.bottom.max(line.ink_y + line.ink_h);
                    c.last_line_w = c.right - c.last_line_x;
                    c.max_line_w = c.max_line_w.max(c.last_line_w);
                    c.last_line_bottom = c.last_line_bottom.max(line.ink_y + line.ink_h);
                    c.raw_heights.push(line.raw_h);
                    c.font_sizes.push(line.font_size_px);
                    c.font_weights.push(line.font_weight);
                    c.fg_rgbs.push(line.fg_rgb);
                    c.text = join_lines_smart(&c.text, deduped_next.unwrap_or(&line.text));
                    merged = true;
                    break;
                }
            } else if same_size && same_color && same_weight {
                let ink_v_gap = line.ink_y - c.last_line_bottom;
                let max_v_gap = if let Some(tg) = c.typical_v_gap {
                    (tg * 1.42).max(ref_fs * 0.85).min(ref_fs * 1.15)
                } else {
                    ref_fs * 0.96
                };

                if ink_v_gap >= -ref_fs * 0.25 && ink_v_gap <= max_v_gap {
                    let c_w = c.right - c.x;
                    let overlap = horizontal_overlap_ratio(c.x, c_w, line.ink_x, line.ink_w);

                    // Strict indentation check:
                    // - Normal wrapped lines align within ±0.85em of left edge.
                    // - Allows classic 2em first-line paragraph indent (line 2 shifts LEFT relative to line 1),
                    //   but NEVER merges an unindented heading with an indented child list item!
                    let dx_first = line.ink_x - c.first_line_x;
                    let dx_last = line.ink_x - c.last_line_x;
                    let aligned_left = dx_last.abs() <= ref_fs * 0.85
                        || dx_first.abs() <= ref_fs * 0.85
                        || (c.line_count == 1 && dx_first < 0.0 && dx_first.abs() <= ref_fs * 2.4);

                    // Short-line end-of-item barrier:
                    // 1) If cluster already wrapped (>=2 lines) and the previous line ended short (<68% of max width),
                    //    the previous line was the final line of a paragraph -> do NOT merge next paragraph!
                    let prev_ended_paragraph =
                        c.line_count >= 2 && c.last_line_w < c.max_line_w * 0.68;

                    // 2) If line 1 was much narrower than line 2 so line 2's first word could have fit on line 1,
                    //    line 1 was an independent short title/timestamp -> do NOT merge!
                    let first_word_w = estimate_first_word_width_px(&line.text, line.font_size_px);
                    let prev_was_short_standalone = c.line_count == 1
                        && c.last_line_w < line.ink_w * 0.72
                        && (c.last_line_w + first_word_w + ref_fs * 0.6) < line.ink_w * 0.94;

                    if overlap >= 0.20
                        && aligned_left
                        && !prev_ended_paragraph
                        && !prev_was_short_standalone
                    {
                        c.x = c.x.min(line.ink_x);
                        c.y = c.y.min(line.ink_y);
                        c.right = c.right.max(line.ink_x + line.ink_w);
                        c.bottom = c.bottom.max(line.ink_y + line.ink_h);
                        c.last_line_x = line.ink_x;
                        c.last_line_y = line.ink_y;
                        c.last_line_w = line.ink_w;
                        c.max_line_w = c.max_line_w.max(line.ink_w);
                        c.last_line_bottom = line.ink_y + line.ink_h;
                        c.last_font_size = line.font_size_px;
                        c.last_font_weight = line.font_weight;
                        c.last_fg_rgb = line.fg_rgb;
                        if ink_v_gap > 0.0 {
                            c.typical_v_gap = Some(match c.typical_v_gap {
                                Some(prev_g) => prev_g * 0.5 + ink_v_gap * 0.5,
                                None => ink_v_gap,
                            });
                        }
                        c.raw_heights.push(line.raw_h);
                        c.font_sizes.push(line.font_size_px);
                        c.font_weights.push(line.font_weight);
                        c.fg_rgbs.push(line.fg_rgb);
                        c.line_count += 1;
                        c.text = join_lines_smart(&c.text, &line.text);
                        merged = true;
                        break;
                    }
                }
            }
        }

        if !merged {
            clusters.push(Cluster {
                x: line.ink_x,
                y: line.ink_y,
                right: line.ink_x + line.ink_w,
                bottom: line.ink_y + line.ink_h,
                first_line_x: line.ink_x,
                last_line_x: line.ink_x,
                last_line_y: line.ink_y,
                last_line_w: line.ink_w,
                last_line_bottom: line.ink_y + line.ink_h,
                last_font_size: line.font_size_px,
                last_font_weight: line.font_weight,
                last_fg_rgb: line.fg_rgb,
                max_line_w: line.ink_w,
                typical_v_gap: None,
                raw_heights: vec![line.raw_h],
                font_sizes: vec![line.font_size_px],
                font_weights: vec![line.font_weight],
                fg_rgbs: vec![line.fg_rgb],
                line_count: 1,
                text: line.text,
            });
        }
    }

    clusters
        .into_iter()
        .enumerate()
        .map(|(idx, mut c)| {
            let bw = (c.right - c.x).max(8.0);
            let bh = (c.bottom - c.y).max(10.0);

            c.raw_heights
                .sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let avg_line_height_px = c.raw_heights[c.raw_heights.len() / 2].max(10.0);

            c.font_sizes
                .sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let font_size_px = c.font_sizes[c.font_sizes.len() / 2].clamp(9.5, 56.0);

            let bold_votes = c.font_weights.iter().filter(|&&w| w >= 600).count();
            let font_weight = if bold_votes * 2 >= c.font_weights.len() {
                *c.font_weights.iter().max().unwrap_or(&600)
            } else {
                400
            };

            let (bg_rgb, is_complex_bg) =
                analyze_background_rgb(image, c.x, c.y, bw, bh);

            // Median sampled foreground color across lines in this paragraph
            let mut fr: Vec<u8> = c.fg_rgbs.iter().map(|rgb| rgb[0]).collect();
            let mut fg: Vec<u8> = c.fg_rgbs.iter().map(|rgb| rgb[1]).collect();
            let mut fb: Vec<u8> = c.fg_rgbs.iter().map(|rgb| rgb[2]).collect();
            fr.sort_unstable();
            fg.sort_unstable();
            fb.sort_unstable();
            let m = fr.len() / 2;
            let mut chosen_fg = [fr[m], fg[m], fb[m]];
            if is_complex_bg || contrast_ratio(chosen_fg, bg_rgb) < 2.2 {
                chosen_fg = if rel_luminance(bg_rgb) > 0.42 {
                    [15, 23, 42]
                } else {
                    [241, 245, 249]
                };
            }

            let bg_color = format!("#{:02X}{:02X}{:02X}", bg_rgb[0], bg_rgb[1], bg_rgb[2]);
            let text_color = format!(
                "#{:02X}{:02X}{:02X}",
                chosen_fg[0], chosen_fg[1], chosen_fg[2]
            );

            ParagraphBlock {
                id: idx + 1,
                x: c.x,
                y: c.y,
                width: bw,
                height: bh,
                avg_line_height_px,
                font_size_px,
                font_weight,
                line_count: c.line_count,
                raw_text: c.text,
                bg_color,
                text_color,
                is_complex_bg,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn staggered_lines_have_stable_reading_order() {
        let line = |x, y| super::MeasuredLine {
            ink_x: x, ink_y: y, font_size_px: 10.0, text: String::new(),
            raw_h: 10.0, ink_h: 10.0, ink_w: 10.0, font_weight: 400, fg_rgb: [0; 3],
        };
        let mut lines = [line(10., 8.), line(30., 0.), line(20., 4.)];
        super::sort_reading_order(&mut lines);
        assert_eq!(lines.map(|l| l.ink_x), [20., 30., 10.]);
    }

    use super::*;

    fn draw_fake_text_line(
        rgba: &mut [u8],
        w: u32,
        h: u32,
        x0: u32,
        y0: u32,
        lw: u32,
        lh: u32,
        stroke_px: u32,
        color: [u8; 3],
    ) {
        let mut x = x0;
        let stride = (stroke_px + 3).max(4);
        while x + stroke_px < x0 + lw && x + stroke_px < w {
            for dy in 0..lh {
                let py = y0 + dy;
                if py >= h {
                    break;
                }
                for dx in 0..stroke_px {
                    let px = x + dx;
                    if px >= w {
                        break;
                    }
                    let idx = ((py * w + px) * 4) as usize;
                    rgba[idx] = color[0];
                    rgba[idx + 1] = color[1];
                    rgba[idx + 2] = color[2];
                    rgba[idx + 3] = 255;
                }
            }
            x += stride;
        }
    }

    #[test]
    fn test_changelog_hierarchy_preserves_heading_timestamps_indents_and_font_sizes() {
        let w = 360u32;
        let h = 420u32;
        let mut rgba = vec![255u8; (w * h * 4) as usize];

        // 1. Bold dark heading at x=28, ink_h=13 (14px font), DBNet box inflated to 23px
        draw_fake_text_line(&mut rgba, w, h, 28, 30, 175, 13, 3, [31, 35, 40]);
        // 2. Indented muted grey timestamp at x=58, ink_h=11 (12px font)
        draw_fake_text_line(&mut rgba, w, h, 58, 66, 72, 11, 1, [101, 109, 118]);
        // 3. Indented dark 2-line wrapped item title at x=58, ink_h=13 (14px font)
        draw_fake_text_line(&mut rgba, w, h, 58, 86, 224, 13, 1, [31, 35, 40]);
        draw_fake_text_line(&mut rgba, w, h, 58, 106, 138, 13, 1, [31, 35, 40]);
        // 4. Second indented muted grey timestamp at x=58
        draw_fake_text_line(&mut rgba, w, h, 58, 142, 72, 11, 1, [101, 109, 118]);
        // 5. Second indented dark 2-line item at x=58
        draw_fake_text_line(&mut rgba, w, h, 58, 162, 220, 13, 1, [31, 35, 40]);
        draw_fake_text_line(&mut rgba, w, h, 58, 182, 52, 13, 1, [31, 35, 40]);

        // Simulated DBNet-inflated OCR boxes (unclipped +5px top/bottom)
        let lines = vec![
            OcrLineBox { x: 24.0, y: 25.0, width: 183.0, height: 23.0, text: "Latest from our changelog".into() },
            OcrLineBox { x: 54.0, y: 61.0, width: 80.0, height: 21.0, text: "11 hours ago".into() },
            OcrLineBox { x: 54.0, y: 81.0, width: 232.0, height: 23.0, text: "Issue statuses and repository boards".into() },
            OcrLineBox { x: 54.0, y: 101.0, width: 146.0, height: 23.0, text: "preview improvements".into() },
            OcrLineBox { x: 54.0, y: 137.0, width: 80.0, height: 21.0, text: "11 hours ago".into() },
            OcrLineBox { x: 54.0, y: 157.0, width: 228.0, height: 23.0, text: "Programmatic tool calling in GitHub".into() },
            OcrLineBox { x: 54.0, y: 177.0, width: 60.0, height: 23.0, text: "Copilot".into() },
        ];

        let blocks = build_paragraph_blocks(lines, &rgba, w, h);
        for b in &blocks {
            println!(
                "BLOCK #{}: ({:.0},{:.0}) {:.0}x{:.0} fs={:.1} w={} fg={} | {}",
                b.id, b.x, b.y, b.width, b.height, b.font_size_px, b.font_weight, b.text_color, b.raw_text
            );
        }

        // Must preserve 5 distinct semantic blocks (heading + ts1 + item1(2 lines) + ts2 + item2(2 lines))
        assert_eq!(blocks.len(), 5, "Expected 5 distinct semantic hierarchy blocks");
        assert!(blocks[0].font_weight >= 600, "Heading should be detected as bold");
        assert!(blocks[0].x < 35.0, "Heading stays left-aligned");
        assert!(blocks[1].x >= 55.0, "Timeline item stays indented (does not wipe left timeline dots!)");
        assert!(
            blocks[1].text_color != blocks[2].text_color,
            "Grey timestamp color ({}) must differ from dark title color ({})",
            blocks[1].text_color,
            blocks[2].text_color
        );
        assert_eq!(blocks[2].line_count, 2, "Wrapped 2-line title stays merged together");
        assert_eq!(blocks[4].line_count, 2, "Second wrapped 2-line title stays merged together");
        assert!(
            blocks[2].font_size_px >= 12.5 && blocks[2].font_size_px <= 15.5,
            "14px text should estimate near 14px (got {:.1}px), NOT inflated 20px",
            blocks[2].font_size_px
        );

        // Optional real-image inspection when YEAHSHOT_TEST_LAYOUT_IMG is set
        if let Ok(path) = std::env::var("YEAHSHOT_TEST_LAYOUT_IMG") {
            if let Ok(img) = image::open(&path) {
                let rgba_img = img.to_rgba8();
                let (iw, ih) = rgba_img.dimensions();
                let raw = rgba_img.into_raw();
                if let Ok(ocr_out) = crate::ocr::recognize_rgba(&raw, iw, ih) {
                    println!("=== REAL IMAGE {} ({}x{}) ===", path, iw, ih);
                    for l in &ocr_out.lines {
                        let m = inspect_line_typography(l.clone(), RgbaView::new(&raw, iw, ih).unwrap());
                        println!(
                            "  LINE ({:.1},{:.1}) {:.1}x{:.1} raw_h={:.1} -> ink ({:.1},{:.1}) {:.1}x{:.1} fs={:.1} w={} fg=#{:02X}{:02X}{:02X} | {}",
                            l.x, l.y, l.width, l.height, m.raw_h,
                            m.ink_x, m.ink_y, m.ink_w, m.ink_h,
                            m.font_size_px, m.font_weight,
                            m.fg_rgb[0], m.fg_rgb[1], m.fg_rgb[2],
                            m.text
                        );
                    }
                    let real_blocks = build_paragraph_blocks(ocr_out.lines, &raw, iw, ih);
                    println!("=== RESULTING {} PARAGRAPH BLOCKS ===", real_blocks.len());
                    for b in &real_blocks {
                        println!(
                            "  BLK #{}: ({:.1},{:.1}) {:.1}x{:.1} lines={} fs={:.1} w={} fg={} bg={} | {}",
                            b.id, b.x, b.y, b.width, b.height, b.line_count,
                            b.font_size_px, b.font_weight, b.text_color, b.bg_color, b.raw_text
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn strip_overlap_prefix_deduplicates_only_matching_boundary_fragments() {
        assert_eq!(strip_overlap_prefix("YeahShot", "t 11111"), Some("11111"));
        assert_eq!(strip_overlap_prefix("YeahShot", "ot 44444"), Some("44444"));
        assert_eq!(strip_overlap_prefix("YeahShot", "55555"), None);
        assert_eq!(strip_overlap_prefix("YeahShot", "Shot 11111"), None);
        assert_eq!(strip_overlap_prefix("YeahShot", "t"), None);
    }
}
