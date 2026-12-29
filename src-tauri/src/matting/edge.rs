//! Estimate foreground colours only at edges with local evidence on both sides.
use image::RgbaImage;

pub fn clean(src: &RgbaImage, mask: &[u8], out: &mut RgbaImage) {
    let (w, h) = (src.width() as usize, src.height() as usize);
    assert_eq!(mask.len(), w * h);
    assert_eq!(out.dimensions(), src.dimensions());
    if mask.is_empty() {
        return;
    }
    let pixels = src.as_raw();
    let stride = w.div_ceil(4) + 1;
    let mut grid = vec![None; stride * (h.div_ceil(4) + 1)];
    for y in (0..h).step_by(4) {
        for x in (0..w).step_by(4) {
            let i = y * w + x;
            if (4..252).contains(&mask[i]) {
                grid[y / 4 * stride + x / 4] = wide(src, mask, i);
            }
        }
    }
    let grid = &grid;
    let rows = h
        .div_ceil(
            std::thread::available_parallelism()
                .map_or(1, |n| n.get())
                .min(6),
        )
        .max(128);
    std::thread::scope(|scope| {
        for (band, chunk) in out.as_mut().chunks_mut(rows * w * 4).enumerate() {
            scope.spawn(move || {
                let start = band * rows * w;
                for (j, p) in chunk.chunks_exact_mut(4).enumerate() {
                    let i = start + j;
                    let a = mask[i];
                    p[3] = a;
                    if a == 255 || a == 0 {
                        continue;
                    }
                    // Fade only the lowest tail, without thresholding hair or glass.
                    if a < 12 {
                        p[3] = ((a as u16 * a as u16) / 12) as u8;
                    }
                    if a <= 3 || a >= 252 {
                        continue;
                    }
                    let (x, y) = (i % w, i / w);
                    let mut fg = [0f32; 3];
                    let mut bg = [0f32; 3];
                    let (mut nf, mut nb) = (0, 0);
                    let mut adjacent = 0;
                    for r in [1isize, 2, 4, 7] {
                        for (dx, dy) in [
                            (-r, 0),
                            (r, 0),
                            (0, -r),
                            (0, r),
                            (-r, -r),
                            (r, -r),
                            (-r, r),
                            (r, r),
                        ] {
                            let nx = x.wrapping_add_signed(dx);
                            let ny = y.wrapping_add_signed(dy);
                            if nx >= w || ny >= h {
                                continue;
                            }
                            let k = ny * w + nx;
                            let alpha = mask[k];
                            if r == 1 {
                                adjacent = adjacent.max(alpha);
                            }
                            let dst = if alpha <= 12 && nb < 4 {
                                nb += 1;
                                &mut bg
                            } else if alpha >= 243 && nf < 4 {
                                nf += 1;
                                &mut fg
                            } else {
                                continue;
                            };
                            for c in 0..3 {
                                dst[c] += pixels[4 * k + c] as f32;
                            }
                        }
                        if r == 1 && adjacent < 4 && a < 80 {
                            p[3] = 0;
                            break;
                        }
                        if nb >= 3 && nf >= 3 {
                            break;
                        }
                    }
                    if nb < 2 || nf < 2 || p[3] == 0 {
                        if p[3] > 0 && a < 247 {
                            apply(grid, stride, x, y, a, p);
                        }
                        continue;
                    }
                    // Project the observed colour onto the line from background
                    // to foreground. Reject low contrast and unrelated textures.
                    let (mut contrast, mut dot, mut length) = (0., 0., 0.);
                    for c in 0..3 {
                        fg[c] /= nf as f32;
                        bg[c] /= nb as f32;
                        let d = fg[c] - bg[c];
                        let v = p[c] as f32 - bg[c];
                        contrast += d * d;
                        dot += v * d;
                        length += v * v;
                    }
                    if contrast < 900. {
                        continue;
                    }
                    let t = (dot / contrast).clamp(0., 1.);
                    let error = (length - 2. * dot * t + contrast * t * t).max(0.);
                    let confidence = (1. - error / (400. + 0.02 * contrast)).clamp(0., 1.)
                        * (contrast / 6400.).min(1.);
                    if confidence == 0. {
                        continue;
                    }
                    let alpha = p[3] as f32 / 255.;
                    let change = if t < 0.1 && alpha < 0.5 || t > 0.9 && alpha > 0.5 {
                        (t - alpha).clamp(-0.25, 0.25)
                    } else {
                        0.
                    };
                    p[3] = ((alpha + 0.78 * confidence * change) * 255.).round() as u8;
                    // Suppress background tint without dividing by near-zero alpha.
                    let weight = confidence * (1. - (t - alpha).abs() * 1.6).max(0.) * 0.85;
                    for c in 0..3 {
                        let correction = (fg[c] - bg[c]) * (1. - t);
                        p[c] = (p[c] as f32 + weight * correction).round() as u8;
                    }
                }
            });
        }
    });
}

