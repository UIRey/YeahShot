//! Local linear guidance from the original RGB channels. Sliding columns keep scratch
//! space proportional to the width, independent of the neighbourhood radius.
use image::{GrayImage, RgbaImage};

fn means<const N: usize>(
    w: usize,
    h: usize,
    radius: usize,
    get: impl Fn(usize) -> [f32; N],
    mut emit: impl FnMut(usize, [f32; N]),
) {
    let mut cols = vec![[0f32; N]; w];
    for y in 0..h {
        for (x, col) in cols.iter_mut().enumerate() {
            let add = if y == 0 { 0 } else { y + radius };
            for row in add..(y + radius + 1).min(h) {
                let v = get(row * w + x);
                for i in 0..N {
                    col[i] += v[i]
                }
            }
            if y > radius {
                let v = get((y - radius - 1) * w + x);
                for i in 0..N {
                    col[i] -= v[i]
                }
            }
        }
        let mut sum = [0f32; N];
        let height = (y + radius + 1).min(h) - y.saturating_sub(radius);
        for x in 0..w {
            let start = if x == 0 { 0 } else { x + radius };
            for j in start..(x + radius + 1).min(w) {
                for i in 0..N {
                    sum[i] += cols[j][i]
                }
            }
            if x > radius {
                for i in 0..N {
                    sum[i] -= cols[x - radius - 1][i]
                }
            }
            let count = height * ((x + radius + 1).min(w) - x.saturating_sub(radius));
            emit(y * w + x, sum.map(|s| s / count as f32));
        }
    }
}

