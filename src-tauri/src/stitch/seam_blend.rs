use crate::stitch::{
    compute_center_priority, is_in_exclude_rect, local_detail_1px, AcceptedFrame, SHARP_CELL,
};
use std::collections::{HashMap, VecDeque};

const BLOCK_G: usize = 32;
const FALLBACK_LABEL: u16 = u16::MAX;
const SEAM_HALF_W: usize = 12;

#[derive(Clone, Copy)]
struct BlockCand {
    fi: u16,
    data_cost: f32,
}

#[derive(Clone, Copy, Default)]
struct RegionAdjust {
    dx: i32,
    dy: i32,
    bias_r: f32,
    bias_g: f32,
    bias_b: f32,
}

#[derive(Clone, Copy, Default)]
struct FallbackObs {
    r: u8,
    g: u8,
    b: u8,
    detail: u16,
    weight: u32,
}

#[inline]
fn sample_frame_rgb_clamped(
    f: &AcceptedFrame,
    rw: usize,
    rh: usize,
    min_x: i32,
    min_y: i32,
    cx: usize,
    cy: usize,
    adj: RegionAdjust,
) -> Option<[u8; 3]> {
    let sx = (cx as i32) - (f.gx - min_x) + adj.dx;
    let sy = (cy as i32) - (f.gy - min_y) + adj.dy;
    if sx < 0 || sy < 0 || sx >= rw as i32 || sy >= rh as i32 {
        return None;
    }
    let o = ((sy as usize) * rw + (sx as usize)) * 4;
    let r = (f.rgba[o] as f32 + adj.bias_r).round().clamp(0.0, 255.0) as u8;
    let g = (f.rgba[o + 1] as f32 + adj.bias_g).round().clamp(0.0, 255.0) as u8;
    let b = (f.rgba[o + 2] as f32 + adj.bias_b).round().clamp(0.0, 255.0) as u8;
    Some([r, g, b])
}

#[inline]
fn sample_frame_raw_rgb(
    f: &AcceptedFrame,
    rw: usize,
    rh: usize,
    min_x: i32,
    min_y: i32,
    cx: usize,
    cy: usize,
    ox: i32,
    oy: i32,
) -> Option<[i32; 3]> {
    let sx = (cx as i32) - (f.gx - min_x) + ox;
    let sy = (cy as i32) - (f.gy - min_y) + oy;
    if sx < 0 || sy < 0 || sx >= rw as i32 || sy >= rh as i32 {
        return None;
    }
    let o = ((sy as usize) * rw + (sx as usize)) * 4;
    Some([f.rgba[o] as i32, f.rgba[o + 1] as i32, f.rgba[o + 2] as i32])
}

#[inline]
fn frame_clean_at(
    f: &AcceptedFrame,
    rw: usize,
    rh: usize,
    dw: usize,
    dh: usize,
    min_x: i32,
    min_y: i32,
    cx: usize,
    cy: usize,
    static_mask: &[bool],
) -> bool {
    let sx = (cx as i32) - (f.gx - min_x);
    let sy = (cy as i32) - (f.gy - min_y);
    if sx < 0 || sy < 0 || sx >= rw as i32 || sy >= rh as i32 {
        return false;
    }
    let sxu = sx as usize;
    let syu = sy as usize;
    if is_in_exclude_rect(sxu, syu, f.exclude_rect) {
        return false;
    }
    let ds_x = (sxu / 4).min(dw - 1);
    let ds_y = (syu / 4).min(dh - 1);
    !static_mask[ds_y * dw + ds_x]
}

#[inline]
fn frame_grad_at(
    f: &AcceptedFrame,
    rw: usize,
    rh: usize,
    min_x: i32,
    min_y: i32,
    cx: usize,
    cy: usize,
    ox: i32,
    oy: i32,
) -> f32 {
    let sx = (cx as i32) - (f.gx - min_x) + ox;
    let sy = (cy as i32) - (f.gy - min_y) + oy;
    if sx < 0 || sy < 0 || sx >= rw as i32 || sy >= rh as i32 {
        return 0.0;
    }
    local_detail_1px(&f.rgba, rw, rh, sx as usize, sy as usize) as f32
}

fn frame_covers_block_clean(
    f: &AcceptedFrame,
    rw: usize,
    rh: usize,
    dw: usize,
    dh: usize,
    min_x: i32,
    min_y: i32,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    static_mask: &[bool],
) -> bool {
    let fx0 = (f.gx - min_x) as usize;
    let fy0 = (f.gy - min_y) as usize;
    if x0 < fx0 || y0 < fy0 || x1 > fx0 + rw || y1 > fy0 + rh {
        return false;
    }
    let sx0 = x0 - fx0;
    let sy0 = y0 - fy0;
    let sx1 = x1 - fx0;
    let sy1 = y1 - fy0;

    if let Some((ex, ey, ew, eh)) = f.exclude_rect {
        if sx1 > ex && sx0 < ex + ew && sy1 > ey && sy0 < ey + eh {
            return false;
        }
    }

    let ds_x0 = sx0 / 4;
    let ds_y0 = sy0 / 4;
    let ds_x1 = ((sx1.saturating_sub(1)) / 4).min(dw - 1);
    let ds_y1 = ((sy1.saturating_sub(1)) / 4).min(dh - 1);
    for dy in ds_y0..=ds_y1 {
        let row = dy * dw;
        for dx in ds_x0..=ds_x1 {
            if static_mask[row + dx] {
                return false;
            }
        }
    }
    true
}

