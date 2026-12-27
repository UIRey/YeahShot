use serde::Serialize;
use std::time::Instant;

/// Downsampling grid size for `auto_crop_rect` (matches 1/4 static mask grid).
pub const CROP_GRID_S: usize = 4;
/// Maximum bounding-box side (pixels) for an isolated defect to be considered an interior repairable hole.
pub const MAX_HOLE_SIDE_PX: usize = 160;
/// Conservative safety switch: when true, small bad components touching the outer canvas boundary
/// are treated as exterior notches (must be cropped out) rather than interior holes.
pub const REQUIRE_INTERIOR_HOLE: bool = true;
/// Final inward pixel inset to cleanly trim feathering/anti-aliased edge residue.
pub const CROP_INSET_PX: usize = 3;
/// Surrounding valid-pixel ring thickness (px) inspected before approving Push-Pull hole inpainting.
pub const RING_WIDTH_PX: usize = 7;
/// Maximum fraction of a side that edge-gap trimming may shave to cleanly eliminate static-UI
/// or stepped-edge unrepaired holes without prompting whack-a-mole recaptures.
const MAX_EDGE_HOLE_TRIM_FRAC: f64 = 0.14;
/// Hard pixel cap per side for edge-gap trimming so deep interior holes are never discarded.
const MAX_EDGE_HOLE_TRIM_PX: usize = 180;
/// Minimum cumulative fraction of the initial clean crop rectangle that must be retained.
const MIN_EDGE_TRIM_AREA_KEEP_FRAC: f64 = 0.82;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CropRect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoleInfo {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
    pub area_px: usize,
    pub repairable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HoleMarkerDto {
    pub norm_x: f32,
    pub norm_y: f32,
    pub norm_w: f32,
    pub norm_h: f32,
    pub repairable: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CropAnalysis {
    pub rect: CropRect,
    pub holes: Vec<HoleInfo>,
    pub bad_ratio_pct: f32,
    pub retained_area_pct: f32,
}

#[derive(Debug, Clone, Default)]
pub struct ExportMetrics {
    pub raw_w: u32,
    pub raw_h: u32,
    pub out_w: u32,
    pub out_h: u32,
    pub retained_area_pct: f32,
    pub border_invalid_px: usize,
    pub inpainted_px: usize,
    pub inpainted_pct: f32,
    pub unrepaired_hole_px: usize,
    pub unrepaired_hole_pct: f32,
    pub elapsed_ms: u64,
}

struct Comp {
    area: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

fn label_components(bad: &[u8], w: usize, h: usize) -> (Vec<u32>, Vec<Comp>) {
    let mut lab = vec![0u32; w * h];
    let mut comps = Vec::new();
    let mut stack = Vec::new();
    for sy in 0..h {
        for sx in 0..w {
            if bad[sy * w + sx] == 0 || lab[sy * w + sx] != 0 {
                continue;
            }
            let id = comps.len() as u32 + 1;
            let mut c = Comp {
                area: 0,
                x0: sx,
                y0: sy,
                x1: sx,
                y1: sy,
            };
            lab[sy * w + sx] = id;
            stack.push((sx, sy));
            while let Some((x, y)) = stack.pop() {
                c.area += 1;
                c.x0 = c.x0.min(x);
                c.x1 = c.x1.max(x);
                c.y0 = c.y0.min(y);
                c.y1 = c.y1.max(y);
                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                        if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                            continue;
                        }
                        let i = ny as usize * w + nx as usize;
                        if bad[i] != 0 && lab[i] == 0 {
                            lab[i] = id;
                            stack.push((nx as usize, ny as usize));
                        }
                    }
                }
            }
            comps.push(c);
        }
    }
    (lab, comps)
}

/// Classic O(W*H) monotonic-stack largest empty rectangle in `blocked == 0` cells.
fn max_rect(blocked: &[u8], w: usize, h: usize) -> (usize, usize, usize, usize) {
    let mut height = vec![0usize; w];
    let (mut best, mut rect) = (0usize, (0, 0, 0, 0));
    let mut stack: Vec<usize> = Vec::with_capacity(w + 1);

    for y in 0..h {
        for x in 0..w {
            height[x] = if blocked[y * w + x] != 0 {
                0
            } else {
                height[x] + 1
            };
        }
        stack.clear();
        for x in 0..=w {
            let cur = if x < w { height[x] } else { 0 };
            if let Some(top) = stack.last_mut() {
                // Equal bars merge. The full plateau is strictly wider
                // than the rectangle discarded here (zero never wins).
                if height[*top] == cur {
                    *top = x;
                    continue;
                }
            }
            while let Some(&top) = stack.last() {
                if height[top] < cur {
                    break;
                }
                stack.pop();
                let left = stack.last().map_or(0, |&l| l + 1);
                let (rw, rh) = (x - left, height[top]);
                if rw * rh > best {
                    best = rw * rh;
                    rect = (left, y + 1 - rh, rw, rh);
                }
            }
            stack.push(x);
        }
    }
    rect
}

/// Shaves any rectangle edge touching a `bad` cell inward, capped proportionally (<= 10% per side)
/// so stray interior specks near a border can never chew away hundreds of valid panorama pixels.
fn trim_dirty_edges(bad: &[u8], w: usize, r: &mut CropRect, max_shave: usize) {
    let max_h_shave = max_shave.min((r.h / 10).max(4));
    let max_w_shave = max_shave.min((r.w / 10).max(4));
    let mut sh = [0usize; 4];
    loop {
        let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
        let row_dirty = |y: usize| (x0..x1).any(|x| bad[y * w + x] != 0);
        let col_dirty = |x: usize| (y0..y1).any(|y| bad[y * w + x] != 0);
        if r.h > 1 && sh[0] < max_h_shave && row_dirty(y0) {
            r.y += 1;
            r.h -= 1;
            sh[0] += 1;
        } else if r.h > 1 && sh[1] < max_h_shave && row_dirty(y1 - 1) {
            r.h -= 1;
            sh[1] += 1;
        } else if r.w > 1 && sh[2] < max_w_shave && col_dirty(x0) {
            r.x += 1;
            r.w -= 1;
            sh[2] += 1;
        } else if r.w > 1 && sh[3] < max_w_shave && col_dirty(x1 - 1) {
            r.w -= 1;
            sh[3] += 1;
        } else {
            break;
        }
    }
}

fn downsample_invalid_grid(mask: &[u8], valid: u8, pw: usize, ph: usize) -> (usize, usize, Vec<u8>) {
    let w = pw / CROP_GRID_S;
    let h = ph / CROP_GRID_S;
    let mut bad = vec![0u8; w * h];
    if w > 0 {
        for (band, dest) in mask.chunks_exact(pw * CROP_GRID_S).zip(bad.chunks_exact_mut(w)) {
            for row in band.chunks_exact(pw) {
                for (cell, group) in dest.iter_mut().zip(row.chunks_exact(CROP_GRID_S)) {
                    *cell |= u8::from(group != [valid; CROP_GRID_S]);
                }
            }
        }
    }
    (w, h, bad)
}

fn is_small_repairable_comp(c: &Comp, w: usize, h: usize) -> bool {
    let max_side = MAX_HOLE_SIDE_PX / CROP_GRID_S;
    let max_area = max_side * max_side / 2;
    let size_ok = c.area <= max_area && (c.x1 - c.x0) < max_side && (c.y1 - c.y0) < max_side;
    if !size_ok {
        return false;
    }
    if REQUIRE_INTERIOR_HOLE {
        c.x0 > 0 && c.y0 > 0 && c.x1 + 1 < w && c.y1 + 1 < h
    } else {
        true
    }
}

