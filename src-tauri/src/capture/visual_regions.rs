use super::windows_snap::DetectedWindow;
#[path = "grid_cards.rs"]
mod grid_cards;

#[derive(Debug, Clone, Copy)]
struct HSeg {
    y: usize,
    x0: usize,
    x1: usize,
}

#[derive(Debug, Clone)]
struct RawBox {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    score: f32,
}

#[inline]
fn rgb_diff(a: [u8; 3], b: [u8; 3]) -> u16 {
    let dr = (a[0] as i16 - b[0] as i16).unsigned_abs();
    let dg = (a[1] as i16 - b[1] as i16).unsigned_abs();
    let db = (a[2] as i16 - b[2] as i16).unsigned_abs();
    let avg = (dr + dg + db) / 3;
    let mx = dr.max(dg).max(db);
    (avg + mx) / 2
}

/// Engine 3: Pure-pixel visual card, image and modal region detector.
///
/// Works completely independently of OS accessibility / Win32 HWNDs — detects rounded frosted glass
/// cards, search bars, embedded photos, code blocks, dialogs, and remote-desktop / VM sub-windows,
/// then refines all 4 borders to 1px accuracy on the original RGBA capture.
pub fn detect_visual_regions(
    rgba: &[u8],
    width: u32,
    height: u32,
    existing_windows: &[DetectedWindow],
) -> Vec<DetectedWindow> {
    detect_visual_regions_while(rgba, width, height, existing_windows, &|| true)
}

/// Scans a physical sub-rectangle `(rx, ry, rw, rh)` of the full virtual-desktop RGBA frame
/// and translates detected visual cards/tiles back into virtual-desktop physical coordinates.
/// Used by Stage 5 4-level cursor-priority smart detection so regions around the cursor
/// snap within ~5–15ms without waiting for secondary monitors to scan.
pub(crate) fn detect_visual_regions_in_rect_while(
    rgba: &[u8],
    frame_w: u32,
    frame_h: u32,
    (rx, ry, rw, rh): (u32, u32, u32, u32),
    existing_windows: &[DetectedWindow],
    active: &dyn Fn() -> bool,
) -> Vec<DetectedWindow> {
    if !active() || frame_w == 0 || frame_h == 0 {
        return Vec::new();
    }
    let x0 = rx.min(frame_w);
    let y0 = ry.min(frame_h);
    let w = rw.min(frame_w.saturating_sub(x0));
    let h = rh.min(frame_h.saturating_sub(y0));
    if w < 160 || h < 120 {
        return Vec::new();
    }
    let fw = frame_w as usize;
    let fh = frame_h as usize;
    if rgba.len() < fw.saturating_mul(fh).saturating_mul(4) {
        return Vec::new();
    }

    // Translate overlapping existing windows into ROI-local coordinates
    let ox = x0 as i32;
    let oy = y0 as i32;
    let ow = w as i32;
    let oh = h as i32;
    let local_existing: Vec<DetectedWindow> = existing_windows
        .iter()
        .filter_map(|win| {
            let l = (win.x - ox).max(0);
            let t = (win.y - oy).max(0);
            let r = (win.x + win.width as i32 - ox).min(ow);
            let b = (win.y + win.height as i32 - oy).min(oh);
            if r - l < 24 || b - t < 24 {
                return None;
            }
            let mut cloned = win.clone();
            cloned.x = l;
            cloned.y = t;
            cloned.width = (r - l) as u32;
            cloned.height = (b - t) as u32;
            Some(cloned)
        })
        .collect();

    // Borrow a strided view into the frozen frame, including non-primary displays.
    let start = (y0 as usize * fw + x0 as usize) * 4;
    let mut local_found = detect_strided(&rgba[start..], w, h, fw, &local_existing, active);

    for item in &mut local_found {
        item.x += ox;
        item.y += oy;
    }
    local_found
}

pub(crate) fn detect_visual_regions_while(
    rgba: &[u8],
    width: u32,
    height: u32,
    existing_windows: &[DetectedWindow],
    active: &dyn Fn() -> bool,
) -> Vec<DetectedWindow> {
    detect_strided(rgba, width, height, width as usize, existing_windows, active)
}