pub fn guided(src: &RgbaImage, prediction: &GrayImage) -> Option<Vec<u8>> {
    let (w, h) = src.dimensions();
    if src.is_empty() || prediction.is_empty() {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    let radius = ((w.max(h) + 128) / 256).clamp(1, 6);
    let mut out = vec![0; w * h];
    // Both passes need context on either side of a strip boundary.
    let rows = h
        .div_ceil(
            std::thread::available_parallelism()
                .map_or(1, |p| p.get())
                .min(6),
        )
        .max(128);
    std::thread::scope(|scope| {
        for (index, chunk) in out.chunks_mut(rows * w).enumerate() {
            scope.spawn(move || {
                let y = index * rows;
                let first = y.saturating_sub(2 * radius);
                let end = (y + chunk.len() / w + 2 * radius).min(h);
                let pixels = &src.as_raw()[first * w * 4..end * w * 4];
                let mask = sample(prediction, w, h, first, end);
                let alpha = strip(pixels, &mask, w, end - first, radius);
                let offset = (y - first) * w;
                chunk.copy_from_slice(&alpha[offset..offset + chunk.len()]);
            });
        }
    });
    Some(out)
}

fn sample(src: &GrayImage, w: usize, h: usize, first: usize, end: usize) -> Vec<u8> {
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let axis = |i: usize, n: usize, m: usize| {
        let p = ((i as f32 + 0.5) * m as f32 / n as f32 - 0.5).clamp(0., (m - 1) as f32);
        (p as usize, (p as usize + 1).min(m - 1), p.fract())
    };
    let xs: Vec<_> = (0..w).map(|x| axis(x, w, sw)).collect();
    let mut buf = Vec::with_capacity((end - first) * w);
    for y in first..end {
        let (a, b, f) = axis(y, h, sh);
        for &(l, r, t) in &xs {
            let row = |i: usize| {
                let p = &src.as_raw()[i * sw..];
                p[l] as f32 * (1. - t) + p[r] as f32 * t
            };
            buf.push((row(a) * (1. - f) + row(b) * f).round() as u8);
        }
    }
    buf
}

fn strip(src: &[u8], mask: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    let rgb = |i: usize| {
        let p = &src[4 * i..];
        [p[0], p[1], p[2]].map(|c| (c as f32 - 128.) / 255.)
    };
    let mut coeff = vec![[0.; 4]; mask.len()];
    means(
        w,
        h,
        radius,
        |i| {
            let [r, g, b] = rgb(i);
            let m = mask[i] as f32;
            [
                r,
                g,
                b,
                m,
                r * r,
                r * g,
                r * b,
                g * g,
                g * b,
                b * b,
                r * m,
                g * m,
                b * m,
            ]
        },
        |i, [r, g, b, m, rr, rg, rb, gg, gb, bb, rm, gm, bm]| {
            // Solve the symmetric regularized 3x3 covariance system via cofactors.
            let [a, d, f] = [rr - r * r, gg - g * g, bb - b * b].map(|v| v.max(0.) + 0.0006);
            let (u, v, z) = (rg - r * g, rb - r * b, gb - g * b);
            let (x, y, t) = (rm - r * m, gm - g * m, bm - b * m);
            let (aa, ab, ac, dd, de, ff) = (
                d * f - z * z,
                v * z - u * f,
                u * z - v * d,
                a * f - v * v,
                u * v - a * z,
                a * d - u * u,
            );
            let inv = 1. / (a * aa + u * ab + v * ac).max(1e-10);
            let cr = (aa * x + ab * y + ac * t) * inv;
            let cg = (ab * x + dd * y + de * t) * inv;
            let cb = (ac * x + de * y + ff * t) * inv;
            coeff[i] = [cr, cg, cb, m - cr * r - cg * g - cb * b];
        },
    );
    let mut out = vec![0; mask.len()];
    means(
        w,
        h,
        radius,
        |i| coeff[i],
        |i, [x, y, z, c]| {
            let m = mask[i] as f32;
            let [r, g, b] = rgb(i);
            let delta = x * r + y * g + z * b + c - m;
            // Preserve confident fine lines. Only accept local, bounded corrections.
            let gain = if radius <= 2 && (m - 127.5) * delta < 0. {
                0.1
            } else {
                0.55
            };
            let strength = (m.min(255. - m) / 48.).min(1.) * gain;
            out[i] = (m + strength * delta.clamp(-60., 60.)).round() as u8;
        },
    );
    out
}

/// Returns an exclusive crop with two pixels of safety padding, or None for
/// an empty result. The working image must still carry its original alpha.
pub fn finish(out: &mut RgbaImage, mask: &[u8]) -> Option<(u32, u32, u32, u32)> {
    assert_eq!(out.len() / 4, mask.len());
    for (p, &a) in out.pixels_mut().zip(mask) {
        p[3] = ((p[3] as u16 * a as u16 + 127) / 255) as u8;
    }
    bounds(out)
}

pub fn bounds(out: &RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = out.dimensions();
    let (mut l, mut t, mut r, mut b) = (w, h, 0, 0);
    for (x, y, p) in out.enumerate_pixels() {
        if p[3] > 2 {
            l = l.min(x);
            r = r.max(x + 1);
            t = t.min(y);
            b = b.max(y + 1)
        }
    }
    if r == 0 {
        return None;
    }
    let x = l.saturating_sub(2);
    let y = t.saturating_sub(2);
    Some((x, y, (r + 2).min(w) - x, (b + 2).min(h) - y))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "inspyrenet-preview")]
    #[test]
    fn preserves_thin_lines_at_native_resolution() {
        let src = RgbaImage::from_pixel(48, 32, image::Rgba([120, 120, 120, 255]));
        let mask = GrayImage::from_fn(48, 32, |x, _| image::Luma([if x == 17 { 255 } else { 0 }]));
        assert_eq!(guided(&src, &mask).unwrap(), mask.into_raw());
    }
    #[test]
    fn bands_agree_with_whole_image() {
        let src = RgbaImage::from_fn(43, 601, |x, y| {
            image::Rgba([(x * y) as u8, y as u8, 120, 255])
        });
        let mask = GrayImage::from_fn(29, 321, |x, y| image::Luma([(x + 7 * y) as u8]));
        let expected = strip(src.as_raw(), &sample(&mask, 43, 601, 0, 601), 43, 601, 2);
        let actual = guided(&src, &mask).unwrap();
        assert!(expected.iter().zip(actual).all(|(a, b)| a.abs_diff(b) <= 1));
    }
}