/// Computes the maximum clean inscribed rectangle on `invalid_px` (1 = invalid, 0 = valid).
pub fn auto_crop_rect(invalid_px: &[u8], pw: usize, ph: usize) -> Option<CropRect> {
    crop_components(invalid_px, 0, pw, ph).map(|grid| grid.rect)
}

struct CropGrid {
    rect: CropRect,
    w: usize,
    h: usize,
    labels: Vec<u32>,
    components: Vec<Comp>,
}

fn crop_components(mask: &[u8], valid: u8, pw: usize, ph: usize) -> Option<CropGrid> {
    if pw < CROP_GRID_S * 4 || ph < CROP_GRID_S * 4 || mask.len() < pw * ph {
        return None;
    }
    let max_side = MAX_HOLE_SIDE_PX / CROP_GRID_S;
    let (w, h, bad) = downsample_invalid_grid(mask, valid, pw, ph);
    if w == 0 || h == 0 {
        return None;
    }

    let (lab, comps) = label_components(&bad, w, h);
    let blocked: Vec<u8> = lab
        .iter()
        .map(|&l| {
            if l == 0 {
                return 0;
            }
            let c = &comps[l as usize - 1];
            (!is_small_repairable_comp(c, w, h)) as u8
        })
        .collect();

    let (x, y, rw, rh) = max_rect(&blocked, w, h);
    if rw == 0 || rh == 0 {
        return None;
    }
    let mut r = CropRect { x, y, w: rw, h: rh };
    trim_dirty_edges(&bad, w, &mut r, max_side);

    let px_x = r.x * CROP_GRID_S + CROP_INSET_PX;
    let px_y = r.y * CROP_GRID_S + CROP_INSET_PX;
    let px_w = (r.w * CROP_GRID_S).saturating_sub(2 * CROP_INSET_PX);
    let px_h = (r.h * CROP_GRID_S).saturating_sub(2 * CROP_INSET_PX);
    if px_w < 16 || px_h < 16 || px_x + px_w > pw || px_y + px_h > ph {
        return None;
    }

    Some(CropGrid {
        rect: CropRect { x: px_x, y: px_y, w: px_w, h: px_h },
        w, h, labels: lab, components: comps,
    })
}

#[inline]
fn luma_px(rgba: &[u8], pw: usize, x: usize, y: usize) -> i32 {
    let o = (y * pw + x) * 4;
    (rgba[o] as i32 * 77 + rgba[o + 1] as i32 * 150 + rgba[o + 2] as i32 * 29) >> 8
}

/// Checks a 6~8px surrounding ring of valid pixels around a hole bounding box.
/// Returns `true` ONLY when the surrounding ring is smooth/uniform (parks, water, flat city background);
/// returns `false` if the ring crosses text, roads, or POI icons so we never blur text!
fn is_hole_ring_smooth(
    rgba: &[u8],
    mask: &[u8],
    valid: u8,
    pw: usize,
    ph: usize,
    hx0: usize,
    hy0: usize,
    hx1: usize,
    hy1: usize,
) -> bool {
    let rx0 = hx0.saturating_sub(RING_WIDTH_PX);
    let ry0 = hy0.saturating_sub(RING_WIDTH_PX);
    let rx1 = (hx1 + RING_WIDTH_PX).min(pw.saturating_sub(1));
    let ry1 = (hy1 + RING_WIDTH_PX).min(ph.saturating_sub(1));

    let mut sum_r = 0f64;
    let mut sum_g = 0f64;
    let mut sum_b = 0f64;
    let mut sum_rr = 0f64;
    let mut sum_gg = 0f64;
    let mut sum_bb = 0f64;
    let mut grad_sum = 0f64;
    let mut high_grad_cnt = 0usize;
    let mut n = 0usize;

    for y in ry0..=ry1 {
        let row = y * pw;
        for x in rx0..=rx1 {
            // Restrict to the surrounding ring (or valid pixels right next to irregular hole edges)
            let inside_core = x >= hx0 && x <= hx1 && y >= hy0 && y <= hy1;
            if mask[row + x] != valid {
                continue;
            }
            if inside_core {
                // Only count valid pixels inside bbox if they actually border an invalid pixel
                let near_inv = (x > 0 && mask[row + x - 1] != valid)
                    || (x + 1 < pw && mask[row + x + 1] != valid)
                    || (y > 0 && mask[(y - 1) * pw + x] != valid)
                    || (y + 1 < ph && mask[(y + 1) * pw + x] != valid);
                if !near_inv {
                    continue;
                }
            }

            let o = (row + x) * 4;
            let r = rgba[o] as f64;
            let g = rgba[o + 1] as f64;
            let b = rgba[o + 2] as f64;
            sum_r += r;
            sum_g += g;
            sum_b += b;
            sum_rr += r * r;
            sum_gg += g * g;
            sum_bb += b * b;

            let c = luma_px(rgba, pw, x, y);
            let mut lg = 0i32;
            if x + 1 < pw && mask[row + x + 1] == valid {
                lg += (c - luma_px(rgba, pw, x + 1, y)).abs();
            }
            if y + 1 < ph && mask[(y + 1) * pw + x] == valid {
                lg += (c - luma_px(rgba, pw, x, y + 1)).abs();
            }
            grad_sum += lg as f64;
            if lg >= 18 {
                high_grad_cnt += 1;
            }
            n += 1;
        }
    }

    if n < 16 {
        return false;
    }

    let nf = n as f64;
    let mr = sum_r / nf;
    let mg = sum_g / nf;
    let mb = sum_b / nf;
    let vr = (sum_rr / nf - mr * mr).max(0.0);
    let vg = (sum_gg / nf - mg * mg).max(0.0);
    let vb = (sum_bb / nf - mb * mb).max(0.0);
    let std_rgb = (vr + vg + vb).sqrt();
    let avg_grad = grad_sum / nf;
    let high_grad_frac = high_grad_cnt as f64 / nf;

    std_rgb <= 20.0 && avg_grad <= 6.5 && high_grad_frac <= 0.10
}

/// Analyzes maximum clean crop rectangle + all interior holes inside it (with smooth-ring classification).
pub fn analyze_crop_and_holes(
    rgba: &[u8],
    invalid_px: &[u8],
    pw: usize,
    ph: usize,
) -> Option<CropAnalysis> {
    analyze_mask(rgba, invalid_px, 0, pw, ph)
}

/// The live canvas uses 1 for known pixels; provisional (2) is still invalid.
pub(super) fn analyze_live(rgba: &[u8], filled: &[u8], pw: usize, ph: usize) -> Option<CropAnalysis> {
    analyze_mask(rgba, filled, 1, pw, ph)
}