// Use individual samples for alpha. Averaging light and dark strands before
// projection makes highlights disappear. Never feed corrected pixels back.
#[derive(Clone, Copy)]
struct Pair {
    f: [f32; 3],
    b: [f32; 3],
    confidence: f32,
}
fn wide(src: &RgbaImage, mask: &[u8], i: usize) -> Option<Pair> {
    let w = src.width() as usize;
    let h = src.height() as usize;
    let (x, y) = (i % w, i / w);
    let a = mask[i] as f32 / 255.;
    let at = |k: usize| {
        let s = &src.as_raw()[4 * k..];
        [s[0] as f32, s[1] as f32, s[2] as f32]
    };
    let c = at(i);
    let mut fg = [([0.; 3], 0.); 4];
    let mut bg = fg;
    let (mut nf, mut nb) = (0, 0);
    let mut soft = 0;
    let mut texture = 0f32;
    let mut span = 0;
    for r in [2isize, 4, 7, 11, 16, 24, 36, 52, 72, 96] {
        for (dx, dy) in [
            (-r, 0),
            (r, 0),
            (0, -r),
            (0, r),
            (-r, -r),
            (r, -r),
            (-r, r),
            (r, r),
        ] {
            let (u, v) = (x.wrapping_add_signed(dx), y.wrapping_add_signed(dy));
            if u >= w || v >= h {
                continue;
            }
            let k = v * w + u;
            let m = mask[k];
            if r <= 4 {
                soft += usize::from((12..243).contains(&m));
                span = span.max(m.abs_diff(mask[i]));
                let q = at(k);
                for j in 0..3 {
                    texture = texture.max((q[j] - c[j]).abs());
                }
            }
            if src.as_raw()[4 * k + 3] < 250 {
                continue;
            }
            let (arr, n, margin) = if m <= 6 && nb < 4 {
                (&mut bg, &mut nb, 3)
            } else if m >= 246 && nf < 4 {
                (&mut fg, &mut nf, 2)
            } else {
                continue;
            };
            if u < margin || v < margin || u + margin >= w || v + margin >= h {
                continue;
            }
            if [k - margin, k + margin, k - margin * w, k + margin * w]
                .iter()
                .all(|&l| {
                    if m <= 6 {
                        mask[l] <= 12
                    } else {
                        mask[l] >= 243
                    }
                })
            {
                arr[*n] = (at(k), r as f32);
                *n += 1;
            }
        }
        if r == 4 && (soft < 7 || texture < 5. || span < 6) {
            return None;
        }
        if nf == 4 && nb == 4 {
            break;
        }
    }
    if nf < 2 || nb < 2 {
        return None;
    }
    let mut best = f32::INFINITY;
    let mut chosen = None;
    for &(f, rf) in &fg[..nf] {
        for &(b, rb) in &bg[..nb] {
            let (mut norm, mut dot, mut len) = (0., 0., 0.);
            for j in 0..3 {
                let d = f[j] - b[j];
                let v = c[j] - b[j];
                norm += d * d;
                dot += d * v;
                len += v * v;
            }
            if norm < 48. {
                continue;
            }
            let t = (dot / norm).clamp(0., 1.);
            let err = (len - t * (2. * dot - t * norm)).max(0.);
            let score = err + 0.9 * (rf + rb) + 350. * (t - a).powi(2);
            if score < best {
                best = score;
                chosen = Some((t, norm / (norm + 600.) * 160. / (160. + err), f, b));
            }
        }
    }
    let Some((_t, conf, f, b)) = chosen else {
        return None;
    };
    // Background consensus is essential before cutting holes in a texture.
    let stable = bg[..nb]
        .iter()
        .all(|(v, _)| (0..3).all(|j| (v[j] - b[j]).abs() < 12.));
    let gain = if stable { 0.75 } else { 0.24 };
    Some(Pair {
        f,
        b,
        confidence: conf * gain,
    })
}

