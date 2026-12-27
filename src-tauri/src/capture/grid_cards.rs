use super::{rgb_diff, RawBox};

// Repeated vertical gutters identify image grids even when a thumbnail itself
// contains an entire dashboard. Detect these independently of gradient scores.
pub(super) fn detect(p: &[u8], stride: usize, w: usize, h: usize, active: &dyn Fn() -> bool) -> Vec<RawBox> {
    let rgb = |x: usize, y: usize| {
        let i = (y * stride + x) * 4;
        [p[i], p[i + 1], p[i + 2]]
    };
    // Sample flat backgrounds rather than assuming white. A viewer can have
    // dark chrome around a light page (or the reverse).
    let step = (h / 96).max(2);
    let mut colors = std::collections::HashMap::new();
    for y in (0..h).step_by(step) {
        if !active() {
            return vec![];
        }
        for x in (0..w - 4).step_by(9) {
            let c = rgb(x, y);
            if c == rgb(x + 4, y) {
                *colors.entry(c).or_insert(0usize) += 1;
            }
        }
    }
    let mut colors: Vec<_> = colors.into_iter().filter(|(_, n)| *n > w / 12).collect();
    colors.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut result = Vec::new();
    let mut sampled = Vec::new();
    for (bg, _) in colors {
        if sampled.len() == 3 {
            break;
        }
        if sampled.iter().any(|&other| rgb_diff(other, bg) <= 8) {
            continue;
        }
        sampled.push(bg);
        let flat = |x: usize, y: usize| {
            // rgb_diff <= 4 requires the largest channel delta to be <= 7.
            let i = (y * stride + x) * 4;
            let dr = p[i].abs_diff(bg[0]);
            if dr > 7 { return false; }
            let dg = p[i+1].abs_diff(bg[1]);
            if dg > 7 { return false; }
            let db = p[i+2].abs_diff(bg[2]);
            db <= 7 && (dr + dg + db) / 3 + dr.max(dg).max(db) < 10
        };
        let mut votes = vec![0usize; w];
        for y in (0..h).step_by(step) {
            if !active() {
                return vec![];
            }
            for (x, v) in votes.iter_mut().enumerate() {
                *v += flat(x, y) as usize;
            }
        }
        let mut gutters = Vec::new();
        let mut start = 0;
        for (x, n) in votes.into_iter().chain([0]).enumerate() {
            if n * step * 5 < h * 2 {
                if x >= start + 4 {
                    gutters.push((start, x));
                }
                start = x + 1;
            }
        }
        let columns: Vec<_> = gutters
            .windows(2)
            .map(|g| (g[0].1, g[1].0))
            .filter(|&(l, r)| r >= l + 80 && r - l <= w / 3)
            .collect();
        for &(l, r) in &columns {
            if !active() {
                return vec![];
            }
            let width = r - l;
            // Require a chain of three comparable columns, not just two
            // controls with similar widths in unrelated parts of the frame.
            let peers = columns
                .iter()
                .filter(|&&(a, b)| {
                    let gap = a.max(l).saturating_sub(b.min(r));
                    (b - a).abs_diff(width) <= 4 && gap <= width + width / 2
                })
                .count();
            if peers < 3 {
                continue;
            }
            let mut top = 0;
            let mut last = 0;
            let mut count = 0;
            let mut sides = 0;
            for y in 0..=h {
                if y % 128 == 0 && !active() {
                    return vec![];
                }
                let filled = y < h
                    && flat(l - 3, y)
                    && flat(r + 2, y)
                    && (0..40)
                        .filter(|i| !flat(l + (2 * i + 1) * width / 80, y))
                        .count()
                        >= 22;
                if filled {
                    if count == 0 {
                        top = y;
                    }
                    last = y;
                    count += 1;
                    if !flat(l + 3, y) && !flat(r - 4, y) {
                        sides += 1;
                    }
                }
                if count == 0 || (y < h && y <= last + 1) {
                    continue;
                }
                let height = last + 1 - top;
                if height >= 24
                    && height * 6 >= width
                    && height <= width * 5
                    && count * 10 >= height * 9
                    && sides * 10 >= height * 6
                {
                    let tile = RawBox {
                        x0: l as i32,
                        x1: r as i32,
                        y0: top as i32,
                        y1: (last + 1) as i32,
                        score: 0.,
                    };
                    if !result
                        .iter()
                        .any(|existing| super::box_iou(existing, &tile) > 0.85)
                    {
                        result.push(tile);
                    }
                }
                count = 0;
                sides = 0;
            }
        }
        components(w, h, &flat, active, &mut result);
    }
    result
}
// Find bounded objects on a shared surface. Unlike column voting this works
// for short rows, variable widths and sparse groups in part of a window.
fn components(
    w: usize,
    h: usize,
    flat: &impl Fn(usize, usize) -> bool,
    active: &dyn Fn() -> bool,
    out: &mut Vec<RawBox>,
) {
    const STEP: usize = 3;
    let (cols, rows) = (w.div_ceil(STEP), h.div_ceil(STEP));
    let pitch = cols + 2;
    // The zero perimeter makes four-connected traversal safe at all edges.
    let mut mask = vec![0u8; pitch * (rows + 2)];
    for y in 0..rows {
        if y % 32 == 0 && !active() {
            return;
        }
        for x in 0..cols {
            mask[(y + 1) * pitch + x + 1] = (!flat(x * STEP, y * STEP)) as u8;
        }
    }
    let mut stack = Vec::new();
    let mut objects = Vec::new();
    for seed in pitch..pitch * (rows + 1) {
        if mask[seed] == 0 {
            continue;
        }
        mask[seed] = 0;
        stack.push(seed);
        let (mut x0, mut x1, mut y0, mut y1) = (cols, 0, rows, 0);
        let mut n = 0usize;
        while let Some(i) = stack.pop() {
            n += 1;
            if n % 8192 == 0 && !active() {
                return;
            }
            let (x, y) = (i % pitch - 1, i / pitch - 1);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
            for j in [i - 1, i + 1, i - pitch, i + pitch] {
                if mask[j] != 0 {
                    mask[j] = 0;
                    stack.push(j);
                }
            }
        }
        let (cw, ch) = (x1 + 1 - x0, y1 + 1 - y0);
        if cw < 10
            || ch < 10
            || cw > ch * 5
            || ch > cw * 5
            || n * 10 < cw * ch * 6
            || x0 == 0
            || y0 == 0
            || x1 + 1 >= cols
            || y1 + 1 >= rows
        {
            continue;
        }
        // Refine each edge independently. A median of perpendicular scans
        // ignores rounded corners, highlights and holes inside images.
        let side = |a: usize, b: usize, pos: usize, vertical: bool, leading: bool| -> Option<i32> {
            let mut samples = [0; 13];
            let mut found = 0;
            for k in 0..13 {
                let q = (a + (b - a) * (k + 2) / 16) * STEP;
                let at = |i| if vertical { flat(i, q) } else { flat(q, i) };
                let center = pos * STEP;
                for i in center.saturating_sub(STEP - 1)..=(center + STEP).min(if vertical {
                    w - 1
                } else {
                    h - 1
                }) {
                    if at(i - 1) == leading && at(i) != leading {
                        samples[found] = i as i32;
                        found += 1;
                        break;
                    }
                }
            }
            if found < 7 {
                return None;
            }
            samples[..found].sort_unstable();
            Some(samples[found / 2])
        };
        let Some(l) = side(y0, y1, x0, true, true) else {
            continue;
        };
        let Some(r) = side(y0, y1, x1, true, false) else {
            continue;
        };
        let Some(t) = side(x0, x1, y0, false, true) else {
            continue;
        };
        let Some(b) = side(x0, x1, y1, false, false) else {
            continue;
        };
        objects.push(RawBox {
            x0: l,
            x1: r,
            y0: t,
            y1: b,
            score: 0.,
        });
        if objects.len() >= 512 {
            break;
        }
    }
    for a in &objects {
        let (aw, ah) = (a.x1 - a.x0, a.y1 - a.y0);
        // A thin gap can disappear at the sampling scale. Don't replace
        // a full-resolution tile with a component spanning multiple rows.
        if aw < 42
            || ah < 30
            || out.iter().any(|b| {
                super::box_iou(a, b) > 0.85
                    || ((a.x0 - b.x0).abs() <= 5
                        && (a.x1 - b.x1).abs() <= 5
                        && a.y0 <= b.y0 + 3
                        && a.y1 >= b.y1 - 3)
            })
        {
            continue;
        }
        // Only corroborated siblings take priority over nested UI controls.
        let sibling = objects.iter().any(|b| {
            let (bw, bh) = (b.x1 - b.x0, b.y1 - b.y0);
            let dx = a.x0.max(b.x0) - a.x1.min(b.x1);
            let dy = a.y0.max(b.y0) - a.y1.min(b.y1);
            let aligned = |x: i32, y: i32, s: i32, t: i32| {
                (x - y).abs() <= (s / 12).max(4) && (s - t).abs() <= (s / 8).max(4)
            };
            ((3..=aw.min(bw)).contains(&dx) && aligned(a.y0, b.y0, ah, bh))
                || ((3..=ah.min(bh)).contains(&dy) && aligned(a.x0, b.x0, aw, bw))
        });
        if sibling {
            out.push(a.clone());
        }
    }
}