/// Shaves any newly-exposed border rim pixels (up to `max_px`) so an edge-trimmed crop
/// rectangle continues to guarantee 0 invalid border pixels.
fn shave_pixel_rim(mask: &[u8], valid: u8, pw: usize, r: &mut CropRect, max_px: usize) {
    let mut sh = [0usize; 4];
    loop {
        let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
        let row_dirty = |y: usize| (x0..x1).any(|x| mask[y * pw + x] != valid);
        let col_dirty = |x: usize| (y0..y1).any(|y| mask[y * pw + x] != valid);
        if r.h > 64 && sh[0] < max_px && row_dirty(y0) {
            r.y += 1;
            r.h -= 1;
            sh[0] += 1;
        } else if r.h > 64 && sh[1] < max_px && row_dirty(y1 - 1) {
            r.h -= 1;
            sh[1] += 1;
        } else if r.w > 64 && sh[2] < max_px && col_dirty(x0) {
            r.x += 1;
            r.w -= 1;
            sh[2] += 1;
        } else if r.w > 64 && sh[3] < max_px && col_dirty(x1 - 1) {
            r.w -= 1;
            sh[3] += 1;
        } else {
            break;
        }
    }
}

/// Eliminates unrepaired (`!repairable`) edge-band holes (such as floating map UI buttons or
/// stepped-frame corner notches sitting just inside the auto-crop rim) by making small,
/// bounded single-edge trims. Prevents the classic "patch an edge gap -> canvas grows ->
/// spawns a new edge gap" whack-a-mole cycle while leaving deep interior holes intact!
fn trim_edge_unrepaired_holes(
    mask: &[u8],
    valid: u8,
    pw: usize,
    rect: &mut CropRect,
    holes: &mut Vec<HoleInfo>,
) {
    let orig = *rect;
    let orig_area = (orig.w * orig.h) as f64;
    if orig.w < 160 || orig.h < 160 || orig_area <= 0.0 {
        return;
    }
    let max_w_trim = ((orig.w as f64 * MAX_EDGE_HOLE_TRIM_FRAC).round() as usize)
        .min(MAX_EDGE_HOLE_TRIM_PX);
    let max_h_trim = ((orig.h as f64 * MAX_EDGE_HOLE_TRIM_FRAC).round() as usize)
        .min(MAX_EDGE_HOLE_TRIM_PX);

    for _ in 0..8 {
        let unrepaired: Vec<HoleInfo> = holes
            .iter()
            .copied()
            .filter(|h| !h.repairable)
            .collect();
        if unrepaired.is_empty() {
            break;
        }

        let mut best: Option<(CropRect, usize, usize)> = None; // (cand_rect, removed_cnt, area)
        let r = *rect;
        let orig_x1 = orig.x + orig.w;
        let orig_y1 = orig.y + orig.h;

        for h in &unrepaired {
            let candidates = [
                // 0: trim left edge past h.x1
                {
                    let nx = (h.x1 + 1 + CROP_INSET_PX).min(r.x + r.w);
                    if nx > r.x && nx.saturating_sub(orig.x) <= max_w_trim {
                        let nw = (r.x + r.w).saturating_sub(nx);
                        (nw >= 64).then_some(CropRect { x: nx, y: r.y, w: nw, h: r.h })
                    } else {
                        None
                    }
                },
                // 1: trim right edge before h.x0
                {
                    let nx1 = h.x0.saturating_sub(CROP_INSET_PX);
                    if nx1 > r.x && nx1 < r.x + r.w && orig_x1.saturating_sub(nx1) <= max_w_trim {
                        let nw = nx1 - r.x;
                        (nw >= 64).then_some(CropRect { x: r.x, y: r.y, w: nw, h: r.h })
                    } else {
                        None
                    }
                },
                // 2: trim top edge past h.y1
                {
                    let ny = (h.y1 + 1 + CROP_INSET_PX).min(r.y + r.h);
                    if ny > r.y && ny.saturating_sub(orig.y) <= max_h_trim {
                        let nh = (r.y + r.h).saturating_sub(ny);
                        (nh >= 64).then_some(CropRect { x: r.x, y: ny, w: r.w, h: nh })
                    } else {
                        None
                    }
                },
                // 3: trim bottom edge before h.y0
                {
                    let ny1 = h.y0.saturating_sub(CROP_INSET_PX);
                    if ny1 > r.y && ny1 < r.y + r.h && orig_y1.saturating_sub(ny1) <= max_h_trim {
                        let nh = ny1 - r.y;
                        (nh >= 64).then_some(CropRect { x: r.x, y: r.y, w: r.w, h: nh })
                    } else {
                        None
                    }
                },
            ];

            for mut cand in candidates.into_iter().flatten() {
                shave_pixel_rim(mask, valid, pw, &mut cand, 16);
                let left_used = cand.x.saturating_sub(orig.x);
                let right_used = orig_x1.saturating_sub(cand.x + cand.w);
                let top_used = cand.y.saturating_sub(orig.y);
                let bottom_used = orig_y1.saturating_sub(cand.y + cand.h);
                if left_used > max_w_trim
                    || right_used > max_w_trim
                    || top_used > max_h_trim
                    || bottom_used > max_h_trim
                {
                    continue;
                }
                let area = cand.w * cand.h;
                if (area as f64) < orig_area * MIN_EDGE_TRIM_AREA_KEEP_FRAC {
                    continue;
                }
                let cx1 = cand.x + cand.w;
                let cy1 = cand.y + cand.h;
                let removed = unrepaired
                    .iter()
                    .filter(|u| u.x1 < cand.x || u.x0 >= cx1 || u.y1 < cand.y || u.y0 >= cy1)
                    .count();
                if removed == 0 {
                    continue;
                }
                let better = match best {
                    None => true,
                    Some((_, best_rem, best_area)) => {
                        area > best_area || (area == best_area && removed > best_rem)
                    }
                };
                if better {
                    best = Some((cand, removed, area));
                }
            }
        }

        let Some((next_rect, _, _)) = best else {
            break;
        };
        *rect = next_rect;
        let rx0 = rect.x;
        let ry0 = rect.y;
        let rx1 = rect.x + rect.w;
        let ry1 = rect.y + rect.h;
        holes.retain_mut(|h| {
            if h.x1 < rx0 || h.x0 >= rx1 || h.y1 < ry0 || h.y0 >= ry1 {
                return false;
            }
            h.x0 = h.x0.max(rx0);
            h.y0 = h.y0.max(ry0);
            h.x1 = h.x1.min(rx1.saturating_sub(1));
            h.y1 = h.y1.min(ry1.saturating_sub(1));
            true
        });
    }
}