/// Pairwise smoothness energy along a shared block border between two candidate frames `fa != fb`.
/// Strongly penalizes cutting across high-gradient roads/text or dynamic POI label mismatches!
fn pairwise_border_cost(
    frames: &[AcceptedFrame],
    rw: usize,
    rh: usize,
    min_x: i32,
    min_y: i32,
    cw: usize,
    ch: usize,
    bx: usize,
    by: usize,
    nbx: usize,
    nby: usize,
    fa: u16,
    fb: u16,
) -> f32 {
    if fa == fb || fa == FALLBACK_LABEL || fb == FALLBACK_LABEL {
        return 0.0;
    }
    let f_a = &frames[fa as usize];
    let f_b = &frames[fb as usize];

    let mut diff_sum = 0.0f32;
    let mut grad_sum = 0.0f32;
    let mut max_diff = 0.0f32;
    let mut max_grad = 0.0f32;
    let mut cnt = 0usize;

    if bx != nbx {
        // Vertical shared boundary (sample every 2px so no text glyph or thin road slips through)
        let x_edge = (bx.max(nbx) * BLOCK_G).min(cw.saturating_sub(1));
        let y0 = by * BLOCK_G;
        let y1 = (y0 + BLOCK_G).min(ch);
        let mut y = y0 + 1;
        while y < y1 {
            if let (Some(ca), Some(cb)) = (
                sample_frame_raw_rgb(f_a, rw, rh, min_x, min_y, x_edge, y, 0, 0),
                sample_frame_raw_rgb(f_b, rw, rh, min_x, min_y, x_edge, y, 0, 0),
            ) {
                let l1 = ((ca[0] - cb[0]).abs() + (ca[1] - cb[1]).abs() + (ca[2] - cb[2]).abs()) as f32 / 3.0;
                let ga = frame_grad_at(f_a, rw, rh, min_x, min_y, x_edge, y, 0, 0) * 0.25;
                let gb = frame_grad_at(f_b, rw, rh, min_x, min_y, x_edge, y, 0, 0) * 0.25;
                let g = (ga + gb).min(120.0);
                let d = l1.min(120.0);
                diff_sum += d;
                grad_sum += g;
                if d > max_diff { max_diff = d; }
                if g > max_grad { max_grad = g; }
                cnt += 1;
            }
            y += 2;
        }
    } else {
        // Horizontal shared boundary
        let y_edge = (by.max(nby) * BLOCK_G).min(ch.saturating_sub(1));
        let x0 = bx * BLOCK_G;
        let x1 = (x0 + BLOCK_G).min(cw);
        let mut x = x0 + 1;
        while x < x1 {
            if let (Some(ca), Some(cb)) = (
                sample_frame_raw_rgb(f_a, rw, rh, min_x, min_y, x, y_edge, 0, 0),
                sample_frame_raw_rgb(f_b, rw, rh, min_x, min_y, x, y_edge, 0, 0),
            ) {
                let l1 = ((ca[0] - cb[0]).abs() + (ca[1] - cb[1]).abs() + (ca[2] - cb[2]).abs()) as f32 / 3.0;
                let ga = frame_grad_at(f_a, rw, rh, min_x, min_y, x, y_edge, 0, 0) * 0.25;
                let gb = frame_grad_at(f_b, rw, rh, min_x, min_y, x, y_edge, 0, 0) * 0.25;
                let g = (ga + gb).min(120.0);
                let d = l1.min(120.0);
                diff_sum += d;
                grad_sum += g;
                if d > max_diff { max_diff = d; }
                if g > max_grad { max_grad = g; }
                cnt += 1;
            }
            x += 2;
        }
    }

    if cnt == 0 {
        260.0
    } else {
        let avg_diff = diff_sum / cnt as f32;
        let avg_grad = grad_sum / cnt as f32;
        // Peak (max_diff / max_grad) ensures cutting across a single 14px text glyph or thin road is heavily penalized!
        180.0 + 5.0 * avg_diff + 6.0 * avg_grad + 3.5 * max_diff + 3.0 * max_grad
    }
}