fn detect_strided(
    rgba: &[u8], width: u32, height: u32, stride: usize,
    existing_windows: &[DetectedWindow], active: &dyn Fn() -> bool,
) -> Vec<DetectedWindow> {
    if !active() { return Vec::new(); }
    const MAX_CARDS: usize = 96;
    const SCALE: usize = 4;
    const EDGE_T: u8 = 11;
    const MIN_H_CELLS: usize = 12; // >= 48px
    const MIN_V_CELLS: usize = 8; // >= 32px

    let fw = width as usize;
    let fh = height as usize;
    if fw < 160 || fh < 120 || stride < fw || rgba.len() / 4 < (fh - 1).saturating_mul(stride).saturating_add(fw) {
        return Vec::new();
    }

    let gw = fw / SCALE;
    let gh = fh / SCALE;
    if gw < 40 || gh < 30 {
        return Vec::new();
    }

    // 1. Fast 4x box-averaged RGB downsample (2x2 tap per 4x4 cell -> ~2ms on 1080p)
    let mut grid = vec![[0u8; 3]; gw * gh];
    for gy in 0..gh {
        if gy % 16 == 0 && !active() { return Vec::new(); }
        let py0 = gy * SCALE;
        let py1 = (py0 + 2).min(fh - 1);
        let row0 = py0 * stride;
        let row1 = py1 * stride;
        let dst_row = gy * gw;
        for gx in 0..gw {
            let px0 = gx * SCALE;
            let px1 = (px0 + 2).min(fw - 1);
            let i00 = (row0 + px0) * 4;
            let i01 = (row0 + px1) * 4;
            let i10 = (row1 + px0) * 4;
            let i11 = (row1 + px1) * 4;
            let r = (rgba[i00] as u16 + rgba[i01] as u16 + rgba[i10] as u16 + rgba[i11] as u16) >> 2;
            let g = (rgba[i00 + 1] as u16
                + rgba[i01 + 1] as u16
                + rgba[i10 + 1] as u16
                + rgba[i11 + 1] as u16)
                >> 2;
            let b = (rgba[i00 + 2] as u16
                + rgba[i01 + 2] as u16
                + rgba[i10 + 2] as u16
                + rgba[i11 + 2] as u16)
                >> 2;
            grid[dst_row + gx] = [r as u8, g as u8, b as u8];
        }
    }

    // 2. Orthogonal directional gradient maps on the 4x grid
    let mut grad_y = vec![0u8; gw * gh];
    let mut grad_x = vec![0u8; gw * gh];
    for y in 1..gh {
        if y % 16 == 0 && !active() { return Vec::new(); }
        let row = y * gw;
        let prev = (y - 1) * gw;
        for x in 1..gw {
            let cur = grid[row + x];
            grad_y[row + x] = rgb_diff(cur, grid[prev + x]).min(255) as u8;
            grad_x[row + x] = rgb_diff(cur, grid[row + x - 1]).min(255) as u8;
        }
    }

    // 3. Extract contiguous horizontal edge runs (tolerating 1-cell anti-aliasing gap)
    let mut h_segs: Vec<HSeg> = Vec::with_capacity(512);
    for y in 2..(gh - 2) {
        if y % 16 == 0 && !active() { return Vec::new(); }
        let row = y * gw;
        let mut x = 1;
        while x < gw - 1 {
            if grad_y[row + x] >= EDGE_T {
                let start = x;
                let mut end = x;
                let mut gap = 0usize;
                x += 1;
                while x < gw - 1 {
                    if grad_y[row + x] >= EDGE_T {
                        end = x;
                        gap = 0;
                    } else {
                        gap += 1;
                        if gap > 1 {
                            break;
                        }
                    }
                    x += 1;
                }
                let len = end + 1 - start;
                if len >= MIN_H_CELLS && len < (gw * 96) / 100 {
                    h_segs.push(HSeg { y, x0: start, x1: end });
                }
            } else {
                x += 1;
            }
        }
    }

    // Deduplicate adjacent-row duplicate horizontal segments (keep strongest row within 1 cell)
    let mut clean_h: Vec<HSeg> = Vec::with_capacity(h_segs.len());
    for seg in h_segs {
        let mut merged = false;
        for prev in clean_h.iter_mut().rev().take(24) {
            if seg.y.saturating_sub(prev.y) <= 1
                && (seg.x0 as isize - prev.x0 as isize).abs() <= 2
                && (seg.x1 as isize - prev.x1 as isize).abs() <= 2
            {
                let prev_sum: u32 = (prev.x0..=prev.x1)
                    .map(|cx| grad_y[prev.y * gw + cx] as u32)
                    .sum();
                let seg_sum: u32 = (seg.x0..=seg.x1)
                    .map(|cx| grad_y[seg.y * gw + cx] as u32)
                    .sum();
                if seg_sum > prev_sum {
                    *prev = seg;
                }
                merged = true;
                break;
            }
        }
        if !merged {
            clean_h.push(seg);
        }
    }
    if clean_h.len() > 600 {
        clean_h.sort_by(|a, b| (b.x1 - b.x0).cmp(&(a.x1 - a.x0)));
        clean_h.truncate(600);
        clean_h.sort_by_key(|s| (s.y, s.x0));
    }

    // Helper: find the NEAREST outward vertical border from `anchor_x` (`dir = -1` for left side, `+1` for right side).
    // Stops at the first strong edge peak so closely spaced adjacent cards (12-30px apart) NEVER jump into neighbors!
    let find_nearest_vert_col =
        |anchor_x: usize, dir: isize, max_out: usize, y0: usize, y1: usize| -> (usize, f32, f32) {
            let span = (y1 + 1).saturating_sub(y0).max(1);
            let col_stats = |cx: usize| -> (f32, f32) {
                let mut hits = 0usize;
                let mut sum = 0u32;
                for cy in y0..=y1 {
                    let g = grad_x[cy * gw + cx];
                    if g >= EDGE_T {
                        hits += 1;
                    }
                    sum += g as u32;
                }
                (hits as f32 / span as f32, sum as f32 / span as f32)
            };

            let mut first_hit: Option<(usize, f32, f32)> = None;
            // Scan from 1 cell inward to `max_out` cells outward
            for step in -1isize..=(max_out as isize) {
                let cx_i = anchor_x as isize + dir * step;
                if cx_i < 1 || cx_i >= (gw as isize - 1) {
                    continue;
                }
                let cx = cx_i as usize;
                let (ratio, avg) = col_stats(cx);
                if let Some((bx, br, ba)) = first_hit {
                    // Allow ±1 cell local peak refinement right next to the first hit, then STOP
                    if (cx as isize - bx as isize).abs() <= 1 {
                        if ratio > br + 0.02 || ((ratio - br).abs() <= 0.02 && avg > ba) {
                            first_hit = Some((cx, ratio, avg));
                        }
                    } else {
                        break;
                    }
                } else if ratio >= 0.70 {
                    first_hit = Some((cx, ratio, avg));
                }
            }

            first_hit.unwrap_or((anchor_x.clamp(1, gw - 2), 0.0, 0.0))
        };

    let horiz_support = |cy: usize, x0: usize, x1: usize| -> (f32, f32) {
        let span = (x1 + 1).saturating_sub(x0).max(1);
        let y_lo = cy.saturating_sub(1);
        let y_hi = (cy + 1).min(gh - 1);
        let mut hits = 0usize;
        let mut sum = 0u32;
        for cx in x0..=x1 {
            let mut g = 0u8;
            for yy in y_lo..=y_hi {
                g = g.max(grad_y[yy * gw + cx]);
            }
            if g >= EDGE_T {
                hits += 1;
            }
            sum += g as u32;
        }
        (hits as f32 / span as f32, sum as f32 / span as f32)
    };

    // 4. Pair top/bottom horizontal runs & verify all 4 sides (with rounded-corner tolerance)
    let mut raw_boxes: Vec<RawBox> = Vec::with_capacity(128);
    let max_h_cells = (gh * 88) / 100;

    for i in 0..clean_h.len() {
        if i % 16 == 0 && !active() { return Vec::new(); }
        let top = clean_h[i];
        let tw = top.x1 + 1 - top.x0;
        for j in (i + 1)..clean_h.len() {
            let bot = clean_h[j];
            if bot.y < top.y + MIN_V_CELLS {
                continue;
            }
            let bh = bot.y - top.y;
            if bh > max_h_cells {
                break;
            }

            let bw = bot.x1 + 1 - bot.x0;
            let max_end_diff = 5usize.min((tw.min(bw) / 4).max(2));
            if (top.x0 as isize - bot.x0 as isize).unsigned_abs() > max_end_diff
                || (top.x1 as isize - bot.x1 as isize).unsigned_abs() > max_end_diff
            {
                continue;
            }

            let approx_l = top.x0.min(bot.x0);
            let approx_r = top.x1.max(bot.x1);
            let approx_w = approx_r + 1 - approx_l;
            if approx_w < MIN_H_CELLS {
                continue;
            }
            // Reject extreme aspect ratios (thin decorative lines)
            if approx_w > bh * 16 || bh > approx_w * 10 {
                continue;
            }

            let v_inset = (bh / 6).clamp(1, 5);
            let vy0 = (top.y + v_inset).min(bot.y);
            let vy1 = bot.y.saturating_sub(v_inset).max(vy0);
            if vy1 <= vy0 + 2 {
                continue;
            }

            // Locate nearest left & right vertical borders (tolerates rounded corners up to ~20px without jumping to neighbors)
            let max_corner_out = (bh / 4).clamp(2, 5);
            let (lx, l_ratio, l_avg) =
                find_nearest_vert_col(approx_l, -1, max_corner_out, vy0, vy1);
            if l_ratio < 0.70 {
                continue;
            }
            let (rx, r_ratio, r_avg) =
                find_nearest_vert_col(approx_r, 1, max_corner_out, vy0, vy1);
            if r_ratio < 0.70 || rx <= lx + MIN_H_CELLS {
                continue;
            }

            let box_w = rx - lx;
            let h_inset = (box_w / 6).clamp(1, 5);
            let hx0 = (lx + h_inset).min(rx);
            let hx1 = rx.saturating_sub(h_inset).max(hx0);
            let (t_ratio, t_avg) = horiz_support(top.y, hx0, hx1);
            let (b_ratio, b_avg) = horiz_support(bot.y, hx0, hx1);

            if t_ratio < 0.74 || b_ratio < 0.74 {
                continue;
            }

            let avg_ratio = (t_ratio + b_ratio + l_ratio + r_ratio) * 0.25;
            let avg_grad = (t_avg + b_avg + l_avg + r_avg) * 0.25;
            if avg_ratio < 0.78 || avg_grad < 13.5 {
                continue;
            }

            // 5. Refine all 4 sides to 1px accuracy in full-resolution RGBA
            let (px0, py0, px1, py1) = refine_box_1px(
                rgba, stride,
                fw,
                fh,
                lx * SCALE,
                top.y * SCALE,
                rx * SCALE,
                bot.y * SCALE,
            );
            if px1 - px0 < 48 || py1 - py0 < 32 {
                continue;
            }

            raw_boxes.push(RawBox {
                x0: px0,
                y0: py0,
                x1: px1,
                y1: py1,
                score: avg_ratio * avg_grad,
            });
        }
    }

    // Recover straight sides that straddle two downsample rows (translucent cards).
    recover_cards(rgba, stride, fw, fh, &mut raw_boxes, active);
    // 6. NMS / overlap deduplication
    if !active() { return Vec::new(); }
    raw_boxes.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<RawBox> = Vec::with_capacity(48);
    for cand in raw_boxes {
        let mut dup = false;
        for ex in &kept {
            if box_iou(ex, &cand) >= 0.78
                || ((ex.x0 - cand.x0).abs() <= 10
                    && (ex.y0 - cand.y0).abs() <= 10
                    && (ex.x1 - cand.x1).abs() <= 10
                    && (ex.y1 - cand.y1).abs() <= 10)
            {
                dup = true;
                break;
            }
        }
        if !dup {
            kept.push(cand);
            if kept.len() >= MAX_CARDS {
                break;
            }
        }
    }

    // Text or row dividers can split a card. Prefer the shared outer
    // baseline only when a separate neighbouring card confirms it.
    let row_cards: Vec<_> = kept.iter().filter(|a| kept.iter().any(|b|
        (a.x1 <= b.x0 || b.x1 <= a.x0) && (a.y0-b.y0).abs()<=3 && (a.y1-b.y1).abs()<=3
    )).cloned().collect();
    kept.retain(|b| !row_cards.iter().any(|a|
        (a.x0-b.x0).abs()<=5 && (a.x1-b.x1).abs()<=5 &&
        b.y0>=a.y0-3 && b.y1<=a.y1+3 && (b.y1-b.y0)+8<a.y1-a.y0 &&
        ((b.y0-a.y0).abs()<=3 || (b.y1-a.y1).abs()<=3)
    ));

    // Reserve slots for whole grid images before filling the budget with
    // contrast-ranked controls. Retain smaller nested cards for Tab/wheel.
    let mut grid = grid_cards::detect(rgba, stride, fw, fh, active);
    if !active() { return Vec::new(); }
    grid.sort_by_key(|b| std::cmp::Reverse((b.x1-b.x0) as i64 * (b.y1-b.y0) as i64));
    grid.truncate(MAX_CARDS);
    kept.retain(|b| {
        // Reject a spurious span between the top of one tile and bottom of
        // another. Real enclosing windows/panels are supplied separately.
        let mut enclosed = 0;
        for a in &grid {
            if box_iou(a, b) >= 0.94 { return false; }
            if (a.x0-b.x0).abs()<=5 && (a.x1-b.x1).abs()<=5 &&
                b.y0<=a.y0+4 && b.y1>=a.y1-4 {
                enclosed += 1;
                if enclosed >= 2 { return false; }
            }
        }
        true
    });
    // 7. Attach each visual card to its topmost enclosing non-monitor window's Z-order
    let top_windows: Vec<&DetectedWindow> = existing_windows
        .iter()
        .filter(|w| w.kind == "window")
        .collect();

    let mut out: Vec<DetectedWindow> = Vec::with_capacity(MAX_CARDS);
    for (b, source) in grid.into_iter().map(|b| (b, "grid"))
        .chain(kept.into_iter().map(|b| (b, "visual"))) {
        if out.len() >= MAX_CARDS { break; }
        let cx = (b.x0 + b.x1) / 2;
        let cy = (b.y0 + b.y1) / 2;

        // Find topmost window covering center
        let owner = top_windows
            .iter()
            .filter(|w| {
                cx >= w.x
                    && cx < w.x + w.width as i32
                    && cy >= w.y
                    && cy < w.y + w.height as i32
            })
            .min_by_key(|w| w.z_order);

        let (z_order, l, t, r, bot) = if let Some(w) = owner {
            let cl = b.x0.max(w.x);
            let ct = b.y0.max(w.y);
            let cr = b.x1.min(w.x + w.width as i32);
            let cb = b.y1.min(w.y + w.height as i32);
            // Skip if practically identical to the enclosing window frame
            let rw = cr - cl;
            let rh = cb - ct;
            if (w.width as i32 - rw).abs() <= 10 && (w.height as i32 - rh).abs() <= 10 {
                continue;
            }
            (w.z_order, cl, ct, cr, cb)
        } else {
            (0, b.x0, b.y0, b.x1, b.y1)
        };

        let rw = r - l;
        let rh = bot - t;
        if rw < 42 || rh < 24 {
            continue;
        }

        out.push(DetectedWindow {
            x: l,
            y: t,
            width: rw as u32,
            height: rh as u32,
            title: "视觉卡片".to_string(),
            kind: "card".to_string(),
            z_order,
            source: source.to_string(),
        });
    }

    out
}