fn analyze_mask(rgba: &[u8], mask: &[u8], valid: u8, pw: usize, ph: usize) -> Option<CropAnalysis> {
    let CropGrid { mut rect, w, h, labels, components: comps } = crop_components(mask, valid, pw, ph)?;

    let rx0 = rect.x;
    let ry0 = rect.y;
    let rx1 = rect.x + rect.w;
    let ry1 = rect.y + rect.h;

    let mut holes = Vec::new();
    for (idx, c) in comps.iter().enumerate() {
        // Exterior / large blocked components wrap around the canvas so their bbox overlaps `rect`,
        // even though zero of their actual pixels are inside `rect`! Skip them cleanly.
        if !is_small_repairable_comp(c, w, h) {
            continue;
        }
        let comp_id = (idx as u32) + 1;
        let hx0 = c.x0 * CROP_GRID_S;
        let hy0 = c.y0 * CROP_GRID_S;
        let hx1 = ((c.x1 + 1) * CROP_GRID_S).min(pw).saturating_sub(1);
        let hy1 = ((c.y1 + 1) * CROP_GRID_S).min(ph).saturating_sub(1);

        if hx1 < rx0 || hx0 >= rx1 || hy1 < ry0 || hy0 >= ry1 {
            continue;
        }

        // Verify at least one actual cell of this component lies strictly inside `rect`
        let cx_lo = (rx0 / CROP_GRID_S).max(c.x0);
        let cx_hi = ((rx1.saturating_sub(1)) / CROP_GRID_S).min(c.x1);
        let cy_lo = (ry0 / CROP_GRID_S).max(c.y0);
        let cy_hi = ((ry1.saturating_sub(1)) / CROP_GRID_S).min(c.y1);
        let mut inside_cells = 0usize;
        for cy in cy_lo..=cy_hi {
            for cx in cx_lo..=cx_hi {
                if labels[cy * w + cx] == comp_id {
                    inside_cells += 1;
                }
            }
        }
        if inside_cells == 0 {
            continue;
        }

        let repairable = is_hole_ring_smooth(rgba, mask, valid, pw, ph, hx0, hy0, hx1, hy1);
        holes.push(HoleInfo {
            x0: hx0.max(rx0),
            y0: hy0.max(ry0),
            x1: hx1.min(rx1.saturating_sub(1)),
            y1: hy1.min(ry1.saturating_sub(1)),
            area_px: inside_cells * CROP_GRID_S * CROP_GRID_S,
            repairable,
        });
    }

    // Trim near-edge unrepaired gaps cleanly so floating edge UI or frame-rim notches never
    // trap the user in an endless "patch edge gap -> create new edge gap" loop.
    trim_edge_unrepaired_holes(mask, valid, pw, &mut rect, &mut holes);

    let rx0 = rect.x;
    let ry0 = rect.y;
    let rx1 = rect.x + rect.w;
    let ry1 = rect.y + rect.h;

    let mut bad_in_rect = 0usize;
    for y in ry0..ry1 {
        let row = y * pw;
        for x in rx0..rx1 {
            if mask[row + x] != valid {
                bad_in_rect += 1;
            }
        }
    }
    let rect_area = (rect.w * rect.h).max(1) as f32;
    let total_area = (pw * ph).max(1) as f32;

    Some(CropAnalysis {
        rect,
        holes,
        bad_ratio_pct: (bad_in_rect as f32 * 100.0) / rect_area,
        retained_area_pct: (rect_area * 100.0) / total_area,
    })
}

/// Weighted Gaussian Push-Pull image pyramid hole inpainting.
/// Only writes pixels where `fill_mask[i] != 0` (approved smooth-ring interior holes),
/// leaving every valid pixel and every high-gradient text-crossing hole 100% untouched.
pub fn inpaint_holes_push_pull(
    rgba: &mut [u8],
    invalid_px: &[u8],
    fill_mask: &[u8],
    w: usize,
    h: usize,
) -> usize {
    fn all_zero(row: &[u8]) -> bool {
        let mut blocks = row.chunks_exact(128);
        blocks.all(|block| block == [0; 128]) && blocks.remainder().iter().all(|&v| v == 0)
    }
    if w < 2 || h < 2 || all_zero(fill_mask) {
        return 0;
    }

    // The stopping depth depends on ALL invalid pixels, including holes we
    // must leave untouched. Keep every such pixel in the same pyramid.
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    for (y, row) in invalid_px.chunks_exact(w).take(h).enumerate() {
        if all_zero(row) {
            continue;
        }
        if let Some(x) = row.iter().position(|&v| v != 0) {
            left = left.min(x);
            right = right.max(row.iter().rposition(|&v| v != 0).unwrap() + 1);
            top = top.min(y);
            bottom = y + 1;
        }
    }
    if right > left && bottom > top {
        let span = (right - left).max(bottom - top);
        let mut grid = span.next_power_of_two().max(2);
        if left == 0 || top == 0 || right == w || bottom == h {
            grid *= 2;
        }
        // At depth L, tent filtering reaches 2^L - 1 pixels and the pull
        // interpolation contributes up to another 2^L - 1. Align the origin
        // and retain a full guard band on every artificial boundary.
        let pad = grid * 2;
        let x0 = left.saturating_sub(pad) / grid * grid;
        let y0 = top.saturating_sub(pad) / grid * grid;
        let rw = (right + pad).min(w) - x0;
        let rh = (bottom + pad).min(h) - y0;
        if rw * rh < w * h / 2 {
            let start = y0 * w + x0;
            if let Some(n) = push_pull_region(
                &mut rgba[start * 4..], &invalid_px[start..], &fill_mask[start..],
                w, rw, rh, grid.trailing_zeros() as usize,
            ) {
                return n;
            }
        }
    }
    push_pull_region(rgba, invalid_px, fill_mask, w, w, h, usize::MAX).unwrap()
}

