//! Exact 77/150/29 luma for the two hot 16-pixel kernels.
use std::arch::x86_64::*;

// Per 128-bit lane the output groups four consecutive pixels, with groups
// ordered 0, 2, 1, 3. Both consumers can reduce without permuting pixels.
#[inline]
#[target_feature(enable = "avx2")]
fn luma16(src: &[u8]) -> __m256i {
    let pair = |at: usize| {
        let bytes: &[u8; 32] = src[at..at + 32].try_into().unwrap();
        // SAFETY: both representations have exactly 32 bytes.
        let rgba: __m256i = unsafe { std::mem::transmute(*bytes) };
        let coeff = _mm256_set1_epi32(i32::from_le_bytes([77, 150, 29, 0]));
        // Centering RGB at 128 keeps both products and the complete
        // signed sum in [-32768,32512], so maddubs never saturates.
        _mm256_maddubs_epi16(coeff, _mm256_xor_si256(rgba, _mm256_set1_epi8(-128)))
    };
    let sums = _mm256_hadd_epi16(pair(0), pair(32));
    _mm256_srli_epi16::<8>(_mm256_xor_si256(sums, _mm256_set1_epi16(i16::MIN)))
}

#[target_feature(enable = "avx2")]
pub(super) fn downsample(src: &[u8], width: usize, out: &mut [u8]) {
    let stride = width * 4;
    let cols = width / 4;
    for (band, row) in src.chunks_exact(stride * 4).zip(out.chunks_exact_mut(cols)) {
        for (i, group) in row.chunks_exact_mut(4).enumerate() {
            let mut sum = _mm256_setzero_si256();
            for y in 0..4 {
                sum = _mm256_add_epi16(sum, luma16(&band[y * stride + i * 64..]));
            }
            let pairs = _mm256_madd_epi16(sum, _mm256_set1_epi16(1));
            let quads = _mm256_hadd_epi32(pairs, pairs);
            // SAFETY: one 256-bit register is eight i32 lanes.
            let q: [i32; 8] = unsafe { std::mem::transmute(quads) };
            group.copy_from_slice(&[
                (q[0] >> 4) as u8,
                (q[4] >> 4) as u8,
                (q[1] >> 4) as u8,
                (q[5] >> 4) as u8,
            ]);
        }
        for x in cols / 4 * 4..cols {
            let mut sum = 0;
            for y in 0..4 {
                for dx in 0..4 {
                    sum += super::luma_at(band, stride, x * 4 + dx, y);
                }
            }
            row[x] = (sum / 16) as u8;
        }
    }
}

#[target_feature(enable = "avx2")]
pub(super) fn sharp(src: &[u8], stride: usize) -> u16 {
    let mut sum = _mm256_setzero_si256();
    let mask = _mm256_set1_epi32(255);
    for y in (0..16).step_by(2) {
        let top = luma16(&src[y * stride..]);
        let bottom = luma16(&src[(y + 1) * stride..]);
        let center = _mm256_and_si256(top, mask);
        let right = _mm256_srli_epi32::<16>(top);
        let down = _mm256_and_si256(bottom, mask);
        let h = _mm256_sad_epu8(center, right);
        let v = _mm256_sad_epu8(center, down);
        sum = _mm256_add_epi64(sum, _mm256_add_epi64(h, v));
    }
    // SAFETY: one 256-bit register is four u64 lanes.
    let lanes: [u64; 4] = unsafe { std::mem::transmute(sum) };
    (lanes.into_iter().sum::<u64>() / 64) as u16
}
#[test]
fn kernels_match_scalar_with_partial_tiles() {
    if !is_x86_feature_detected!("avx2") {
        return;
    }
    let mut seed = 112358u32;
    for w in 16..=81 {
        let h = 49;
        let mut pixels = vec![0u8; w * h * 4];
        for b in &mut pixels {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *b = (seed >> 24) as u8;
        }
        for p in pixels.chunks_exact_mut(4).take(16).step_by(2) {
            p.fill(255);
        }
        let stride = w * 4;
        let y = |x, r| super::luma_at(&pixels, stride, x, r);
        let mut actual = vec![0; (w / 4) * (h / 4)];
        // SAFETY: AVX2 checked above.
        unsafe {
            downsample(&pixels, w, &mut actual);
        }
        for (i, v) in actual.into_iter().enumerate() {
            let mut sum = 0;
            for a in 0..4 {
                for b in 0..4 {
                    sum += y(i % (w / 4) * 4 + a, i / (w / 4) * 4 + b);
                }
            }
            assert_eq!(v, (sum / 16) as u8);
        }
        for off in 0..=w - 16 {
            let mut sum = 0;
            for r in (33..49).step_by(2) {
                for x in (off..off + 16).step_by(2) {
                    sum += (y(x, r) - y(x + 1, r)).abs() + (y(x, r) - y(x, r + 1)).abs();
                }
            }
            // SAFETY: AVX2 checked above.
            assert_eq!(
                unsafe { sharp(&pixels[33 * stride + off * 4..], stride) },
                (sum / 64) as u16
            );
        }
    }
}
