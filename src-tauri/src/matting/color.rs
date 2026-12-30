//! Image coordinates always refer to the original, uncropped pixels.
use image::RgbaImage;

pub struct Background {
    pub rgb: [u8; 3],
    pub confident: bool,
}

fn distance(p: &[u8], bg: [u8; 3]) -> u32 {
    let d = |i: usize| (p[i] as i32 - bg[i] as i32).pow(2) as u32;
    d(0) + d(1) + d(2)
}

// A true sampled colour is preferable to a median assembled from unrelated channels.
pub fn detect(image: &RgbaImage) -> Option<Background> {
    let (w, h) = image.dimensions();
    let mut counts = std::collections::HashMap::new();
    let mut samples = Vec::new();
    for y in 0..h {
        let edge = y < 3 || h - y <= 3;
        let left = if edge { w } else { 3.min(w) };
        for x in (0..left).chain(w.saturating_sub(3).max(left)..w) {
            let [r, g, b, a] = image[(x, y)].0;
            if a != 255 {
                continue;
            }
            let rgb = [r, g, b];
            samples.push(rgb);
            *counts.entry(rgb).or_insert(0usize) += 1;
        }
    }
    let rgb = counts.into_iter().max_by_key(|&(color, n)| (n, color))?.0;
    let total = w as u64 * h as u64 - w.saturating_sub(6) as u64 * h.saturating_sub(6) as u64;
    let near = samples
        .iter()
        .filter(|p| distance(&p[..], rgb) <= 144)
        .count() as u64;
    Some(Background {
        rgb,
        confident: near * 100 >= total * 92,
    })
}

#[derive(Clone, Copy)]
pub enum Seed {
    Border([u8; 3]),
    Point(u32, u32),
}

/// Accumulate holes by taking the minimum predicted coverage. Original alpha is
/// applied once, after all strokes, so repeated clicks cannot fade the subject.
#[allow(dead_code)]
pub fn remove(
    image: &RgbaImage,
    result: &mut RgbaImage,
    mask: &mut [u8],
    seed: Seed,
    tolerance: u8,
    connected: bool,
) -> Result<(), &'static str> {
    remove_many(image, result, mask, [seed], tolerance, connected, || true)
}