fn push_pull_region(
    rgba: &mut [u8], invalid_px: &[u8], fill_mask: &[u8],
    stride: usize, w: usize, h: usize, max_depth: usize,
) -> Option<usize> {
    struct PyrLevel {
        w: usize,
        h: usize,
        data: Vec<[f32; 4]>, // [r, g, b, weight]
    }

    // Level zero is the original RGBA buffer plus its validity mask.
    // No full-size float copy is needed. Only the last pull writes pixels.
    let mut levels = vec![PyrLevel { w, h, data: Vec::new() }];

    // PUSH phase: weighted 3x3 tent downsampling until all pixels have nonzero weight or <= 2px
    loop {
        let prev = levels.last().unwrap();
        if prev.w <= 2 && prev.h <= 2 && max_depth == usize::MAX {
            break;
        }
        let source = levels.len() == 1;
        let any_zero = if source {
            (0..h).any(|y| invalid_px[y*stride..y*stride+w].iter().any(|&m| m != 0))
        } else {
            prev.data.iter().any(|p| p[3] < 1e-4)
        };
        if !any_zero {
            break;
        }
        // Too deep for the guard band. No output has been touched yet.
        if levels.len() > max_depth || (prev.w <= 2 && prev.h <= 2) {
            return None;
        }
        let nw = (prev.w + 1) / 2;
        let nh = (prev.h + 1) / 2;
        let mut next = vec![[0.0f32; 4]; nw * nh];

        for ny in 0..nh {
            let py_c = (ny * 2) as isize;
            for nx in 0..nw {
                let px_c = (nx * 2) as isize;
                let mut sr = 0.0f32;
                let mut sg = 0.0f32;
                let mut sb = 0.0f32;
                let mut sw = 0.0f32;
                let mut k_sum = 0.0f32;

                for ky in -1isize..=1 {
                    let py = py_c + ky;
                    if py < 0 || py >= prev.h as isize {
                        continue;
                    }
                    let wy = if ky == 0 { 2.0f32 } else { 1.0f32 };
                    let prow = (py as usize) * prev.w;
                    for kx in -1isize..=1 {
                        let px = px_c + kx;
                        if px < 0 || px >= prev.w as isize {
                            continue;
                        }
                        let kw = wy * if kx == 0 { 2.0f32 } else { 1.0f32 };
                        let p = if source {
                            let i = py as usize * stride + px as usize;
                            if invalid_px[i] != 0 {
                                k_sum += kw;
                                continue;
                            }
                            let o = 4 * i;
                            [rgba[o] as f32, rgba[o+1] as f32, rgba[o+2] as f32, 1.0]
                        } else {
                            prev.data[prow + px as usize]
                        };
                        let w_eff = kw * p[3];
                        k_sum += kw;
                        if w_eff > 0.0 {
                            sr += p[0] * w_eff;
                            sg += p[1] * w_eff;
                            sb += p[2] * w_eff;
                            sw += w_eff;
                        }
                    }
                }

                if sw > 1e-5 {
                    next[ny * nw + nx] = [
                        sr / sw,
                        sg / sw,
                        sb / sw,
                        (sw / k_sum.max(1.0)).min(1.0),
                    ];
                }
            }
        }
        levels.push(PyrLevel {
            w: nw,
            h: nh,
            data: next,
        });
    }

    let mut filled_cnt = 0;
    // Public API also permits an already-valid destination in fill_mask.
    // Leave RGB intact and restore opacity just as with a materialized level.
    for y in 0..h {
        for x in 0..w {
            let i = y * stride + x;
            if fill_mask[i] != 0 && invalid_px[i] == 0 {
                rgba[i * 4 + 3] = 255;
                filled_cnt += 1;
            }
        }
    }

    // PULL phase: coarse-to-fine bilinear upsampling to fill zero-weight pixels
    for lv_idx in (0..levels.len().saturating_sub(1)).rev() {
        let (lower, upper) = levels.split_at_mut(lv_idx + 1);
        let par = &upper[0];
        let (pw_c, ph_c, parent_data) = (par.w, par.h, &par.data);
        let cur = &mut lower[lv_idx];
        let cw = cur.w;
        let ch = cur.h;

        for y in 0..ch {
            let fy = (y as f32) * 0.5;
            let y0 = (fy.floor() as usize).min(ph_c - 1);
            let y1 = (y0 + 1).min(ph_c - 1);
            let ty = (fy - y0 as f32).clamp(0.0, 1.0);

            for x in 0..cw {
                let p = if lv_idx == 0 {
                    let i = y * stride + x;
                    if fill_mask[i] == 0 || invalid_px[i] == 0 {
                        continue;
                    }
                    [0.0; 4]
                } else {
                    cur.data[y * cw + x]
                };
                if p[3] >= 0.999 {
                    continue;
                }
                let fx = (x as f32) * 0.5;
                let x0 = (fx.floor() as usize).min(pw_c - 1);
                let x1 = (x0 + 1).min(pw_c - 1);
                let tx = (fx - x0 as f32).clamp(0.0, 1.0);

                let c00 = parent_data[y0 * pw_c + x0];
                let c10 = parent_data[y0 * pw_c + x1];
                let c01 = parent_data[y1 * pw_c + x0];
                let c11 = parent_data[y1 * pw_c + x1];

                let w00 = (1.0 - tx) * (1.0 - ty) * c00[3];
                let w10 = tx * (1.0 - ty) * c10[3];
                let w01 = (1.0 - tx) * ty * c01[3];
                let w11 = tx * ty * c11[3];
                let ws = w00 + w10 + w01 + w11;

                if ws > 1e-5 {
                    let pr = (c00[0] * w00 + c10[0] * w10 + c01[0] * w01 + c11[0] * w11) / ws;
                    let pg = (c00[1] * w00 + c10[1] * w10 + c01[1] * w01 + c11[1] * w11) / ws;
                    let pb = (c00[2] * w00 + c10[2] * w10 + c01[2] * w01 + c11[2] * w11) / ws;
                    if lv_idx == 0 {
                        let o = (y * stride + x) * 4;
                        rgba[o] = pr.round() as u8;
                        rgba[o + 1] = pg.round() as u8;
                        rgba[o + 2] = pb.round() as u8;
                        rgba[o + 3] = 255;
                        filled_cnt += 1;
                        continue;
                    }
                    let a = p[3].clamp(0.0, 1.0);
                    cur.data[y * cw + x] = [
                        p[0] * a + pr * (1.0 - a),
                        p[1] * a + pg * (1.0 - a),
                        p[2] * a + pb * (1.0 - a),
                        1.0,
                    ];
                }
            }
        }
    }

    Some(filled_cnt)
}

#[test]
fn local_pyramid_matches_global_at_arbitrary_offsets() {
    let (w, h) = (973, 821);
    let original: Vec<u8> = (0..w*h*4).map(|i| ((i * 127 + i / 21) % 251) as u8).collect();
    for (x, y, size) in [(384, 384, 64), (395, 411, 64), (411, 395, 64),
                          (0, 0, 32), (940, 788, 33), (79, 102, 1), (467, 371, 19)] {
        let mut invalid = vec![0; w*h];
        for row in y..y+size {
            invalid[row*w+x..row*w+x+size].fill(1);
        }
        let mut actual = original.clone();
        let mut expected = original.clone();
        let n = inpaint_holes_push_pull(&mut actual, &invalid, &invalid, w, h);
        let reference = push_pull_region(&mut expected, &invalid, &invalid, w, w, h, usize::MAX);
        assert_eq!(Some(n), reference);
        assert!(actual == expected, "pixel mismatch at {x},{y}");
    }
}

#[test]
fn multi_hole_mask_preserves_unapproved_pixels() {
    let (w,h) = (483, 337);
    let mut src: Vec<u8> = (0..w*h*4).map(|i| (i*77+i/17) as u8).collect();
    for x in [0, 1, 63, 64, 72, 153, 447] {
        let mut invalid = vec![0; w*h];
        let mut approved = vec![0; w*h];
        for y in 73..92 {
            let i = y*w + x;
            invalid[i..i+9].fill(1);
            invalid[i+13..i+29].fill(1);
            approved[i..i+9].fill(1);
        }
        let mut reference = src.clone();
        let n = inpaint_holes_push_pull(&mut src, &invalid, &approved, w, h);
        assert_eq!(n, 19*9);
        assert_eq!(Some(n), push_pull_region(&mut reference, &invalid, &approved, w, w, h, usize::MAX));
        assert!(src == reference, "adjacent mask mismatch at {x}");
    }
}

/// Samples valid stitched pixels bordering unvisited exterior regions to infer the natural
/// canvas background color (e.g. `#FFFFFF` on a white infinite board), avoiding jarring dark
/// navy `#0F172A` cutouts when exporting an irregular silhouette without alpha transparency.
fn sample_border_canvas_color(rgba: &[u8], invalid_px: &[u8], w: usize, h: usize) -> [u8; 3] {
    let mut bins = vec![(0u32, 0u64, 0u64, 0u64); 16 * 16 * 16];
    let step = ((w.max(h)) / 240).max(1);
    let mut sampled = 0usize;

    let mut y = 0usize;
    while y < h {
        let row = y * w;
        let mut x = 0usize;
        while x < w {
            let i = row + x;
            if invalid_px[i] == 0 {
                let touches_inv = (x > 0 && invalid_px[i - 1] != 0)
                    || (x + 1 < w && invalid_px[i + 1] != 0)
                    || (y > 0 && invalid_px[i - w] != 0)
                    || (y + 1 < h && invalid_px[i + w] != 0);
                if touches_inv {
                    let o = i * 4;
                    let r = rgba[o] as u64;
                    let g = rgba[o + 1] as u64;
                    let b = rgba[o + 2] as u64;
                    let idx = ((r as usize >> 4) << 8) | ((g as usize >> 4) << 4) | (b as usize >> 4);
                    let entry = &mut bins[idx];
                    entry.0 += 1;
                    entry.1 += r;
                    entry.2 += g;
                    entry.3 += b;
                    sampled += 1;
                }
            }
            x += step;
        }
        y += step;
    }

    if sampled == 0 {
        return [15, 23, 42];
    }
    let best = bins.iter().max_by_key(|b| b.0).copied().unwrap_or((0, 0, 0, 0));
    if best.0 == 0 {
        return [15, 23, 42];
    }
    let cnt = best.0 as u64;
    [
        ((best.1 + cnt / 2) / cnt).min(255) as u8,
        ((best.2 + cnt / 2) / cnt).min(255) as u8,
        ((best.3 + cnt / 2) / cnt).min(255) as u8,
    ]
}