fn recover_cards(rgba: &[u8], stride: usize, w: usize, h: usize, boxes: &mut Vec<RawBox>, active: &dyn Fn() -> bool) {
    let edge = |i: usize, step: usize| {
        let j = i - step;
        rgba[i].abs_diff(rgba[j]) >= 7
            || rgba[i + 1].abs_diff(rgba[j + 1]) >= 7
            || rgba[i + 2].abs_diff(rgba[j + 2]) >= 7
    };
    let mut runs = Vec::<HSeg>::new();
    for y in 1..h {
        if y % 16 == 0 && !active() {return;}
        let mut start = 0;
        for x in (0..w).step_by(3) {
            if edge((y*stride+x)*4,stride*4) {continue;}
            if x >= start+42 && x-start < w*9/10 {
                runs.push(HSeg{y,x0:start,x1:x});
                if runs.len() >= 1800 {break;}
            }
            start=x+3;
        }
        if runs.len() >= 1800 {break;}
    }
    let mut budget = 1600;
    for (i, a) in runs.iter().enumerate() {
        if i%16 == 0 && !active(){return;}
        for b in runs.iter().skip(i+1).take(360) {
            let height=b.y-a.y;
            if height<24 || a.x0.abs_diff(b.x0)>12 || a.x1.abs_diff(b.x1)>12 {continue;}
            if budget==0 {return;}
            budget-=1;
            // Test the straight part of rounded corners, then reject gaps
            // between stacked cards that happen to have the same width.
            let inset=(height/3).min(10);
            let support=|x:usize| {
                // A bottom edge of the previous card must not become this one's top.
                let corner=|y:usize| (x.saturating_sub(5).max(1)..=(x+5).min(w-1))
                    .any(|col|edge((y*stride+col)*4,4));
                if !corner(a.y+4) || !corner(b.y-5) {return false;}
                let mut gap=0;
                let mut hits=0;
                let step=(height/96).max(1);
                let mut count=0;
                for y in (a.y+inset..b.y-inset).step_by(step) {
                    count+=1;
                    if edge((y*stride+x)*4,4) { hits+=1; gap=0; }
                    else { gap+=step; if gap>step.max(4) {return false;} }
                }
                hits*5>=count*4
            };
            let reach=12;
            let Some(left)=(a.x0.saturating_sub(reach).max(1)..=(a.x0+2).min(w-1)).rev().find(|&x|support(x)) else {continue};
            let Some(right)=(a.x1.saturating_sub(3).max(1)..=(a.x1+reach).min(w-1)).find(|&x|support(x)) else {continue};
            if right < left+42 || height > 10*(right-left) || right-left>height*16 {continue;}
            boxes.push(RawBox{x0:left as i32,x1:right as i32,y0:a.y as i32,y1:b.y as i32,score:55.});
        }
    }
}

