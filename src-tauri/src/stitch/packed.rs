//! Wide pan search over the exact step-two sample lattice. A displacement's
//! sign and parity determine which quadrant of samples is needed. Reuse the
//! same scratch space for every quadrant; it fits in the old validity map.
use super::{
    coarse_simd::Counts, eval_ds_shift_robust, is_in_exclude_rect, retain_peak_by, textured_score,
    CoarseScore,
};
use std::arch::x86_64::*;

pub(super) struct Inputs<'a> {
    pub prev: &'a [u8],
    pub cur: &'a [u8],
    pub grad: &'a [u8],
    pub mask: &'a [bool],
    pub w: usize,
    pub h: usize,
    pub exclude: Option<(usize, usize, usize, usize)>,
}

struct Plane<'a> {
    a: &'a [u8],
    b: &'a [u8],
    flags: &'a [u8],
    valid: &'a [u8],
    stride: usize,
}

impl Inputs<'_> {
    fn interior(&self) -> (usize, usize) {
        (
            self.w - 2 * (self.w / 24).min(4),
            self.h - 2 * (self.h / 24).min(4),
        )
    }
    fn pack<'a>(&self, scratch: &'a mut [u8], dx: isize, dy: isize) -> Plane<'a> {
        let (w, h) = self.interior();
        let stride = w.div_ceil(2);
        let n = stride * h.div_ceil(2);
        let (a, other) = scratch.split_at_mut(n);
        let (b, other) = other.split_at_mut(n);
        let (flags, valid) = other.split_at_mut(n);
        let left = (self.w - w) / 2;
        let top = (self.h - h) / 2;
        let parity = |d: isize| d.max(0) as usize & 1;
        let (ax, ay) = (left + parity(dx), top + parity(dy));
        let (bx, by) = (left + parity(-dx), top + parity(-dy));
        let allowed = |x: usize, y: usize| {
            !self.mask[y * self.w + x] && !is_in_exclude_rect(x, y, self.exclude)
        };
        // Padding beyond the last valid column/row is never sampled. The
        // interior margin still guarantees these reads are within the image.
        for j in 0..h.div_ceil(2) {
            let py = ay + 2 * j;
            let cy = by + 2 * j;
            for i in 0..stride {
                let px = ax + 2 * i;
                let cx = bx + 2 * i;
                let p = py * self.w + px;
                let k = j * stride + i;
                a[k] = self.prev[p];
                b[k] = self.cur[cy * self.w + cx];
                flags[k] = if allowed(px, py) {
                    1 + u8::from(self.grad[p] >= 10)
                } else {
                    0
                };
                valid[k] = if allowed(cx, cy) { 255 } else { 0 };
            }
        }
        Plane {
            a,
            b,
            flags,
            valid,
            stride,
        }
    }

    #[target_feature(enable = "avx2")]
    unsafe fn score(&self, plane: &Plane<'_>, dx: isize, dy: isize) -> Option<CoarseScore> {
        let (iw, ih) = self.interior();
        let (x, y) = (dx.unsigned_abs(), dy.unsigned_abs());
        let w = iw.checked_sub(x)?;
        let h = ih.checked_sub(y)?;
        if w <= 8 || h <= 8 || w * h * 10 < self.w * self.h {
            return None;
        }
        if w * h > 4800 && w.div_ceil(2) >= 32 {
            let offset =
                |a: isize, b: isize| b.max(0) as usize / 2 * plane.stride + a.max(0) as usize / 2;
            let m = plane.count(
                offset(dx, dy),
                offset(-dx, -dy),
                w.div_ceil(2),
                h.div_ceil(2),
            );
            if m.n < 48 {
                return None;
            }
            if m.tex_n >= 12 {
                return Some(textured_score(
                    m.inliers,
                    m.n,
                    m.tex_inliers,
                    m.tex_n,
                    m.mad as f64,
                ));
            }
        }
        // The original small-overlap sample grid and low-texture NCC.
        eval_ds_shift_robust(
            None,
            self.prev,
            self.grad,
            self.cur,
            self.mask,
            self.w,
            self.h,
            self.exclude,
            dx,
            dy,
        )
    }

    pub(super) fn search(
        &self,
        mx: isize,
        my: isize,
        peaks: &mut Vec<(isize, isize, f32)>,
    ) -> bool {
        if self.w < 96 || self.h < 48 || !is_x86_feature_detected!("avx2") {
            return false;
        }
        let (w, h) = self.interior();
        let mut scratch = vec![0; 4 * w.div_ceil(2) * h.div_ceil(2)];
        let ranges = |m: isize| [(-m, -1), (m & 1, m)];
        for (lo_y, hi_y) in ranges(my) {
            for (lo_x, hi_x) in ranges(mx) {
                let plane = self.pack(&mut scratch, lo_x, lo_y);
                for dy in (lo_y..=hi_y).step_by(2) {
                    for dx in (lo_x..=hi_x).step_by(2) {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        // SAFETY: runtime AVX2 check above, same sampling phase
                        // throughout both of the step-two ranges.
                        if let Some(m) = unsafe { self.score(&plane, dx, dy) } {
                            if m.inlier >= 0.35 && (m.tex_n < 10 || m.tex_inlier >= 0.28) {
                                retain_peak_by::<true>(peaks, (dx, dy, m.score));
                            }
                        }
                    }
                }
            }
        }
        true
    }
}