fn count_border_invalid(invalid_px: &[u8], w: usize, h: usize) -> usize {
    if w == 0 || h == 0 {
        return 0;
    }
    let mut cnt = 0usize;
    for x in 0..w {
        if invalid_px[x] != 0 {
            cnt += 1;
        }
        if h > 1 && invalid_px[(h - 1) * w + x] != 0 {
            cnt += 1;
        }
    }
    for y in 1..h.saturating_sub(1) {
        if invalid_px[y * w] != 0 {
            cnt += 1;
        }
        if w > 1 && invalid_px[y * w + (w - 1)] != 0 {
            cnt += 1;
        }
    }
    cnt
}

/// Applies v2.2.0 Part-1 post-processing to a composited panorama:
/// - `auto_crop == true`: crops to the maximum clean inscribed rectangle, Push-Pull inpaints ONLY
///   approved smooth-ring interior holes, and computes exact quantifiable export metrics;
/// - `auto_crop == false`: preserves full silhouette, Push-Pull inpaints smooth interior holes, and
///   optionally clears unvisited exterior pixels to transparent RGBA `[0,0,0,0]` for PNG saving.
pub fn apply_auto_crop_and_inpaint(
    rgba: &[u8],
    invalid_px: &[u8],
    pw: usize,
    ph: usize,
    auto_crop: bool,
    transparent_exterior: bool,
) -> (u32, u32, Vec<u8>, ExportMetrics) {
    finish_owned(rgba.to_vec(), invalid_px.to_vec(), pw, ph, auto_crop, transparent_exterior)
}

/// Every destination row starts at or before its source. Compact in
/// forward order so the next source row is never overwritten.
pub(super) fn crop_rows<T: Copy>(data: &mut Vec<T>, width: usize, r: CropRect, channels: usize) {
    let row_len = r.w * channels;
    for y in 0..r.h {
        let src = ((y + r.y) * width + r.x) * channels;
        data.copy_within(src..src + row_len, y * row_len);
    }
    data.truncate(row_len * r.h);
}