fn refine_box_1px(
    rgba: &[u8], stride: usize,
    fw: usize,
    fh: usize,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
) -> (i32, i32, i32, i32) {
    let px = |x: usize, y: usize| -> [u8; 3] {
        let i = (y * stride + x) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };

    let h_margin = ((x1.saturating_sub(x0)) / 5).clamp(4, 24);
    let sx0 = (x0 + h_margin).min(fw.saturating_sub(2));
    let sx1 = x1.saturating_sub(h_margin).max(sx0 + 1).min(fw.saturating_sub(1));
    let h_step = ((sx1 - sx0) / 28).max(1);

    let refine_y = |guess: usize| -> usize {
        let lo = guess.saturating_sub(5).max(1);
        let hi = (guess + 5).min(fh.saturating_sub(2));
        let mut best_y = guess.clamp(1, fh.saturating_sub(2));
        let mut best_s = 0u32;
        for y in lo..=hi {
            let mut sum = 0u32;
            let mut x = sx0;
            while x <= sx1 {
                sum += rgb_diff(px(x, y), px(x, y - 1)) as u32;
                x += h_step;
            }
            if sum > best_s {
                best_s = sum;
                best_y = y;
            }
        }
        best_y
    };

    let v_margin = ((y1.saturating_sub(y0)) / 5).clamp(4, 24);
    let sy0 = (y0 + v_margin).min(fh.saturating_sub(2));
    let sy1 = y1.saturating_sub(v_margin).max(sy0 + 1).min(fh.saturating_sub(1));
    let v_step = ((sy1 - sy0) / 28).max(1);

    let refine_x = |guess: usize| -> usize {
        let lo = guess.saturating_sub(5).max(1);
        let hi = (guess + 5).min(fw.saturating_sub(2));
        let mut best_x = guess.clamp(1, fw.saturating_sub(2));
        let mut best_s = 0u32;
        for x in lo..=hi {
            let mut sum = 0u32;
            let mut y = sy0;
            while y <= sy1 {
                sum += rgb_diff(px(x, y), px(x - 1, y)) as u32;
                y += v_step;
            }
            if sum > best_s {
                best_s = sum;
                best_x = x;
            }
        }
        best_x
    };

    let rx0 = refine_x(x0);
    let rx1 = refine_x(x1);
    let ry0 = refine_y(y0);
    let ry1 = refine_y(y1);
    (rx0 as i32, ry0 as i32, rx1 as i32, ry1 as i32)
}

