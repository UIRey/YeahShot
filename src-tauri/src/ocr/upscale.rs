/// At exactly 2x, triangle interpolation samples at ±1/4 pixel from
/// each input center. Keep both axes in sixteenths until the final round.
/// At the edge the missing neighbor has the same value as the center.
pub(super) fn double<const C: usize>(src: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    // Outside this range f32 pixel centers in the reference can lose
    // half-integer precision. Preserve its behavior via the caller's fallback.
    if w == 0 || h == 0 || w.max(h) > 1 << 22 {
        return None;
    }
    let stride = (w as usize).checked_mul(C)?;
    if stride.checked_mul(h as usize)? != src.len() {
        return None;
    }
    let mut out = vec![0; src.len().checked_mul(4)?];
    for (y, pair) in out.chunks_exact_mut(4 * stride).enumerate() {
        let offset = y * stride;
        let center = &src[offset..offset + stride];
        let above = offset.saturating_sub(stride);
        let below = (offset + stride).min(src.len() - stride);
        for (dst, neighbor) in pair.chunks_exact_mut(2 * stride).zip([above, below]) {
            let adjacent = &src[neighbor..neighbor + stride];
            let vertical = |i: usize| 3 * center[i] as u16 + adjacent[i] as u16;
            for (x, pixels) in dst.chunks_exact_mut(2 * C).enumerate() {
                let mid = x * C;
                let left = mid.saturating_sub(C);
                let right = (mid + C).min(stride - C);
                for c in 0..C {
                    let base = 3 * vertical(mid + c) + 8;
                    pixels[c] = ((base + vertical(left + c)) >> 4) as u8;
                    pixels[C + c] = ((base + vertical(right + c)) >> 4) as u8;
                }
            }
        }
    }
    Some(out)
}

#[test]
fn both_channel_counts_match_triangle_edges_and_rounding() {
    use image::imageops::{resize, FilterType::Triangle};
    let mut seed = 7919u32;
    for (w, h) in [
        (1, 1),
        (1, 17),
        (20, 1),
        (2, 2),
        (7, 9),
        (47, 219),
        (431, 37),
        (800, 240),
    ] {
        let mut values = (0..w * h * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect::<Vec<_>>();
        let rgba = image::RgbaImage::from_raw(w, h, values.clone()).unwrap();
        assert!(
            double::<4>(&values, w, h).unwrap() == resize(&rgba, w * 2, h * 2, Triangle).into_raw()
        );
        values.truncate((w * h * 3) as usize);
        let rgb = image::RgbImage::from_raw(w, h, values.clone()).unwrap();
        assert!(
            double::<3>(&values, w, h).unwrap() == resize(&rgb, w * 2, h * 2, Triangle).into_raw()
        );
    }
    assert!(double::<3>(&[], 1, 1).is_none());
    assert!(double::<4>(&[], 0, 0).is_none());
}