pub(super) fn finish_owned(
    mut out: Vec<u8>, mut sub_inv: Vec<u8>, pw: usize, ph: usize,
    auto_crop: bool, transparent_exterior: bool,
) -> (u32, u32, Vec<u8>, ExportMetrics) {
    let t0 = Instant::now();
    let total_raw_area = (pw * ph).max(1) as f32;

    if auto_crop {
        if let Some(analysis) = analyze_crop_and_holes(&out, &sub_inv, pw, ph) {
            let r = analysis.rect;
            let rw = r.w;
            let rh = r.h;

            // Anti-collapse guard (V2.9.1): compare valid stitched pixels kept by `r` against ALL
            // valid stitched pixels in the panorama. When an L-shaped / diagonal roam or large UI
            // would cause strict rectangular auto-crop to discard > 45% of the user's stitched
            // panorama (collapsing it down to ~1 frame!), preserve the full stitched panorama instead!
            let total_valid_px = sub_inv.iter().filter(|&&v| v == 0).count();
            let mut rect_valid_px = 0usize;
            for y in r.y..(r.y + rh) {
                let row = y * pw;
                for x in r.x..(r.x + rw) {
                    if sub_inv[row + x] == 0 {
                        rect_valid_px += 1;
                    }
                }
            }
            let crop_preserves_panorama =
                total_valid_px == 0 || (rect_valid_px * 100 >= total_valid_px * 40);

            if crop_preserves_panorama {
                crop_rows(&mut out, pw, r, 4);
                crop_rows(&mut sub_inv, pw, r, 1);
                // The returned image can live beyond the session. Do not retain
                // the uncropped allocation in a clipboard or a pinned image.
                out.shrink_to_fit();

                // Build Push-Pull mask strictly for approved smooth-ring interior holes
                let mut fill_mask = vec![0u8; rw * rh];
                for hole in &analysis.holes {
                    if !hole.repairable {
                        continue;
                    }
                    let x0 = hole.x0.saturating_sub(r.x);
                    let y0 = hole.y0.saturating_sub(r.y);
                    let x1 = hole.x1.saturating_sub(r.x).min(rw.saturating_sub(1));
                    let y1 = hole.y1.saturating_sub(r.y).min(rh.saturating_sub(1));
                    for y in y0..=y1 {
                        let row = y * rw;
                        for x in x0..=x1 {
                            if sub_inv[row + x] != 0 {
                                fill_mask[row + x] = 1;
                            }
                        }
                    }
                }

                let inpainted_px = inpaint_holes_push_pull(&mut out, &sub_inv, &fill_mask, rw, rh);
                // Mark inpainted pixels as valid in sub_inv for final audit
                for i in 0..(rw * rh) {
                    if fill_mask[i] != 0 {
                        sub_inv[i] = 0;
                    }
                }

                let border_invalid_px = count_border_invalid(&sub_inv, rw, rh);
                let unrepaired_hole_px = sub_inv.iter().filter(|&&v| v != 0).count();
                let rect_area = (rw * rh).max(1) as f32;

                let metrics = ExportMetrics {
                    raw_w: pw as u32,
                    raw_h: ph as u32,
                    out_w: rw as u32,
                    out_h: rh as u32,
                    retained_area_pct: (rect_area * 100.0) / total_raw_area,
                    border_invalid_px,
                    inpainted_px,
                    inpainted_pct: (inpainted_px as f32 * 100.0) / rect_area,
                    unrepaired_hole_px,
                    unrepaired_hole_pct: (unrepaired_hole_px as f32 * 100.0) / rect_area,
                    elapsed_ms: t0.elapsed().as_millis() as u64,
                };
                return (rw as u32, rh as u32, out, metrics);
            }
        }
    }

    // Full-silhouette mode: keep full canvas, repair smooth interior holes, optionally make exterior transparent
    out.shrink_to_fit();
    let (w, h, bad) = downsample_invalid_grid(&sub_inv, 0, pw, ph);
    let (_lab, comps) = label_components(&bad, w, h);

    let mut fill_mask = vec![0u8; pw * ph];
    for c in &comps {
        // Strictly interior small holes (never touch canvas boundary!)
        if !is_small_repairable_comp(c, w, h) {
            continue;
        }
        let hx0 = c.x0 * CROP_GRID_S;
        let hy0 = c.y0 * CROP_GRID_S;
        let hx1 = ((c.x1 + 1) * CROP_GRID_S).min(pw).saturating_sub(1);
        let hy1 = ((c.y1 + 1) * CROP_GRID_S).min(ph).saturating_sub(1);
        if is_hole_ring_smooth(&out, &sub_inv, 0, pw, ph, hx0, hy0, hx1, hy1) {
            for y in hy0..=hy1 {
                let row = y * pw;
                for x in hx0..=hx1 {
                    if sub_inv[row + x] != 0 {
                        fill_mask[row + x] = 1;
                    }
                }
            }
        }
    }

    let inpainted_px = inpaint_holes_push_pull(&mut out, &sub_inv, &fill_mask, pw, ph);
    let bg_rgb = if transparent_exterior {
        [0u8, 0, 0]
    } else {
        sample_border_canvas_color(&out, &sub_inv, pw, ph)
    };
    for i in 0..(pw * ph) {
        if fill_mask[i] != 0 {
            sub_inv[i] = 0;
        } else if sub_inv[i] != 0 {
            let o = i * 4;
            if transparent_exterior {
                out[o] = 0;
                out[o + 1] = 0;
                out[o + 2] = 0;
                out[o + 3] = 0;
            } else {
                out[o] = bg_rgb[0];
                out[o + 1] = bg_rgb[1];
                out[o + 2] = bg_rgb[2];
                out[o + 3] = 255;
            }
        }
    }

    let unrepaired_hole_px = sub_inv.iter().filter(|&&v| v != 0).count();
    let metrics = ExportMetrics {
        raw_w: pw as u32,
        raw_h: ph as u32,
        out_w: pw as u32,
        out_h: ph as u32,
        retained_area_pct: 100.0,
        border_invalid_px: count_border_invalid(&sub_inv, pw, ph),
        inpainted_px,
        inpainted_pct: (inpainted_px as f32 * 100.0) / total_raw_area,
        unrepaired_hole_px,
        unrepaired_hole_pct: (unrepaired_hole_px as f32 * 100.0) / total_raw_area,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    };

    (pw as u32, ph as u32, out, metrics)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_panorama_with_defects() -> (usize, usize, Vec<u8>, Vec<u8>) {
        let pw = 1200usize;
        let ph = 800usize;
        let mut rgba = vec![0u8; pw * ph * 4];
        let mut invalid = vec![0u8; pw * ph];

        // Fill base map: left half uniform green park, right half bright map with crisp dark road/text stripes
        for y in 0..ph {
            for x in 0..pw {
                let o = (y * pw + x) * 4;
                if x < pw / 2 {
                    rgba[o] = 170;
                    rgba[o + 1] = 232;
                    rgba[o + 2] = 146;
                    rgba[o + 3] = 255;
                } else if (x % 12 < 3) || (y % 14 < 3) {
                    rgba[o] = 32;
                    rgba[o + 1] = 38;
                    rgba[o + 2] = 48;
                    rgba[o + 3] = 255;
                } else {
                    rgba[o] = 244;
                    rgba[o + 1] = 246;
                    rgba[o + 2] = 250;
                    rgba[o + 3] = 255;
                }
            }
        }

        // Carve jagged stepped exterior borders (~12% area)
        let mut mark_invalid = |x0: usize, y0: usize, x1: usize, y1: usize| {
            for y in y0..y1.min(ph) {
                for x in x0..x1.min(pw) {
                    invalid[y * pw + x] = 1;
                    let o = (y * pw + x) * 4;
                    rgba[o] = 15;
                    rgba[o + 1] = 23;
                    rgba[o + 2] = 42;
                    rgba[o + 3] = 255;
                }
            }
        };
        mark_invalid(0, 0, 120, 90);
        mark_invalid(0, 0, 48, ph);
        mark_invalid(pw - 56, 0, pw, ph);
        mark_invalid(pw - 180, 0, pw, 72);
        mark_invalid(0, ph - 44, pw, ph);
        mark_invalid(0, ph - 110, 140, ph);

        // Interior Hole 1: 44x44 hole deep inside the uniform green park (SHOULD be Push-Pull repaired!)
        mark_invalid(240, 320, 284, 364);

        // Interior Hole 2: 36x36 hole crossing high-gradient road/text stripes (MUST NOT be blurred!)
        mark_invalid(820, 360, 856, 396);

        (pw, ph, rgba, invalid)
    }

    #[test]
    fn test_auto_crop_jagged_silhouette_zero_border_invalid_and_retained_area() {
        let (pw, ph, rgba, invalid) = make_test_panorama_with_defects();
        let analysis = analyze_crop_and_holes(&rgba, &invalid, pw, ph).expect("crop should exist");
        let repairable_cnt = analysis.holes.iter().filter(|h| h.repairable).count();
        let unrepaired_cnt = analysis.holes.iter().filter(|h| !h.repairable).count();
        assert_eq!(repairable_cnt, 1, "Green park hole should be classified repairable");
        assert_eq!(unrepaired_cnt, 1, "High-gradient text/road hole must NOT be blindly inpainted");

        let (ow, oh, out_rgba, metrics) =
            apply_auto_crop_and_inpaint(&rgba, &invalid, pw, ph, true, false);
        println!(
            "V2.2.0 CROP BENCHMARK: raw={}x{} -> out={}x{} | retained={:.1}% | border_invalid={}px | inpainted={}px ({:.2}%) | unrepaired={}px ({:.2}%) | elapsed={}ms",
            metrics.raw_w,
            metrics.raw_h,
            metrics.out_w,
            metrics.out_h,
            metrics.retained_area_pct,
            metrics.border_invalid_px,
            metrics.inpainted_px,
            metrics.inpainted_pct,
            metrics.unrepaired_hole_px,
            metrics.unrepaired_hole_pct,
            metrics.elapsed_ms
        );

        assert_eq!(
            metrics.border_invalid_px, 0,
            "All 4 cropped rectangle borders MUST have 0 invalid pixels!"
        );
        assert_eq!(
            (ow, oh),
            (998, 678),
            "auto_crop_rect must find the exact global maximum inscribed rectangle (998x678)"
        );
        assert!(
            metrics.retained_area_pct >= 70.0 && metrics.retained_area_pct <= 72.0,
            "Expected exact mathematical optimum ~70.5% retained area, got {:.1}%",
            metrics.retained_area_pct
        );
        assert_eq!(
            metrics.inpainted_px,
            44 * 44,
            "Expected exact 44x44 green park hole to be Push-Pull inpainted"
        );
        assert_eq!(
            metrics.unrepaired_hole_px,
            36 * 36,
            "High-gradient text/road hole must remain untouched instead of blurred"
        );

        // Verify the repaired center of the green park hole matches surrounding green [170, 232, 146] cleanly!
        let r = analysis.rect;
        let cx = 262 - r.x;
        let cy = 342 - r.y;
        assert!(cx < ow as usize && cy < oh as usize);
        let o = (cy * (ow as usize) + cx) * 4;
        assert!(
            (out_rgba[o] as i32 - 170).abs() <= 3
                && (out_rgba[o + 1] as i32 - 232).abs() <= 3
                && (out_rgba[o + 2] as i32 - 146).abs() <= 3,
            "Inpainted green park center RGB mismatch: {:?}",
            &out_rgba[o..o + 4]
        );
    }

    #[test]
    fn test_full_silhouette_transparent_exterior_and_smooth_hole_repair() {
        let (pw, ph, rgba, invalid) = make_test_panorama_with_defects();
        let (ow, oh, out_rgba, metrics) =
            apply_auto_crop_and_inpaint(&rgba, &invalid, pw, ph, false, true);

        assert_eq!(ow as usize, pw);
        assert_eq!(oh as usize, ph);
        assert_eq!(metrics.inpainted_px, 44 * 44);

        // Exterior corner (10, 10) must be transparent [0, 0, 0, 0]
        let corner_o = (10 * pw + 10) * 4;
        assert_eq!(&out_rgba[corner_o..corner_o + 4], &[0, 0, 0, 0]);

        // Interior smooth green park hole (262, 342) must be opaque green!
        let hole_o = (342 * pw + 262) * 4;
        assert_eq!(out_rgba[hole_o + 3], 255);
        assert!((out_rgba[hole_o] as i32 - 170).abs() <= 3);
    }
}