fn box_iou(a: &RawBox, b: &RawBox) -> f32 {
    let ix0 = a.x0.max(b.x0);
    let iy0 = a.y0.max(b.y0);
    let ix1 = a.x1.min(b.x1);
    let iy1 = a.y1.min(b.y1);
    if ix1 <= ix0 || iy1 <= iy0 {
        return 0.0;
    }
    let inter = (ix1 - ix0) as f32 * (iy1 - iy0) as f32;
    let area_a = (a.x1 - a.x0).max(1) as f32 * (a.y1 - a.y0).max(1) as f32;
    let area_b = (b.x1 - b.x0).max(1) as f32 * (b.y1 - b.y0).max(1) as f32;
    inter / (area_a + area_b - inter).max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_rows_and_stacked_previews_on_mixed_surfaces() {
        // Short row, unequal widths, clipped alignment, textured interiors,
        // detached labels and two stacked previews. No full-height gutters.
        for (bg,fg) in [(247,219),(22,52)] {
            let (w,h)=(850,640);
            let mut data=vec![bg;w*h*4];
            let cards=[(32,123,74,90),(123,125,123,88),(259,122,163,90),
                       (630,180,155,110),(632,322,155,160)];
            for (x,y,cw,ch) in cards {
                fill_rounded_rect(&mut data,w,h,x,y,cw,ch,15,[fg;3]);
                for i in 0..cw/8 {
                    fill_rounded_rect(&mut data,w,h,x+4+i*8,y+20,5,ch-40,0,[90,120,154]);
                }
                fill_rounded_rect(&mut data,w,h,x+5,y+ch+7,cw-10,9,0,[130;3]);
            }
            let found=detect_visual_regions(&data,w as u32,h as u32,&[]);
            for (x,y,cw,ch) in cards {
                assert!(found.iter().any(|b| b.source=="grid" && b.x==x as i32 && b.y==y as i32
                    && b.width==cw as u32 && b.height==ch as u32), "missing {x},{y}");
            }
        }
    }

    #[test]
    fn masonry_tiles_survive_dense_controls_and_skip_captions() {
        let (w, h) = (1080, 740);
        for (bg, face) in [(255, 245), (25, 37)] {
            let mut rgba = vec![bg; w * h * 4];
            let mut expected = vec![];
            for col in 0..5 {
                let x = 18 + col * 212;
                let first = 310 + (col % 3) * 26;
                for (y, height) in [(12, first), (first + 48, 674 - first)] {
                    expected.push((x, y, height));
                    fill_rounded_rect(&mut rgba, w, h, x, y, 196, height, 12, [face; 3]);
                    for i in 0..12 {
                        fill_rounded_rect(&mut rgba, w, h, x + 14 + (i % 2)*88,
                            y + 16 + (i / 2)*46, 76, 36, 4, [125; 3]);
                    }
                    fill_rounded_rect(&mut rgba, w, h, x + 5, y + height + 6, 95, 12, 0, [80; 3]);
                }
            }
            let cards = detect_visual_regions(&rgba, w as u32, h as u32, &[]);
            assert!(cards.len() <= 96);
            for (x, y, height) in expected {
                assert!(cards.iter().any(|c| c.source=="grid" && c.x==x as i32 && c.y==y as i32 &&
                    c.width==196 && c.height==height as u32), "missing tile {x},{y} h={height}");
            }
            assert!(cards.iter().any(|c| c.width < 100));
        }
    }

    #[test]
    fn abandoned_scan_stops_between_strips() {
        let polls = std::cell::Cell::new(0);
        let rgba = vec![0; 640 * 480 * 4];
        let regions = detect_visual_regions_while(&rgba, 640, 480, &[], &|| {
            polls.set(polls.get() + 1);
            polls.get() < 4
        });
        assert!(regions.is_empty());
        assert_eq!(polls.get(), 4);
    }

    #[test]
    fn aligned_cards_with_low_contrast_and_internal_divider() {
        let mut rgba = vec![30; 520 * 250 * 4];
        fill_rounded_rect(&mut rgba,520,250,32,54,108,109,8,[100;3]);
        fill_rounded_rect(&mut rgba,520,250,32,110,108,4,0,[255;3]);
        fill_rounded_rect(&mut rgba,520,250,159,54,236,109,8,[44;3]);
        let cards=detect_visual_regions(&rgba,520,250,&[]);
        for x in [32,159] {
            let matched:Vec<_>=cards.iter().filter(|c| (c.x-x).abs()<=2).collect();
            assert_eq!(matched.len(),1);
            assert_eq!(matched[0].height,109);
        }
    }

    #[test]
    fn stacked_outlined_cards_and_short_chat_bubbles() {
        let mut rgba=vec![20;640*420*4];
        for (x,y,w,h) in [(48,80,153,29),(89,130,163,37),(328,48,236,96),(328,156,236,99),(328,267,236,60)] {
            fill_rounded_rect(&mut rgba,640,420,x,y,w,h,8,[35,45,58]);
            if x==328 {fill_rounded_rect(&mut rgba,640,420,x+1,y+1,w-2,h-2,7,[21,22,23]);}
        }
        let cards=detect_visual_regions(&rgba,640,420,&[]);
        for (x,y,h) in [(48,80,29),(89,130,37),(328,48,96),(328,156,99),(328,267,60)] {
            assert!(cards.iter().any(|c|(c.x-x).abs()<=2 && (c.y-y).abs()<=2 && (c.height as i32-h).abs()<=3), "missing {x} {y}");
        }
    }

    fn fill_rounded_rect(
        rgba: &mut [u8],
        fw: usize,
        fh: usize,
        x0: usize,
        y0: usize,
        w: usize,
        h: usize,
        r: usize,
        color: [u8; 3],
    ) {
        let x1 = (x0 + w).min(fw);
        let y1 = (y0 + h).min(fh);
        for y in y0..y1 {
            for x in x0..x1 {
                let mut inside = true;
                if r > 0 {
                    let lx = if x < x0 + r {
                        (x0 + r - x) as f32
                    } else if x >= x1.saturating_sub(r) {
                        (x + 1 - x1.saturating_sub(r)) as f32
                    } else {
                        0.0
                    };
                    let ly = if y < y0 + r {
                        (y0 + r - y) as f32
                    } else if y >= y1.saturating_sub(r) {
                        (y + 1 - y1.saturating_sub(r)) as f32
                    } else {
                        0.0
                    };
                    if lx > 0.0 && ly > 0.0 && (lx * lx + ly * ly) > (r as f32 * r as f32) {
                        inside = false;
                    }
                }
                if inside {
                    let i = (y * fw + x) * 4;
                    rgba[i] = color[0];
                    rgba[i + 1] = color[1];
                    rgba[i + 2] = color[2];
                    rgba[i + 3] = 255;
                }
            }
        }
    }

    #[test]
    fn test_visual_regions_detects_new_tab_rounded_cards_with_1px_accuracy() {
        let fw = 1280usize;
        let fh = 720usize;
        let mut rgba = vec![0u8; fw * fh * 4];

        // Smooth sky-to-grass wallpaper gradient (similar to user's browser new-tab page)
        for y in 0..fh {
            let t = y as f32 / fh as f32;
            let r = (34.0 + 36.0 * t) as u8;
            let g = (105.0 + 32.0 * t) as u8;
            let b = (142.0 - 92.0 * t) as u8;
            for x in 0..fw {
                let i = (y * fw + x) * 4;
                rgba[i] = r;
                rgba[i + 1] = g;
                rgba[i + 2] = b;
                rgba[i + 3] = 255;
            }
        }

        // 3 rounded dashboard cards (dark frosted, light calendar, dark stock card) + search pill
        let expected = [
            (410usize, 190usize, 460usize, 44usize, 14usize, [195, 206, 214]), // Search pill
            (220, 340, 170, 175, 14, [24, 34, 52]),                          // Dark card 1
            (420, 340, 260, 175, 14, [246, 248, 250]),                       // White calendar card
            (710, 340, 210, 175, 14, [30, 36, 48]),                          // Dark card 2
        ];

        for &(x, y, w, h, rad, col) in &expected {
            fill_rounded_rect(&mut rgba, fw, fh, x, y, w, h, rad, col);
        }

        let parent_win = vec![DetectedWindow {
            x: 0,
            y: 0,
            width: fw as u32,
            height: fh as u32,
            title: "Chrome".to_string(),
            kind: "window".to_string(),
            z_order: 0,
            source: "win32".to_string(),
        }];

        let start = std::time::Instant::now();
        let found = detect_visual_regions(&rgba, fw as u32, fh as u32, &parent_win);
        let elapsed_ms = start.elapsed().as_millis();
        println!("VISUAL DETECTOR: found={} regions in {}ms", found.len(), elapsed_ms);
        for r in &found {
            println!("  card ({},{}) {}x{}", r.x, r.y, r.width, r.height);
        }

        // Debug builds and parallel unit tests are not representative of the shipping binary.
        // Keep the same 80ms budget on optimized builds, and always check coordinates.
        #[cfg(not(debug_assertions))]
        assert!(elapsed_ms < 80, "visual detector must be fast, got {elapsed_ms}ms");

        for &(ex, ey, ew, eh, _, _) in &expected {
            let matched = found.iter().any(|r| {
                (r.x - ex as i32).abs() <= 4
                    && (r.y - ey as i32).abs() <= 4
                    && (r.width as i32 - ew as i32).abs() <= 6
                    && (r.height as i32 - eh as i32).abs() <= 6
            });
            assert!(
                matched,
                "Expected rounded card ({ex},{ey}) {ew}x{eh} to be detected cleanly"
            );
        }

        // Also verify ROI cursor-priority sub-rect scanner returns identical global coordinates!
        let roi_found = detect_visual_regions_in_rect_while(
            &rgba,
            fw as u32,
            fh as u32,
            (380, 170, 560, 380),
            &parent_win,
            &|| true,
        );
        for &(ex, ey, ew, eh, _, _) in &expected[2..4] {
            assert!(
                roi_found.iter().any(|r| {
                    (r.x - ex as i32).abs() <= 4
                        && (r.y - ey as i32).abs() <= 4
                        && (r.width as i32 - ew as i32).abs() <= 6
                        && (r.height as i32 - eh as i32).abs() <= 6
                }),
                "ROI visual detector must preserve global coordinates for ({ex},{ey})"
            );
        }
    }
}
