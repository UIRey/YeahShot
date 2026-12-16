//! SSE2 coarse search, with the same pixels and score as the scalar evaluator.
//! Use the scalar evaluator for small overlaps and low-texture NCC.
use safe_arch::*;

pub(super) fn validity(
    mask: &[bool],
    width: usize,
    exclude: Option<(usize, usize, usize, usize)>,
) -> Vec<u8> {
    mask.iter()
        .enumerate()
        .map(|(i, &hidden)| {
            if hidden || super::is_in_exclude_rect(i % width, i / width, exclude) {
                0
            } else {
                255
            }
        })
        .collect()
}

#[derive(Debug, PartialEq)]
pub(super) struct Counts {
    pub n: usize,
    pub inliers: usize,
    pub tex_n: usize,
    pub tex_inliers: usize,
    pub mad: usize,
}

pub(super) fn count(
    prev: &[u8],
    grad: &[u8],
    cur: &[u8],
    valid: &[u8],
    stride: usize,
    p0: usize,
    c0: usize,
    width: usize,
    height: usize,
) -> Counts {
    debug_assert!(width >= 16);
    let zero = m128i::default();
    let mut sums = [zero; 5];
    // Even sample offsets fill low bytes of 16-bit lanes. A last
    // overlapping load starts at width-16; mask repeated or odd samples.
    let even = m128i::from([255u16; 8]);
    let tail = m128i::from(std::array::from_fn::<u8, 16, _>(|i| {
        let x = width - 16 + i;
        if x >= width / 16 * 16 && x % 2 == 0 {
            255
        } else {
            0
        }
    }));
    for y in (0..height).step_by(2) {
        let p = p0 + y * stride;
        let c = c0 + y * stride;
        let mut accumulate = |x: usize, lanes: m128i| {
            let load = |v: &[u8], i: usize| load_unaligned_m128i(v[i..i + 16].try_into().unwrap());
            let selected = load(valid, p + x) & load(valid, c + x) & lanes;
            let a = load(prev, p + x);
            let b = load(cur, c + x);
            let diff = sub_saturating_u8_m128i(a, b) | sub_saturating_u8_m128i(b, a);
            let le = |v, limit| {
                cmp_eq_mask_i8_m128i(sub_saturating_u8_m128i(v, m128i::from([limit; 16])), zero)
            };
            let texture = bitandnot_m128i(le(load(grad, p + x), 9u8), selected);
            let values = [
                selected,
                selected & le(diff, 8u8),
                texture,
                texture & le(diff, 11u8),
                selected & min_u8_m128i(diff, m128i::from([32u8; 16])),
            ];
            for (acc, v) in sums.iter_mut().zip(values) {
                *acc = add_i64_m128i(*acc, sum_of_u8_abs_diff_m128i(v, zero));
            }
        };
        for i in 0..width / 16 {
            accumulate(i * 16, even);
        }
        if width % 16 != 0 {
            accumulate(width - 16, tail);
        }
    }
    let [n, inliers, tex_n, tex_inliers, mad] = sums.map(|s| {
        let [a, b]: [u64; 2] = s.into();
        (a + b) as usize
    });
    Counts {
        n: n / 255,
        inliers: inliers / 255,
        tex_n: tex_n / 255,
        tex_inliers: tex_inliers / 255,
        mad,
    }
}

#[test]
fn all_candidate_scores_match_scalar() {
    use super::eval_ds_shift_robust;
    let mut state = 123456u32;
    let mut draw = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 24) as u8
    };
    for (w, h) in [(193, 109), (148, 78), (64, 75), (257, 177)] {
        let prev: Vec<_> = (0..w * h).map(|_| draw()).collect();
        let cur: Vec<_> = (0..w * h).map(|_| draw()).collect();
        let mask: Vec<_> = (0..w * h).map(|_| draw() < 24).collect();
        for threshold in [0, 1, 130, 255] {
            let grad: Vec<_> = (0..w * h)
                .map(|_| if draw() < threshold { 10 } else { 9 })
                .collect();
            for exclude in [None, Some((15, 12, 40, 25))] {
                let valid = validity(&mask, w, exclude);
                for dx in -32..=32 {
                    for dy in [-37, -1, 0, 5, 42] {
                        let score = |v| {
                            eval_ds_shift_robust(
                                v, &prev, &grad, &cur, &mask, w, h, exclude, dx, dy,
                            )
                        };
                        assert_eq!(
                            score(None),
                            score(Some(&valid)),
                            "size={w}x{h}, dx={dx}, dy={dy}, threshold={threshold}"
                        );
                    }
                }
            }
        }
    }
}