#[test]
fn live_mask_preserves_provisional_holes_and_crop() {
    let (w,h)=(313,271);
    let mut filled=vec![1;w*h];
    for y in 0..h {
        for x in 0..w {
            if x<13 || (y>75 && y<82 && x>128 && x<143) {
                filled[y*w+x]=0;
            } else if x>192 && x<205 && y>172 && y<190 {
                filled[y*w+x]=2;
            }
        }
    }
    let rgba=vec![100;w*h*4];
    let invalid:Vec<_>=filled.iter().map(|&v|u8::from(v!=1)).collect();
    let live=analyze_live(&rgba,&filled,w,h).unwrap();
    let export=analyze_crop_and_holes(&rgba,&invalid,w,h).unwrap();
    assert_eq!(live.holes.len(),2);
    assert_eq!(Some(live.rect),auto_crop_rect(&invalid,w,h));
    assert_eq!(live,export);
}

// Reference scan keeps the exact pre-optimization tie order.
#[test]
fn plateau_scan_matches_original_on_all_small_masks() {
    for bits in 0..65536u32 {
        let grid: Vec<_> = (0..16).map(|i| ((bits >> i) & 1) as u8).collect();
        let mut height = [0usize; 4];
        let mut expected = (0, 0, 0, 0);
        let mut best = 0;
        for y in 0..4 {
            let mut stack: Vec<usize> = Vec::new();
            for x in 0..=4 {
                let cur = if x < 4 {
                    height[x] = if grid[y * 4 + x] == 0 {
                        height[x] + 1
                    } else {
                        0
                    };
                    height[x]
                } else {
                    0
                };
                while let Some(&top) = stack.last() {
                    if height[top] < cur {
                        break;
                    }
                    stack.pop();
                    let left = stack.last().map_or(0, |l| l + 1);
                    let area = (x - left) * height[top];
                    if area > best {
                        best = area;
                        expected = (left, y + 1 - height[top], x - left, height[top]);
                    }
                }
                stack.push(x);
            }
        }
        assert_eq!(max_rect(&grid, 4, 4), expected, "mask={bits}");
    }
}

#[test]
fn invalid_grid_matches_individual_cells() {
    for w in 1..=67 {
        for h in 1..=39 {
            let mask: Vec<_> = (0..w * h)
                .map(|i| {
                    if i % 103 == 0 {
                        2
                    } else {
                        ((i / 67) % 2) as u8
                    }
                })
                .collect();
            for valid in [0, 1] {
                let (cols, rows, grid) = downsample_invalid_grid(&mask, valid, w, h);
                for y in 0..rows {
                    for x in 0..cols {
                        let bad = (0..4)
                            .any(|v| (0..4).any(|u| mask[(4 * y + v) * w + 4 * x + u] != valid));
                        assert_eq!(grid[y * cols + x], bad as u8);
                    }
                }
            }
        }
    }
}

#[test]
fn test_auto_crop_guards_against_l_shape_collapse() {
    // Reproduce an irregular diagonal/L-shaped pan (2300x1360) where a strict rectangle would
    // discard > 60% of stitched pixels and collapse back to ~1 initial frame!
    let (pw, ph) = (1200usize, 720usize);
    let mut rgba = vec![240u8; pw * ph * 4];
    let mut invalid = vec![1u8; pw * ph];

    // Three diagonally offset 520x320 frames -> large stitched L/diagonal silhouette
    let stamps = [(0usize, 0usize), (340, 200), (680, 400)];
    for (ox, oy) in stamps {
        for y in oy..(oy + 320).min(ph) {
            for x in ox..(ox + 520).min(pw) {
                invalid[y * pw + x] = 0;
                let o = (y * pw + x) * 4;
                rgba[o] = 180;
                rgba[o + 1] = 220;
                rgba[o + 2] = 190;
                rgba[o + 3] = 255;
            }
        }
    }

    let (ow, oh, _, metrics) =
        apply_auto_crop_and_inpaint(&rgba, &invalid, pw, ph, true, false);
    // Guard MUST preserve the full stitched panorama instead of collapsing to a single 520x320 frame!
    assert_eq!(ow, pw as u32);
    assert_eq!(oh, ph as u32);
    assert_eq!(metrics.retained_area_pct, 100.0);
}

#[test]
fn edge_band_unrepaired_gaps_are_trimmed_cleanly_while_deep_interior_holes_remain() {
    // High-gradient map grid everywhere so every hole is `!repairable` (roads/text).
    let (pw, ph) = (1400usize, 900usize);
    let mut rgba = vec![245u8; pw * ph * 4];
    for y in 0..ph {
        for x in 0..pw {
            let o = (y * pw + x) * 4;
            if (x % 12 < 3) || (y % 14 < 3) {
                rgba[o] = 28;
                rgba[o + 1] = 34;
                rgba[o + 2] = 44;
            }
            rgba[o + 3] = 255;
        }
    }
    let mut invalid = vec![0u8; pw * ph];
    let mark_hole = |inv: &mut [u8], x0: usize, y0: usize, x1: usize, y1: usize| {
        for y in y0..y1 {
            for x in x0..x1 {
                inv[y * pw + x] = 1;
            }
        }
    };

    // Edge Gap 1: floating zoom-button cutout 16px inside the right rim (44x80)
    mark_hole(&mut invalid, 1336, 720, 1380, 800);
    // Edge Gap 2: top-left floating search pill 12px inside the top rim (76x36)
    mark_hole(&mut invalid, 120, 16, 196, 52);

    let analysis = analyze_crop_and_holes(&rgba, &invalid, pw, ph).expect("analysis should succeed");
    // Both edge-band static-UI gaps MUST be cleanly trimmed away, leaving 0 unrepaired holes!
    assert_eq!(
        analysis.holes.iter().filter(|h| !h.repairable).count(),
        0,
        "Edge-band unrepaired gaps should be cleanly trimmed instead of triggering whack-a-mole"
    );
    assert!(analysis.rect.x + analysis.rect.w <= 1336);
    assert!(analysis.rect.y >= 52);
    assert!(
        analysis.retained_area_pct >= 84.0,
        "Trimming edge gaps should retain >= 84% of canvas, got {:.1}%",
        analysis.retained_area_pct
    );

    let (_ow, _oh, _out, metrics) =
        apply_auto_crop_and_inpaint(&rgba, &invalid, pw, ph, true, false);
    assert_eq!(metrics.border_invalid_px, 0);
    assert_eq!(metrics.unrepaired_hole_px, 0);

    // Now add a DEEP interior gap at the center (660..710, 420..470) — MUST remain reported for patching!
    mark_hole(&mut invalid, 660, 420, 710, 470);
    let analysis_deep =
        analyze_crop_and_holes(&rgba, &invalid, pw, ph).expect("analysis should succeed");
    assert_eq!(
        analysis_deep.holes.iter().filter(|h| !h.repairable).count(),
        1,
        "Deep interior road/text hole must stay reported while edge gaps stay trimmed"
    );
}