// Share candidate pairs across adjacent pixels, interpolating projections,
// never the colours used to estimate opacity. This avoids abrupt sample
// switches while retaining full resolution strand texture.
fn apply(grid: &[Option<Pair>], stride: usize, x: usize, y: usize, a: u8, p: &mut [u8]) {
    let origin = y / 4 * stride + x / 4;
    let (u, v) = ((x % 4) as f32 * 0.25, (y % 4) as f32 * 0.25);
    let prior = a as f32 / 255.;
    let taper = (prior.min(1. - prior) * 5.).min(1.);
    let mut delta = 0.;
    let mut weight = 0.;
    let mut fg = [0.; 3];
    let mut bg = [0.; 3];
    for (idx, w) in [
        (origin, (1. - u) * (1. - v)),
        (origin + 1, u * (1. - v)),
        (origin + stride, (1. - u) * v),
        (origin + stride + 1, u * v),
    ] {
        let Some(Pair { f, b, confidence }) = grid[idx] else {
            continue;
        };
        let (mut dot, mut norm, mut len) = (0., 0., 0.);
        for j in 0..3 {
            let d = f[j] - b[j];
            let s = p[j] as f32 - b[j];
            dot += s * d;
            norm += d * d;
            len += s * s;
        }
        let t = (dot / norm).clamp(0., 1.);
        let err = (len - t * (2. * dot - t * norm)).max(0.);
        let gain = taper * w * confidence * 220. / (220. + err);
        delta += gain * (t - prior).clamp(-0.65, 0.38);
        weight += gain;
        for j in 0..3 {
            fg[j] += gain * f[j];
            bg[j] += gain * b[j];
        }
    }
    if weight < 0.001 {
        return;
    }
    let alpha = prior + delta;
    p[3] = (alpha * 255.).round() as u8;
    // With opacity fixed, solve for colour using the interpolated coarse
    // priors and a regularized local least-squares correction.
    let beta = 1. - alpha;
    for j in 0..3 {
        let f = fg[j] / weight;
        let b = bg[j] / weight;
        let c = p[j] as f32;
        let residual = c - alpha * f - beta * b;
        let color = f + alpha * residual / (alpha * alpha + beta * beta + 0.04);
        let limit = beta * 100.;
        p[j] = (c + weight * (color - c).clamp(-limit, limit)).round() as u8;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn near_identical_endpoints_do_not_amplify_noise() {
        let mut mask = Vec::new();
        let src = RgbaImage::from_fn(96, 32, |x, y| {
            mask.push(if x < 20 {
                0
            } else if x >= 76 {
                255
            } else {
                (60 + x) as u8
            });
            let c = 230 + ((x + y) % 4) as u8;
            Rgba([c, c, c, 255])
        });
        let mut out = src.clone();
        clean(&src, &mask, &mut out);
        assert!(out.pixels().zip(mask).all(|(p, a)| p[3] == a));
    }

    #[test]
    fn bright_strands_survive_a_mixed_foreground() {
        let mut mask = Vec::new();
        let src = RgbaImage::from_fn(96, 160, |x, y| {
            let (a, c) = match x {
                0..=19 => (0, 248),
                76..=95 => (255, if y < 60 { 90 } else { 232 }),
                _ => (
                    if x % 4 == 0 { 204 } else { 175 },
                    if x % 4 == 0 { 235 } else { 248 },
                ),
            };
            mask.push(a);
            Rgba([c, c, c, 255])
        });
        let mut out = src.clone();
        clean(&src, &mask, &mut out);
        // The 36px rays see both dark and light foreground at this height.
        assert!(wide(&src, &mask, 80 * 96 + 48).unwrap().f[0] > 220.);
        assert!(out[(48, 80)][3] > 160);
        assert!(out[(49, 80)][3] < 150);
    }
    #[test]
    fn neutralizes_white_and_black_fringes_without_cutting_soft_edges() {
        for (bg, fg) in [(255, 0), (0, 255)] {
            let mut mask = Vec::new();
            let src = RgbaImage::from_fn(11, 7, |x, _| {
                let (c, a) = match x {
                    0..=4 => (bg, 0),
                    5 => (128, 128),
                    _ => (fg, 255),
                };
                mask.push(a);
                Rgba([c, c, c, 255])
            });
            let mut out = src.clone();
            clean(&src, &mask, &mut out);
            assert!(out[(5, 3)][0].abs_diff(fg) < 30);
            assert_eq!(out[(5, 3)][3], 128);
            assert_eq!(out[(7, 3)], src[(7, 3)]);
            assert_eq!(out[(0, 3)][3], 0);
        }
    }

    #[test]
    fn removes_faint_island_but_keeps_thin_lines_and_glass() {
        let src = RgbaImage::from_pixel(12, 8, Rgba([75, 100, 125, 255]));
        let mut mask = vec![0; 96];
        mask[13] = 45;
        for y in 0..8 {
            mask[y * 12 + 5] = 45;
            mask[y * 12 + 9] = 130;
        }
        let mut out = src.clone();
        clean(&src, &mask, &mut out);
        assert_eq!(out[(1, 1)][3], 0);
        assert_eq!(out[(5, 4)][3], 45);
        assert_eq!(out[(9, 4)], Rgba([75, 100, 125, 130]));
    }
}