/// Experimental v2.3.0 Panorama Compositor:
/// 1. 32x32 block-level multi-frame outlier rejection + quality scoring;
/// 2. 6-pass edge-aware ICM MRF label smoothing (keeps 150px+ text labels & roads inside ONE frame);
/// 3. Connected-region BFS local ±2px micro-alignment + clamped RGB seam gain compensation;
/// 4. Continuous DP minimum-error low-gradient seam routing + 3px cosine seam feathering;
/// 5. Automatic per-pixel majority-consensus fallback on any cell without clean single-frame coverage.
///
/// Returns `(out_rgba, invalid_px, pixel_owner_frame)` where `pixel_owner_frame` records which
/// source frame produced each pixel (`u16::MAX` = fallback/empty) for quantitative seam-vs-text benchmarks.
pub(crate) fn composite_pan2d_block_seam(
    frames: &[AcceptedFrame],
    rw: usize,
    rh: usize,
    dw: usize,
    dh: usize,
    final_static_mask: &[bool],
    frame_sharps: &[Vec<u16>],
    min_x: i32,
    min_y: i32,
    cw: usize,
    ch: usize,
) -> (Vec<u8>, Vec<u8>, Vec<u16>) {
    let gw = (cw + BLOCK_G - 1) / BLOCK_G;
    let gh = (ch + BLOCK_G - 1) / BLOCK_G;
    let cells_x = (rw + SHARP_CELL - 1) / SHARP_CELL;

    // ---- Stage 1: Per-block candidate discovery & outlier-filtered data cost ----
    let mut block_cands: Vec<Vec<BlockCand>> = vec![Vec::new(); gw * gh];
    let mut labels = vec![FALLBACK_LABEL; gw * gh];

    for by in 0..gh {
        let y0 = by * BLOCK_G;
        let y1 = (y0 + BLOCK_G).min(ch);
        for bx in 0..gw {
            let x0 = bx * BLOCK_G;
            let x1 = (x0 + BLOCK_G).min(cw);

            let mut clean_fis: Vec<usize> = Vec::new();
            for (fi, f) in frames.iter().enumerate() {
                if frame_covers_block_clean(
                    f,
                    rw,
                    rh,
                    dw,
                    dh,
                    min_x,
                    min_y,
                    x0,
                    y0,
                    x1,
                    y1,
                    final_static_mask,
                ) {
                    clean_fis.push(fi);
                }
            }

            if clean_fis.is_empty() {
                continue;
            }

            // Sample up to 16 points inside this block for fast block-level outlier consensus
            let mut sample_pts: [(usize, usize); 16] = [(0, 0); 16];
            let mut n_pts = 0usize;
            let step_y = ((y1 - y0) / 4).max(1);
            let step_x = ((x1 - x0) / 4).max(1);
            let mut sy = y0 + step_y / 2;
            while sy < y1 && n_pts < 16 {
                let mut sx = x0 + step_x / 2;
                while sx < x1 && n_pts < 16 {
                    sample_pts[n_pts] = (sx, sy);
                    n_pts += 1;
                    sx += step_x;
                }
                sy += step_y;
            }

            let k = clean_fis.len();
            let mut samples: Vec<[[i32; 3]; 16]> = vec![[[0; 3]; 16]; k];
            let mut details: Vec<f32> = vec![0.0; k];
            for (ci, &fi) in clean_fis.iter().enumerate() {
                let f = &frames[fi];
                let mut d_sum = 0.0f32;
                for p in 0..n_pts {
                    let (px, py) = sample_pts[p];
                    if let Some(rgb) = sample_frame_raw_rgb(f, rw, rh, min_x, min_y, px, py, 0, 0) {
                        samples[ci][p] = rgb;
                    }
                    d_sum += frame_grad_at(f, rw, rh, min_x, min_y, px, py, 0, 0);
                }
                details[ci] = if n_pts > 0 { d_sum / n_pts as f32 } else { 0.0 };
            }

            // Multi-frame block-level consensus voting (rejects hover popups & half-loaded tiles!)
            let mut sup_cnt = vec![1usize; k];
            let mut max_sup = 1usize;
            if k >= 3 && n_pts >= 4 {
                for a in 0..k {
                    let mut cnt = 1usize;
                    for b in 0..k {
                        if a == b {
                            continue;
                        }
                        let mut agree = 0usize;
                        for p in 0..n_pts {
                            let l1 = (samples[a][p][0] - samples[b][p][0]).abs()
                                + (samples[a][p][1] - samples[b][p][1]).abs()
                                + (samples[a][p][2] - samples[b][p][2]).abs();
                            if l1 <= 28 {
                                agree += 1;
                            }
                        }
                        if agree * 100 >= n_pts * 68 {
                            cnt += 1;
                        }
                    }
                    sup_cnt[a] = cnt;
                    if cnt > max_sup {
                        max_sup = cnt;
                    }
                }
            }

            let mid_x = (x0 + x1) / 2;
            let mid_y = (y0 + y1) / 2;
            let mut cands = Vec::with_capacity(k);
            for (ci, &fi) in clean_fis.iter().enumerate() {
                let f = &frames[fi];
                let sx_m = mid_x - (f.gx - min_x) as usize;
                let sy_m = mid_y - (f.gy - min_y) as usize;
                let prio = compute_center_priority(sx_m, sy_m, rw, rh) as f32;
                let sharp = frame_sharps[fi][(sy_m / SHARP_CELL) * cells_x + (sx_m / SHARP_CELL)] as f32;

                let mut outlier_pen = 0.0f32;
                if k >= 3 && max_sup >= 2 && sup_cnt[ci] < max_sup {
                    // Strongly reject single-frame outliers (hover popups / half-loaded grey tiles)
                    outlier_pen = 6500.0;
                } else if k == 2 {
                    let other = 1 - ci;
                    // In 2-frame overlap, if one block is completely flat (unloaded tile) and other has detail
                    if details[ci] < 1.5 && details[other] >= 6.0 {
                        outlier_pen = 4200.0;
                    }
                }

                let prio_cost = (255.0 - prio) * 1.15;
                let stab_cost = if f.is_stable { 0.0 } else { 180.0 };
                let sharp_cost = -(sharp.min(24.0)) * 2.5;
                let data_cost = outlier_pen + prio_cost + stab_cost + sharp_cost;

                cands.push(BlockCand {
                    fi: fi as u16,
                    data_cost,
                });
            }

            cands.sort_by(|a, b| a.data_cost.partial_cmp(&b.data_cost).unwrap_or(std::cmp::Ordering::Equal));
            labels[by * gw + bx] = cands[0].fi;
            block_cands[by * gw + bx] = cands;
        }
    }

    // ---- Stage 2: 6-pass Edge-Aware ICM MRF Label Smoothing ----
    for iter in 0..6 {
        let rev = iter % 2 == 1;
        for yi in 0..gh {
            let by = if rev { gh - 1 - yi } else { yi };
            for xi in 0..gw {
                let bx = if rev { gw - 1 - xi } else { xi };
                let idx = by * gw + bx;
                let cands = &block_cands[idx];
                if cands.len() <= 1 {
                    continue;
                }

                let mut best_fi = labels[idx];
                let mut best_energy = f32::INFINITY;

                for c in cands {
                    let mut e = c.data_cost;
                    if bx > 0 {
                        e += pairwise_border_cost(
                            frames, rw, rh, min_x, min_y, cw, ch, bx, by, bx - 1, by, c.fi,
                            labels[idx - 1],
                        );
                    }
                    if bx + 1 < gw {
                        e += pairwise_border_cost(
                            frames, rw, rh, min_x, min_y, cw, ch, bx, by, bx + 1, by, c.fi,
                            labels[idx + 1],
                        );
                    }
                    if by > 0 {
                        e += pairwise_border_cost(
                            frames, rw, rh, min_x, min_y, cw, ch, bx, by, bx, by - 1, c.fi,
                            labels[idx - gw],
                        );
                    }
                    if by + 1 < gh {
                        e += pairwise_border_cost(
                            frames, rw, rh, min_x, min_y, cw, ch, bx, by, bx, by + 1, c.fi,
                            labels[idx + gw],
                        );
                    }
                    if e < best_energy {
                        best_energy = e;
                        best_fi = c.fi;
                    }
                }
                labels[idx] = best_fi;
            }
        }
    }

    // ---- Stage 3: Connected-Region Labeling + BFS Local ±2px Micro-Align + Seam Gain Compensation ----
    let mut reg_id = vec![u32::MAX; gw * gh];
    let mut reg_frame: Vec<u16> = Vec::new();
    let mut reg_size: Vec<usize> = Vec::new();
    let mut bfs_q: VecDeque<(usize, usize)> = VecDeque::new();

    for by in 0..gh {
        for bx in 0..gw {
            let idx = by * gw + bx;
            let lbl = labels[idx];
            if lbl == FALLBACK_LABEL || reg_id[idx] != u32::MAX {
                continue;
            }
            let rid = reg_frame.len() as u32;
            reg_frame.push(lbl);
            reg_id[idx] = rid;
            let mut sz = 0usize;
            bfs_q.push_back((bx, by));
            while let Some((x, y)) = bfs_q.pop_front() {
                sz += 1;
                let dirs: [(isize, isize); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
                for (dx, dy) in dirs {
                    let nx = x as isize + dx;
                    let ny = y as isize + dy;
                    if nx < 0 || ny < 0 || nx >= gw as isize || ny >= gh as isize {
                        continue;
                    }
                    let nidx = (ny as usize) * gw + (nx as usize);
                    if reg_id[nidx] == u32::MAX && labels[nidx] == lbl {
                        reg_id[nidx] = rid;
                        bfs_q.push_back((nx as usize, ny as usize));
                    }
                }
            }
            reg_size.push(sz);
        }
    }

    // Collect shared boundary sample points between adjacent regions
    let mut reg_borders: HashMap<(u32, u32), Vec<(usize, usize)>> = HashMap::new();
    for by in 0..gh {
        for bx in 0..gw {
            let ra = reg_id[by * gw + bx];
            if ra == u32::MAX {
                continue;
            }
            if bx + 1 < gw {
                let rb = reg_id[by * gw + bx + 1];
                if rb != u32::MAX && rb != ra {
                    let x_edge = ((bx + 1) * BLOCK_G).min(cw.saturating_sub(1));
                    let y0 = by * BLOCK_G;
                    let y1 = (y0 + BLOCK_G).min(ch);
                    let entry_ab = reg_borders.entry((ra, rb)).or_default();
                    let mut y = y0 + 4;
                    while y < y1 {
                        entry_ab.push((x_edge, y));
                        y += 8;
                    }
                    let entry_ba = reg_borders.entry((rb, ra)).or_default();
                    let mut y = y0 + 4;
                    while y < y1 {
                        entry_ba.push((x_edge, y));
                        y += 8;
                    }
                }
            }
            if by + 1 < gh {
                let rb = reg_id[(by + 1) * gw + bx];
                if rb != u32::MAX && rb != ra {
                    let y_edge = ((by + 1) * BLOCK_G).min(ch.saturating_sub(1));
                    let x0 = bx * BLOCK_G;
                    let x1 = (x0 + BLOCK_G).min(cw);
                    let entry_ab = reg_borders.entry((ra, rb)).or_default();
                    let mut x = x0 + 4;
                    while x < x1 {
                        entry_ab.push((x, y_edge));
                        x += 8;
                    }
                    let entry_ba = reg_borders.entry((rb, ra)).or_default();
                    let mut x = x0 + 4;
                    while x < x1 {
                        entry_ba.push((x, y_edge));
                        x += 8;
                    }
                }
            }
        }
    }

    let num_regs = reg_frame.len();
    let mut reg_adj = vec![RegionAdjust::default(); num_regs];
    let mut reg_visited = vec![false; num_regs];

    // Anchor largest region first, then BFS-align all touching regions (handles disconnected components too)
    let mut order: Vec<usize> = (0..num_regs).collect();
    order.sort_by(|&a, &b| reg_size[b].cmp(&reg_size[a]));

    let mut reg_q: VecDeque<usize> = VecDeque::new();
    for start_r in order {
        if reg_visited[start_r] {
            continue;
        }
        reg_visited[start_r] = true;
        reg_q.push_back(start_r);

        while let Some(parent) = reg_q.pop_front() {
            let pa_fi = reg_frame[parent] as usize;
            let pa_adj = reg_adj[parent];

            // Find unvisited neighbors sorted by longest shared border
            let mut neighbors: Vec<(usize, usize)> = Vec::new();
            for (&(ra, rb), pts) in &reg_borders {
                if ra as usize == parent && !reg_visited[rb as usize] {
                    neighbors.push((rb as usize, pts.len()));
                }
            }
            // HashMap iteration order must not decide equal-length borders.
            neighbors.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

            for (child, _) in neighbors {
                if reg_visited[child] {
                    continue;
                }
                reg_visited[child] = true;
                let ch_fi = reg_frame[child] as usize;
                let Some(pts) = reg_borders.get(&(parent as u32, child as u32)) else {
                    reg_q.push_back(child);
                    continue;
                };

                // 3a. Local ±2px Micro-Alignment minimizing truncated RGB L1 MAD along the shared border.
                // Prefer zero relative shift (0, 0) on ties/flat borders so flat seams NEVER drift by (-2, -2)!
                let mut best_dx = pa_adj.dx.clamp(-2, 2);
                let mut best_dy = pa_adj.dy.clamp(-2, 2);
                let step_p = (pts.len() / 64).max(1);

                let eval_border_mad = |cand_dx: i32, cand_dy: i32| -> Option<f32> {
                    let mut sum = 0.0f32;
                    let mut n = 0usize;
                    for &(px, py) in pts.iter().step_by(step_p) {
                        for &(sx_o, sy_o) in &[(0isize, 0isize), (-4, 0), (4, 0), (0, -4), (0, 4)] {
                            let qx = (px as isize + sx_o).clamp(0, cw.saturating_sub(1) as isize) as usize;
                            let qy = (py as isize + sy_o).clamp(0, ch.saturating_sub(1) as isize) as usize;
                            if let (Some(ca), Some(cb)) = (
                                sample_frame_raw_rgb(
                                    &frames[pa_fi], rw, rh, min_x, min_y, qx, qy, pa_adj.dx, pa_adj.dy,
                                ),
                                sample_frame_raw_rgb(
                                    &frames[ch_fi], rw, rh, min_x, min_y, qx, qy, cand_dx, cand_dy,
                                ),
                            ) {
                                let l1 = ((ca[0] - cb[0]).abs()
                                    + (ca[1] - cb[1]).abs()
                                    + (ca[2] - cb[2]).abs()) as f32
                                    / 3.0;
                                sum += l1.min(36.0);
                                n += 1;
                            }
                        }
                    }
                    if n >= 12 {
                        Some(sum / n as f32)
                    } else {
                        None
                    }
                };

                let zero_mad = eval_border_mad(best_dx, best_dy).unwrap_or(f32::INFINITY);
                let mut best_score = zero_mad;
                for oy in -2i32..=2 {
                    for ox in -2i32..=2 {
                        if ox == 0 && oy == 0 {
                            continue;
                        }
                        let cand_dx = (pa_adj.dx + ox).clamp(-2, 2);
                        let cand_dy = (pa_adj.dy + oy).clamp(-2, 2);
                        if let Some(mad) = eval_border_mad(cand_dx, cand_dy) {
                            let pen = (ox.abs() + oy.abs()) as f32 * 0.45;
                            // Only accept non-zero micro-shift when it clearly improves border alignment!
                            if mad + pen < best_score && mad + 0.8 < zero_mad {
                                best_score = mad + pen;
                                best_dx = cand_dx;
                                best_dy = cand_dy;
                            }
                        }
                    }
                }

                // 3b. Clamped RGB Gain/Bias Compensation on low-gradient inlier border pixels
                let mut dr_sum = 0.0f32;
                let mut dg_sum = 0.0f32;
                let mut db_sum = 0.0f32;
                let mut inl_n = 0usize;
                for &(px, py) in pts.iter().step_by(step_p) {
                    let ga = frame_grad_at(&frames[pa_fi], rw, rh, min_x, min_y, px, py, pa_adj.dx, pa_adj.dy);
                    let gb = frame_grad_at(&frames[ch_fi], rw, rh, min_x, min_y, px, py, best_dx, best_dy);
                    if ga > 24.0 || gb > 24.0 {
                        continue;
                    }
                    if let (Some(ca), Some(cb)) = (
                        sample_frame_rgb_clamped(&frames[pa_fi], rw, rh, min_x, min_y, px, py, pa_adj),
                        sample_frame_raw_rgb(&frames[ch_fi], rw, rh, min_x, min_y, px, py, best_dx, best_dy),
                    ) {
                        let dr = ca[0] as f32 - cb[0] as f32;
                        let dg = ca[1] as f32 - cb[1] as f32;
                        let db = ca[2] as f32 - cb[2] as f32;
                        if dr.abs() + dg.abs() + db.abs() <= 45.0 {
                            dr_sum += dr;
                            dg_sum += dg;
                            db_sum += db;
                            inl_n += 1;
                        }
                    }
                }

                let (bias_r, bias_g, bias_b) = if inl_n >= 6 {
                    (
                        (dr_sum / inl_n as f32).clamp(-10.0, 10.0),
                        (dg_sum / inl_n as f32).clamp(-10.0, 10.0),
                        (db_sum / inl_n as f32).clamp(-10.0, 10.0),
                    )
                } else {
                    (0.0, 0.0, 0.0)
                };

                reg_adj[child] = RegionAdjust {
                    dx: best_dx,
                    dy: best_dy,
                    bias_r,
                    bias_g,
                    bias_b,
                };
                reg_q.push_back(child);
            }
        }
    }

    // ---- Stage 4a: Base Render (coherent single-frame blocks + per-pixel consensus fallback) ----
    let mut out_rgba = vec![0u8; cw * ch * 4];
    let mut invalid_px = vec![1u8; cw * ch];
    let mut owner_frame = vec![FALLBACK_LABEL; cw * ch];
    for px in out_rgba.chunks_exact_mut(4) {
        px[0] = 15;
        px[1] = 23;
        px[2] = 42;
        px[3] = 255;
    }

    let src_stride = rw * 4;
    let dst_stride = cw * 4;

    for by in 0..gh {
        let y0 = by * BLOCK_G;
        let y1 = (y0 + BLOCK_G).min(ch);
        for bx in 0..gw {
            let x0 = bx * BLOCK_G;
            let x1 = (x0 + BLOCK_G).min(cw);
            let bidx = by * gw + bx;
            let lbl = labels[bidx];

            if lbl != FALLBACK_LABEL {
                let rid = reg_id[bidx] as usize;
                let adj = reg_adj[rid];
                let f = &frames[lbl as usize];
                for cy in y0..y1 {
                    let d_row = cy * dst_stride;
                    for cx in x0..x1 {
                        if let Some(rgb) = sample_frame_rgb_clamped(f, rw, rh, min_x, min_y, cx, cy, adj) {
                            let d_idx = d_row + cx * 4;
                            out_rgba[d_idx] = rgb[0];
                            out_rgba[d_idx + 1] = rgb[1];
                            out_rgba[d_idx + 2] = rgb[2];
                            out_rgba[d_idx + 3] = 255;
                            invalid_px[cy * cw + cx] = 0;
                            owner_frame[cy * cw + cx] = lbl;
                        }
                    }
                }
            } else {
                // Automatic Fallback: Majority-First Per-Pixel Consensus inside partially-covered cells
                for cy in y0..y1 {
                    let d_row = cy * dst_stride;
                    for cx in x0..x1 {
                        let mut obs = [FallbackObs::default(); 48];
                        let mut count = 0usize;
                        for (fi, f) in frames.iter().enumerate() {
                            if !frame_clean_at(f, rw, rh, dw, dh, min_x, min_y, cx, cy, final_static_mask) {
                                continue;
                            }
                            let sx = cx - (f.gx - min_x) as usize;
                            let sy = cy - (f.gy - min_y) as usize;
                            let prio = compute_center_priority(sx, sy, rw, rh) as u32;
                            let sharp = frame_sharps[fi][(sy / SHARP_CELL) * cells_x + (sx / SHARP_CELL)] as u32;
                            let detail = local_detail_1px(&f.rgba, rw, rh, sx, sy);
                            let sharp_mult = if sharp <= 3 { 1 } else { 2 };
                            let stab_mult = if f.is_stable { 3 } else { 1 };
                            let weight = prio.max(1) * sharp_mult * stab_mult;
                            let s_idx = sy * src_stride + sx * 4;
                            if count < obs.len() {
                                obs[count] = FallbackObs {
                                    r: f.rgba[s_idx],
                                    g: f.rgba[s_idx + 1],
                                    b: f.rgba[s_idx + 2],
                                    detail,
                                    weight,
                                };
                                count += 1;
                            }
                        }
                        if count == 0 {
                            continue;
                        }
                        let winner = if count == 1 {
                            obs[0]
                        } else if count == 2 {
                            let l1 = (obs[0].r as i32 - obs[1].r as i32).abs()
                                + (obs[0].g as i32 - obs[1].g as i32).abs()
                                + (obs[0].b as i32 - obs[1].b as i32).abs();
                            if l1 > 20 {
                                if obs[0].detail <= 2 && obs[1].detail >= 6 {
                                    obs[1]
                                } else if obs[1].detail <= 2 && obs[0].detail >= 6 {
                                    obs[0]
                                } else if obs[0].weight >= obs[1].weight {
                                    obs[0]
                                } else {
                                    obs[1]
                                }
                            } else if obs[0].weight >= obs[1].weight {
                                obs[0]
                            } else {
                                obs[1]
                            }
                        } else {
                            let mut best_i = 0usize;
                            let mut best_sup_cnt = 0usize;
                            let mut best_sup_w = 0u64;
                            let mut best_w = 0u32;
                            for i in 0..count {
                                let oi = obs[i];
                                let mut sc = 0usize;
                                let mut sw = 0u64;
                                for j in 0..count {
                                    let oj = obs[j];
                                    let l1 = (oi.r as i32 - oj.r as i32).abs()
                                        + (oi.g as i32 - oj.g as i32).abs()
                                        + (oi.b as i32 - oj.b as i32).abs();
                                    if l1 <= 20 {
                                        sc += 1;
                                        sw += oj.weight as u64;
                                    }
                                }
                                if (sc, sw, oi.weight) > (best_sup_cnt, best_sup_w, best_w) {
                                    best_sup_cnt = sc;
                                    best_sup_w = sw;
                                    best_w = oi.weight;
                                    best_i = i;
                                }
                            }
                            obs[best_i]
                        };
                        let d_idx = d_row + cx * 4;
                        out_rgba[d_idx] = winner.r;
                        out_rgba[d_idx + 1] = winner.g;
                        out_rgba[d_idx + 2] = winner.b;
                        out_rgba[d_idx + 3] = 255;
                        invalid_px[cy * cw + cx] = 0;
                    }
                }
            }
        }
    }

    // ---- Stage 4b: Continuous DP Minimum-Error Low-Gradient Seam Routing + 3px Cosine Feather ----
    let strip_w = SEAM_HALF_W * 2 + 1;

    // 1. Vertical seam runs between adjacent horizontal regions
    for bx in 0..gw.saturating_sub(1) {
        let mut by = 0usize;
        while by < gh {
            let rl = reg_id[by * gw + bx];
            let rr = reg_id[by * gw + bx + 1];
            if rl == u32::MAX || rr == u32::MAX || rl == rr {
                by += 1;
                continue;
            }
            let by_start = by;
            while by < gh && reg_id[by * gw + bx] == rl && reg_id[by * gw + bx + 1] == rr {
                by += 1;
            }
            let y_start = by_start * BLOCK_G;
            let y_end = (by * BLOCK_G).min(ch);
            let len = y_end.saturating_sub(y_start);
            let x_mid = (bx + 1) * BLOCK_G;
            if len < 4 || x_mid <= SEAM_HALF_W || x_mid + SEAM_HALF_W >= cw {
                continue;
            }

            let fl = reg_frame[rl as usize] as usize;
            let fr = reg_frame[rr as usize] as usize;
            let adj_l = reg_adj[rl as usize];
            let adj_r = reg_adj[rr as usize];

            let mut dp = vec![0.0f32; len * strip_w];
            let mut back = vec![0u8; len * strip_w];

            for r in 0..len {
                let cy = y_start + r;
                for k in 0..strip_w {
                    let cx = x_mid - SEAM_HALF_W + k;
                    let valid_both = frame_clean_at(
                        &frames[fl], rw, rh, dw, dh, min_x, min_y, cx, cy, final_static_mask,
                    ) && frame_clean_at(
                        &frames[fr], rw, rh, dw, dh, min_x, min_y, cx, cy, final_static_mask,
                    );
                    let e = if valid_both {
                        if let (Some(cl), Some(cr)) = (
                            sample_frame_rgb_clamped(&frames[fl], rw, rh, min_x, min_y, cx, cy, adj_l),
                            sample_frame_rgb_clamped(&frames[fr], rw, rh, min_x, min_y, cx, cy, adj_r),
                        ) {
                            let l1 = ((cl[0] as i32 - cr[0] as i32).abs()
                                + (cl[1] as i32 - cr[1] as i32).abs()
                                + (cl[2] as i32 - cr[2] as i32).abs()) as f32;
                            let gl = frame_grad_at(&frames[fl], rw, rh, min_x, min_y, cx, cy, adj_l.dx, adj_l.dy);
                            let gr = frame_grad_at(&frames[fr], rw, rh, min_x, min_y, cx, cy, adj_r.dx, adj_r.dy);
                            let center_bias = (k as isize - SEAM_HALF_W as isize).abs() as f32 * 0.4;
                            l1 + 2.5 * (gl + gr) + center_bias
                        } else {
                            9000.0
                        }
                    } else {
                        9000.0
                    };

                    if r == 0 {
                        dp[k] = e;
                    } else {
                        let prev_row = (r - 1) * strip_w;
                        let mut best_k = k;
                        let mut best_v = dp[prev_row + k];
                        if k > 0 && dp[prev_row + k - 1] < best_v {
                            best_v = dp[prev_row + k - 1];
                            best_k = k - 1;
                        }
                        if k + 1 < strip_w && dp[prev_row + k + 1] < best_v {
                            best_v = dp[prev_row + k + 1];
                            best_k = k + 1;
                        }
                        dp[r * strip_w + k] = e + best_v;
                        back[r * strip_w + k] = best_k as u8;
                    }
                }
            }

            // Backtrack optimal vertical seam
            let last_row = (len - 1) * strip_w;
            let mut cur_k = 0usize;
            let mut best_end = f32::INFINITY;
            for k in 0..strip_w {
                if dp[last_row + k] < best_end {
                    best_end = dp[last_row + k];
                    cur_k = k;
                }
            }
            let mut seam_k = vec![SEAM_HALF_W; len];
            for r in (0..len).rev() {
                seam_k[r] = cur_k;
                if r > 0 {
                    cur_k = back[r * strip_w + cur_k] as usize;
                }
            }

            // Composite vertical strip across seam_k with narrow 3px cosine feather
            for r in 0..len {
                let cy = y_start + r;
                let sk = seam_k[r];
                for k in 0..strip_w {
                    let cx = x_mid - SEAM_HALF_W + k;
                    let d_idx = (cy * cw + cx) * 4;
                    let cl = sample_frame_rgb_clamped(&frames[fl], rw, rh, min_x, min_y, cx, cy, adj_l);
                    let cr = sample_frame_rgb_clamped(&frames[fr], rw, rh, min_x, min_y, cx, cy, adj_r);
                    let (Some(cl), Some(cr)) = (cl, cr) else { continue };
                    let dist = k as isize - sk as isize;
                    if dist <= -2 {
                        out_rgba[d_idx] = cl[0];
                        out_rgba[d_idx + 1] = cl[1];
                        out_rgba[d_idx + 2] = cl[2];
                        owner_frame[cy * cw + cx] = fl as u16;
                    } else if dist >= 2 {
                        out_rgba[d_idx] = cr[0];
                        out_rgba[d_idx + 1] = cr[1];
                        out_rgba[d_idx + 2] = cr[2];
                        owner_frame[cy * cw + cx] = fr as u16;
                    } else {
                        let alpha = match dist {
                            -1 => 0.25f32,
                            0 => 0.50f32,
                            _ => 0.75f32,
                        };
                        let inv = 1.0 - alpha;
                        for c in 0..3 {
                            out_rgba[d_idx + c] =
                                (cl[c] as f32 * inv + cr[c] as f32 * alpha).round().clamp(0.0, 255.0) as u8;
                        }
                        owner_frame[cy * cw + cx] = if dist < 0 { fl as u16 } else { fr as u16 };
                    }
                    out_rgba[d_idx + 3] = 255;
                    invalid_px[cy * cw + cx] = 0;
                }
            }
        }
    }

    // 2. Horizontal seam runs between adjacent vertical regions
    for by in 0..gh.saturating_sub(1) {
        let mut bx = 0usize;
        while bx < gw {
            let rt = reg_id[by * gw + bx];
            let rb = reg_id[(by + 1) * gw + bx];
            if rt == u32::MAX || rb == u32::MAX || rt == rb {
                bx += 1;
                continue;
            }
            let bx_start = bx;
            while bx < gw && reg_id[by * gw + bx] == rt && reg_id[(by + 1) * gw + bx] == rb {
                bx += 1;
            }
            let x_start = bx_start * BLOCK_G;
            let x_end = (bx * BLOCK_G).min(cw);
            let len = x_end.saturating_sub(x_start);
            let y_mid = (by + 1) * BLOCK_G;
            if len < 4 || y_mid <= SEAM_HALF_W || y_mid + SEAM_HALF_W >= ch {
                continue;
            }

            let ft = reg_frame[rt as usize] as usize;
            let fb = reg_frame[rb as usize] as usize;
            let adj_t = reg_adj[rt as usize];
            let adj_b = reg_adj[rb as usize];

            let mut dp = vec![0.0f32; len * strip_w];
            let mut back = vec![0u8; len * strip_w];

            for c_idx in 0..len {
                let cx = x_start + c_idx;
                for k in 0..strip_w {
                    let cy = y_mid - SEAM_HALF_W + k;
                    let valid_both = frame_clean_at(
                        &frames[ft], rw, rh, dw, dh, min_x, min_y, cx, cy, final_static_mask,
                    ) && frame_clean_at(
                        &frames[fb], rw, rh, dw, dh, min_x, min_y, cx, cy, final_static_mask,
                    );
                    let e = if valid_both {
                        if let (Some(ct), Some(cb)) = (
                            sample_frame_rgb_clamped(&frames[ft], rw, rh, min_x, min_y, cx, cy, adj_t),
                            sample_frame_rgb_clamped(&frames[fb], rw, rh, min_x, min_y, cx, cy, adj_b),
                        ) {
                            let l1 = ((ct[0] as i32 - cb[0] as i32).abs()
                                + (ct[1] as i32 - cb[1] as i32).abs()
                                + (ct[2] as i32 - cb[2] as i32).abs()) as f32;
                            let gt = frame_grad_at(&frames[ft], rw, rh, min_x, min_y, cx, cy, adj_t.dx, adj_t.dy);
                            let gb = frame_grad_at(&frames[fb], rw, rh, min_x, min_y, cx, cy, adj_b.dx, adj_b.dy);
                            let center_bias = (k as isize - SEAM_HALF_W as isize).abs() as f32 * 0.4;
                            l1 + 2.5 * (gt + gb) + center_bias
                        } else {
                            9000.0
                        }
                    } else {
                        9000.0
                    };

                    if c_idx == 0 {
                        dp[k] = e;
                    } else {
                        let prev_col = (c_idx - 1) * strip_w;
                        let mut best_k = k;
                        let mut best_v = dp[prev_col + k];
                        if k > 0 && dp[prev_col + k - 1] < best_v {
                            best_v = dp[prev_col + k - 1];
                            best_k = k - 1;
                        }
                        if k + 1 < strip_w && dp[prev_col + k + 1] < best_v {
                            best_v = dp[prev_col + k + 1];
                            best_k = k + 1;
                        }
                        dp[c_idx * strip_w + k] = e + best_v;
                        back[c_idx * strip_w + k] = best_k as u8;
                    }
                }
            }

            let last_col = (len - 1) * strip_w;
            let mut cur_k = 0usize;
            let mut best_end = f32::INFINITY;
            for k in 0..strip_w {
                if dp[last_col + k] < best_end {
                    best_end = dp[last_col + k];
                    cur_k = k;
                }
            }
            let mut seam_k = vec![SEAM_HALF_W; len];
            for c_idx in (0..len).rev() {
                seam_k[c_idx] = cur_k;
                if c_idx > 0 {
                    cur_k = back[c_idx * strip_w + cur_k] as usize;
                }
            }

            for c_idx in 0..len {
                let cx = x_start + c_idx;
                let sk = seam_k[c_idx];
                for k in 0..strip_w {
                    let cy = y_mid - SEAM_HALF_W + k;
                    let d_idx = (cy * cw + cx) * 4;
                    let ct = sample_frame_rgb_clamped(&frames[ft], rw, rh, min_x, min_y, cx, cy, adj_t);
                    let cb = sample_frame_rgb_clamped(&frames[fb], rw, rh, min_x, min_y, cx, cy, adj_b);
                    let (Some(ct), Some(cb)) = (ct, cb) else { continue };
                    let dist = k as isize - sk as isize;
                    if dist <= -2 {
                        out_rgba[d_idx] = ct[0];
                        out_rgba[d_idx + 1] = ct[1];
                        out_rgba[d_idx + 2] = ct[2];
                        owner_frame[cy * cw + cx] = ft as u16;
                    } else if dist >= 2 {
                        out_rgba[d_idx] = cb[0];
                        out_rgba[d_idx + 1] = cb[1];
                        out_rgba[d_idx + 2] = cb[2];
                        owner_frame[cy * cw + cx] = fb as u16;
                    } else {
                        let alpha = match dist {
                            -1 => 0.25f32,
                            0 => 0.50f32,
                            _ => 0.75f32,
                        };
                        let inv = 1.0 - alpha;
                        for c in 0..3 {
                            out_rgba[d_idx + c] =
                                (ct[c] as f32 * inv + cb[c] as f32 * alpha).round().clamp(0.0, 255.0) as u8;
                        }
                        owner_frame[cy * cw + cx] = if dist < 0 { ft as u16 } else { fb as u16 };
                    }
                    out_rgba[d_idx + 3] = 255;
                    invalid_px[cy * cw + cx] = 0;
                }
            }
        }
    }

    (out_rgba, invalid_px, owner_frame)
}

// Preserve a word as one exposure. Locate compact high-contrast runs in the
// consensus image, then pick the clean frame closest to that consensus.
// Never fill holes, reintroduce masked controls, or blend across glyph edges.
#[allow(clippy::too_many_arguments)]
pub(super) fn preserve_detail_runs(
    frames: &[AcceptedFrame],
    rw: usize,
    rh: usize,
    dw: usize,
    dh: usize,
    mask: &[bool],
    min_x: i32,
    min_y: i32,
    cw: usize,
    ch: usize,
    rgba: &mut [u8],
    invalid: &[u8],
    owners: &mut [u16],
) {
    if frames.len() < 2 {
        return;
    }
    const CELL: usize = 4;
    let cols = cw.div_ceil(CELL);
    let rows = ch.div_ceil(CELL);
    let mut edges = vec![false; cols * rows];
    for y in 1..ch {
        for x in 1..cw {
            let cell = y / CELL * cols + x / CELL;
            if edges[cell] {
                continue;
            }
            let i = y * cw + x;
            if invalid[i] | invalid[i - 1] | invalid[i - cw] != 0 {
                continue;
            }
            let g = rgba[i * 4 + 1];
            edges[cell] = g
                .abs_diff(rgba[(i - 1) * 4 + 1])
                .max(g.abs_diff(rgba[(i - cw) * 4 + 1]))
                > 72;
        }
    }
    let mut queue = VecDeque::new();
    for start in 0..edges.len() {
        if !edges[start] {
            continue;
        }
        edges[start] = false;
        queue.push_back(start);
        let (mut left, mut right, mut top, mut bottom) = (cols, 0, rows, 0);
        while let Some(cell) = queue.pop_front() {
            let (x, y) = (cell % cols, cell / cols);
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
            for ny in y.saturating_sub(1)..=(y + 1).min(rows - 1) {
                for nx in x.saturating_sub(2)..=(x + 2).min(cols - 1) {
                    let j = ny * cols + nx;
                    if std::mem::take(&mut edges[j]) {
                        queue.push_back(j);
                    }
                }
            }
        }
        if right - left < 2 || right - left > 96 || bottom - top > 15 {
            continue;
        }
        let x0 = (left * CELL).saturating_sub(5);
        let x1 = ((right + 1) * CELL + 5).min(cw);
        let y0 = (top * CELL).saturating_sub(3);
        let y1 = ((bottom + 1) * CELL + 3).min(ch);
        let mut best = (u64::MAX, 0usize);
        'frame: for (fi, f) in frames.iter().enumerate() {
            let ox = (f.gx - min_x) as usize;
            let oy = (f.gy - min_y) as usize;
            if x0 < ox || y0 < oy || x1 > ox + rw || y1 > oy + rh {
                continue;
            }
            let mut cost = 0u64;
            for y in y0..y1 {
                for x in x0..x1 {
                    let dst = y * cw + x;
                    if invalid[dst] != 0
                        || !frame_clean_at(f, rw, rh, dw, dh, min_x, min_y, x, y, mask)
                    {
                        continue 'frame;
                    }
                    let src = ((y - oy) * rw + x - ox) * 4;
                    for c in 0..3 {
                        cost += f.rgba[src + c]
                            .abs_diff(rgba[dst * 4 + c])
                            .saturating_sub(8) as u64;
                    }
                }
                if cost >= best.0 {
                    continue 'frame;
                }
            }
            best = (cost, fi);
            if cost == 0 {
                break;
            }
        }
        if best.0 > ((x1 - x0) * (y1 - y0) * 36) as u64 {
            continue;
        }
        let f = &frames[best.1];
        for y in y0..y1 {
            let dst = y * cw + x0;
            let src = (y - (f.gy - min_y) as usize) * rw + x0 - (f.gx - min_x) as usize;
            let len = x1 - x0;
            rgba[dst * 4..(dst + len) * 4].copy_from_slice(&f.rgba[src * 4..(src + len) * 4]);
            if !owners.is_empty() {
                owners[dst..dst + len].fill(best.1 as u16);
            }
        }
    }
}