impl Plane<'_> {
    #[target_feature(enable = "avx2")]
    unsafe fn count(&self, p: usize, c: usize, width: usize, height: usize) -> Counts {
        assert!(width >= 32 && width <= self.stride && height > 0);
        let step = self.stride;
        let span = (height - 1) * step + width;
        // Validate all four spans before the first unaligned vector load.
        let a = self.a[p..p + span].as_ptr();
        let b = self.b[c..c + span].as_ptr();
        let f = self.flags[p..p + span].as_ptr();
        let v = self.valid[c..c + span].as_ptr();
        let zero = _mm256_setzero_si256();
        let all = _mm256_set1_epi8(-1);
        let mut sums = [zero; 5];
        let end = width / 32 * 32;
        let remaining = (width - end) as i8;
        let reverse = _mm256_set_epi8(
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
            24, 25, 26, 27, 28, 29, 30, 31,
        );
        let tail = _mm256_cmpgt_epi8(_mm256_set1_epi8(remaining), reverse);
        // SAFETY: width >= 32. Full and overlapping final blocks both end
        // within the validated span; only the final remainder contributes.
        for y in 0..height {
            macro_rules! block {
                ($x:expr,$mask:expr) => {{
                    let at = y * step + $x;
                    let flags = _mm256_and_si256(
                        _mm256_and_si256(
                            _mm256_loadu_si256(f.add(at).cast()),
                            _mm256_loadu_si256(v.add(at).cast()),
                        ),
                        $mask,
                    );
                    let keep = _mm256_cmpgt_epi8(flags, zero);
                    let texture = _mm256_cmpgt_epi8(flags, _mm256_set1_epi8(1));
                    let av = _mm256_loadu_si256(a.add(at).cast());
                    let bv = _mm256_loadu_si256(b.add(at).cast());
                    let diff = _mm256_or_si256(_mm256_subs_epu8(av, bv), _mm256_subs_epu8(bv, av));
                    let inlier =
                        _mm256_cmpeq_epi8(_mm256_subs_epu8(diff, _mm256_set1_epi8(8)), zero);
                    let tex_inlier =
                        _mm256_cmpeq_epi8(_mm256_subs_epu8(diff, _mm256_set1_epi8(11)), zero);
                    let penalty = _mm256_min_epu8(diff, _mm256_set1_epi8(32));
                    let add = |sum, value| _mm256_add_epi64(sum, _mm256_sad_epu8(value, zero));
                    sums[0] = add(sums[0], keep);
                    sums[1] = add(sums[1], _mm256_and_si256(keep, inlier));
                    sums[2] = add(sums[2], texture);
                    sums[3] = add(sums[3], _mm256_and_si256(texture, tex_inlier));
                    sums[4] = add(sums[4], _mm256_and_si256(keep, penalty));
                }};
            }
            for x in (0..end).step_by(32) {
                block!(x, all);
            }
            if remaining != 0 {
                block!(width - 32, tail);
            }
        }
        let [n, inliers, tex_n, tex_inliers, mad] = sums.map(|sum| {
            let mut lanes = [0u64; 4];
            _mm256_storeu_si256(lanes.as_mut_ptr().cast(), sum);
            lanes.iter().sum::<u64>() as usize
        });
        Counts {
            n: n / 255,
            inliers: inliers / 255,
            tex_n: tex_n / 255,
            tex_inliers: tex_inliers / 255,
            mad,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_grid_parities_preserve_qualified_peaks() {
        if !is_x86_feature_detected!("avx2") {
            return;
        }
        let (w, h) = (129, 107);
        let prev: Vec<_> = (0..w * h).map(|i| ((i * 61 + i / 11) % 19) as u8).collect();
        let cur: Vec<_> = prev.iter().rev().copied().collect();
        let mask: Vec<_> = (0..w * h).map(|i| i % 17 == 0).collect();
        let grad: Vec<_> = (0..w * h).map(|i| (i % 23) as u8).collect();
        let input = Inputs {
            prev: &prev,
            cur: &cur,
            grad: &grad,
            mask: &mask,
            w,
            h,
            exclude: Some((25, 19, 37, 23)),
        };
        for (mx, my) in [(18, 14), (19, 14), (18, 15), (19, 15)] {
            let mut expected = Vec::new();
            for dy in (-my..=my).step_by(2) {
                for dx in (-mx..=mx).step_by(2) {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    if let Some(m) = eval_ds_shift_robust(
                        None,
                        &prev,
                        &grad,
                        &cur,
                        &mask,
                        w,
                        h,
                        input.exclude,
                        dx,
                        dy,
                    ) {
                        if m.inlier >= 0.35 && (m.tex_n < 10 || m.tex_inlier >= 0.28) {
                            super::super::retain_peak(&mut expected, (dx, dy, m.score));
                        }
                    }
                }
            }
            let mut actual = Vec::new();
            assert!(input.search(mx, my, &mut actual));
            assert_eq!(expected.len(), 12);
            assert_eq!(expected, actual);
        }
    }

    #[test]
    fn every_packed_phase_agrees_with_scalar_and_stable_order() {
        if !is_x86_feature_detected!("avx2") {
            return;
        }
        let mut seed = 1337u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        };
        for (w, h) in [
            (96usize, 48usize),
            (127, 97),
            (128, 98),
            (171, 129),
            (446, 191),
        ] {
            let prev: Vec<_> = (0..w * h).map(|_| next()).collect();
            let cur: Vec<_> = prev.iter().map(|&x| x.wrapping_add(next() % 32)).collect();
            let mask: Vec<_> = (0..w * h).map(|_| next() < 31).collect();
            for threshold in [0, 1, 93, 255] {
                let grad: Vec<_> = (0..w * h)
                    .map(|_| if next() < threshold { 10 } else { 9 })
                    .collect();
                let input = Inputs {
                    prev: &prev,
                    cur: &cur,
                    grad: &grad,
                    mask: &mask,
                    w,
                    h,
                    exclude: Some((27, 17, 31, 44)),
                };
                let mut scratch = vec![0; w * h];
                for dx in -3isize..=3 {
                    for dy in -3isize..=3 {
                        let plane = input.pack(&mut scratch, dx, dy);
                        for jump in [0, 2, 8, 16, 32, 48, 64, 126, 172] {
                            let x = dx + dx.signum() * jump;
                            let y = dy + dy.signum() * (jump / 4 * 2);
                            let reference = eval_ds_shift_robust(
                                None,
                                &prev,
                                &grad,
                                &cur,
                                &mask,
                                w,
                                h,
                                input.exclude,
                                x,
                                y,
                            );
                            assert_eq!(
                                unsafe { input.score(&plane, x, y) },
                                reference,
                                "size={w}x{h} offset=({x},{y})"
                            );
                        }
                    }
                }
            }
        }
        let mut peaks = Vec::new();
        for y in (0..20).rev() {
            for x in (0..20).rev() {
                retain_peak_by::<true>(&mut peaks, (x, y, 1.));
            }
        }
        assert_eq!(peaks, (0..12).map(|x| (x, 0, 1.)).collect::<Vec<_>>());
    }
}
