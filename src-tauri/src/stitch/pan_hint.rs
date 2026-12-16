use super::is_in_exclude_rect;
/// Estimate a coarse displacement from spatially distributed textured
/// anchors. Only used to propose candidates for the original validators.
pub(super) fn pan_hint(
    prev: &[u8],
    grad: &[u8],
    cur: &[u8],
    mask: &[bool],
    w: usize,
    h: usize,
    mx: isize,
    my: isize,
    exclude: Option<(usize, usize, usize, usize)>,
) -> Option<(i32, i32)> {
    if w < 64 || h < 64 {
        return None;
    }
    let mut anchors = Vec::new();
    let sx = w / 14;
    let sy = h / 10;
    for y in (sy..h - sy).step_by(sy) {
        for x in (sx..w - sx).step_by(sx) {
            let mut best = 12;
            let mut pick = None;
            for j in y..y + sy {
                for i in x..x + sx {
                    let p = j * w + i;
                    if grad[p] > best && !mask[p] && !is_in_exclude_rect(i, j, exclude) {
                        best = grad[p];
                        pick = Some((i as isize, j as isize, prev[p]));
                    }
                }
            }
            if let Some(point) = pick {
                anchors.push(point);
            }
        }
    }
    if anchors.len() < 48 {
        return None;
    }
    // Traverse each anchor's search window in memory order. Sampling
    // even offsets retains zero along either axis for vertical/horizontal pans.
    let (cols, rows) = ((mx & !1) as usize + 1, (my & !1) as usize + 1);
    let mut scores = vec![0i16; cols * rows];
    let (x0, y0) = (mx & !1, my & !1);
    for (x, y, v) in anchors {
        let (start, end) = (
            ((x0 - x + 1).max(0) / 2) as usize,
            ((w as isize + x0 - x + 1) / 2).min(cols as isize) as usize,
        );
        for (sy, row) in scores.chunks_exact_mut(cols).enumerate() {
            let cy = (y - y0 + 2 * sy as isize) as usize;
            if cy >= h || start >= end {
                continue;
            }
            let offset = cy * w + (x - x0 + 2 * start as isize) as usize;
            score_row(&mut row[start..end], &cur[offset..], v);
        }
    }
    let (i, &best) = scores.iter().enumerate().max_by_key(|p| p.1)?;
    if best < 120 {
        return None;
    }
    let (x, y) = (i % cols, i / cols);
    if scores.iter().enumerate().any(|(j, &s)| {
        s >= best - best / 8 && ((j % cols).abs_diff(x) > 1 || (j / cols).abs_diff(y) > 1)
    }) {
        return None;
    }
    let dx = x0 - 2 * x as isize;
    let dy = y0 - 2 * y as isize;
    if dx == 0 && dy == 0 {
        return None;
    }
    Some((dx as i32 * 4, dy as i32 * 4))
}

#[test]
fn isolated_peak_or_fallback() {
    let (w, h) = (160, 120);
    let mut seed = 3u32;
    let img: Vec<u8> = (0..w * h)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        })
        .collect();
    let mask = vec![false; w * h];
    let grad = super::compute_grad_ds(&img, w, h);
    let mut shifted = vec![0; w * h];
    for y in 6..h {
        shifted[y * w..(y + 1) * w - 8].copy_from_slice(&img[(y - 6) * w + 8..(y - 5) * w]);
    }
    assert_eq!(
        pan_hint(&img, &grad, &shifted, &mask, w, h, 80, 60, None),
        Some((32, -24))
    );
    assert_eq!(pan_hint(&img, &grad, &img, &mask, w, h, 80, 60, None), None);
    assert_eq!(
        pan_hint(
            &img,
            &grad,
            &shifted,
            &vec![true; w * h],
            w,
            h,
            80,
            60,
            None
        ),
        None
    );
    let stripes: Vec<_> = (0..w * h)
        .map(|i| if (i % w / 4) % 2 == 0 { 255 } else { 0 })
        .collect();
    let gradient = super::compute_grad_ds(&stripes, w, h);
    assert_eq!(
        pan_hint(&stripes, &gradient, &stripes, &mask, w, h, 80, 60, None),
        None
    );
}

// 16 scores per block. Samples are every other byte, starting at the
// anchor's own phase. Leave the last partial pair to the scalar loop.
#[inline]
fn score_row(scores: &mut [i16], pixels: &[u8], value: u8) {
    #[cfg(target_arch = "x86_64")]
    let bulk = {
        use safe_arch::*;
        let count = scores.len().min(pixels.len() / 2) / 16 * 16;
        let mask = set_splat_i16_m128i(255);
        let anchor = set_splat_i8_m128i(value as i8);
        for (out, src) in scores[..count]
            .chunks_exact_mut(16)
            .zip(pixels.chunks_exact(32))
        {
            let a = load_unaligned_m128i(src[..16].try_into().unwrap()) & mask;
            let b = load_unaligned_m128i(src[16..].try_into().unwrap()) & mask;
            let samples = pack_i16_to_u8_m128i(a, b);
            let diff =
                sub_saturating_u8_m128i(anchor, samples) | sub_saturating_u8_m128i(samples, anchor);
            let penalty = min_u8_m128i(diff, set_splat_i8_m128i(25));
            let zero = m128i::default();
            let parts = [
                unpack_low_i8_m128i(penalty, zero),
                unpack_high_i8_m128i(penalty, zero),
            ];
            for (chunk, p) in out.chunks_exact_mut(8).zip(parts) {
                let old = m128i::from(<[i16; 8]>::try_from(&*chunk).unwrap());
                let result: [i16; 8] =
                    sub_i16_m128i(add_i16_m128i(old, set_splat_i16_m128i(15)), p).into();
                chunk.copy_from_slice(&result);
            }
        }
        count
    };
    #[cfg(not(target_arch = "x86_64"))]
    let bulk = 0;
    for (score, &pixel) in scores[bulk..]
        .iter_mut()
        .zip(pixels[2 * bulk..].iter().step_by(2))
    {
        *score += 15 - i16::from(value.abs_diff(pixel).min(25));
    }
}

#[test]
fn anchor_scores_match_scalar_for_all_tails() {
    for n in 1..=257 {
        let data: Vec<_> = (0..2 * n + 2).map(|i| (i * 137 + 11) as u8).collect();
        for phase in 0..=1 {
            for length in [2 * n - 1, 2 * n] {
                let samples = &data[phase..phase + length];
                for anchor in [0, 15, 24, 25, 26, 127, 254, 255] {
                    let mut scores = vec![-423i16; n];
                    score_row(&mut scores, samples, anchor);
                    for (i, score) in scores.into_iter().enumerate() {
                        assert_eq!(
                            score,
                            -423 + 15 - i16::from(anchor.abs_diff(samples[2 * i]).min(25))
                        );
                    }
                }
            }
        }
    }
}