// Consecutive equal colours share a flood-fill map. Independent islands still
// need their own seeds. Keep order for equal-alpha foreground colour ties.
pub fn remove_many(
    image: &RgbaImage,
    result: &mut RgbaImage,
    mask: &mut [u8],
    seeds: impl IntoIterator<Item = Seed>,
    tolerance: u8,
    connected: bool,
    active: impl Fn() -> bool,
) -> Result<(), &'static str> {
    let (w, h) = image.dimensions();
    if w == 0
        || h == 0
        || image.dimensions() != result.dimensions()
        || mask.len() != image.len() / 4
        || tolerance > 100
    {
        return Err("invalid matting input");
    }
    let n = mask.len();
    let mut visited = Vec::<bool>::new();
    let mut last = None;
    let mut global = std::collections::HashSet::new();
    let mut pending = std::collections::VecDeque::new();
    for seed in seeds {
        if !active() {
            return Err("已取消");
        }
        let bg = match seed {
            Seed::Border(c) => c,
            Seed::Point(x, y) => {
                if x >= w || y >= h {
                    return Err("invalid sample");
                }
                let [r, g, b, a] = image[(x, y)].0;
                if a == 0 {
                    return Err("transparent sample");
                }
                [r, g, b]
            }
        };
        let w = w as usize;
        if !connected {
            if !global.insert(bg) {
                continue;
            }
        } else if last != Some(bg) {
            visited.clear();
            visited.resize(n, false);
            last = Some(bg);
        }
        let low = tolerance as f32 * 0.6;
        let high = tolerance as f32 * 1.35;

        let mut visit = |i: usize, queue: &mut std::collections::VecDeque<usize>| {
            if connected && std::mem::replace(&mut visited[i], true) {
                return;
            }
            let p = &image.as_raw()[i * 4..][..4];
            if p[3] == 0 {
                return;
            }
            let d = distance(p, bg) as f32;
            if d > high * high {
                return;
            }
            if connected && d <= (tolerance as f32).powi(2) {
                queue.push_back(i)
            }
            let a = if d <= low * low {
                0
            } else {
                let t = (d.sqrt() - low) / (high - low);
                (255. * t * t * (3. - 2. * t)).round() as u8
            };
            if a >= mask[i] {
                return;
            }
            mask[i] = a;
            let out = &mut result.as_mut()[i * 4..][..4];
            if a > 0 {
                for c in 0..3 {
                    out[c] = ((p[c] as i32 * 255 - (255 - a as i32) * bg[c] as i32) / a as i32)
                        .clamp(0, 255) as u8;
                }
            }
        };
        if !connected {
            for i in 0..n {
                if i % 65536 == 0 && !active() {
                    return Err("已取消");
                }
                visit(i, &mut pending)
            }
            continue;
        }
        match seed {
            Seed::Point(x, y) => visit(y as usize * w + x as usize, &mut pending),
            Seed::Border(_) => {
                for i in 0..w {
                    visit(i, &mut pending);
                    visit(n - w + i, &mut pending)
                }
                for i in (0..n).step_by(w) {
                    visit(i, &mut pending);
                    visit(i + w - 1, &mut pending)
                }
            }
        }
        let mut processed = 0usize;
        while let Some(i) = pending.pop_front() {
            processed += 1;
            if processed % 65536 == 0 && !active() {
                return Err("已取消");
            }
            let x = i % w;
            let l = usize::from(x > 0);
            let r = usize::from(x + 1 < w);
            if i >= w {
                for j in i - w - l..=i - w + r {
                    visit(j, &mut pending)
                }
            }
            if l > 0 {
                visit(i - 1, &mut pending)
            }
            if r > 0 {
                visit(i + 1, &mut pending)
            }
            if i + w < n {
                for j in i + w - l..=i + w + r {
                    visit(j, &mut pending)
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_samples_keep_islands_and_original_order() {
        let img = RgbaImage::from_fn(9, 5, |x, y| {
            image::Rgba(match (x, y) {
                (2 | 6, _) => [0, 0, 0, 255],
                (4, _) => [235, 235, 235, 255],
                (5, 2) => [255, 255, 255, 0],
                _ => [255; 4],
            })
        });
        let seeds = [
            Seed::Point(0, 0),
            Seed::Point(1, 1),
            Seed::Point(3, 1),
            Seed::Point(4, 2),
            Seed::Point(1, 3),
        ];
        for connected in [true, false] {
            for t in [0, 20, 50, 100] {
                let mut a = img.clone();
                let mut b = img.clone();
                let mut ma = vec![255; 45];
                let mut mb = ma.clone();
                for seed in seeds {
                    remove(&img, &mut a, &mut ma, seed, t, connected).unwrap();
                }
                remove_many(&img, &mut b, &mut mb, seeds, t, connected, || true).unwrap();
                assert_eq!((a, ma), (b, mb.clone()));
                assert_eq!(mb[3], 0);
                assert_eq!(mb[8], if connected { 255 } else { 0 });
                assert_eq!(mb[23], 255);
            }
        }
    }
    #[test]
    fn cancellation_interrupts_a_single_large_fill() {
        for connected in [true, false] {
            let img = RgbaImage::from_pixel(300, 300, image::Rgba([255; 4]));
            let ticks = std::cell::Cell::new(0);
            let result = remove_many(
                &img,
                &mut img.clone(),
                &mut vec![255; 90000],
                [Seed::Point(0, 0)],
                30,
                connected,
                || {
                    ticks.set(ticks.get() + 1);
                    ticks.get() < 2
                },
            );
            assert_eq!(result, Err("已取消"));
        }
    }
}
