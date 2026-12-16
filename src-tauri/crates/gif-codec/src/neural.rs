/*
NeuQuant Neural-Net Quantization Algorithm by Anthony Dekker, 1994.
See "Kohonen neural networks for optimal colour quantization"
in "Network: Computation in Neural Systems" Vol. 5 (1994) pp 351-367.
for a discussion of the algorithm.
See also http://members.ozemail.com.au/~dekker/NEUQUANT.HTML

Incorporated bugfixes and alpha channel handling from pngnq
http://pngnq.sourceforge.net

Copyright (c) 2014 The Piston Developers

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.

NeuQuant Neural-Net Quantization Algorithm
------------------------------------------

Copyright (c) 1994 Anthony Dekker

NEUQUANT Neural-Net quantization algorithm by Anthony Dekker, 1994.
See "Kohonen neural networks for optimal colour quantization"
in "Network: Computation in Neural Systems" Vol. 5 (1994) pp 351-367.
for a discussion of the algorithm.
See also  http://members.ozemail.com.au/~dekker/NEUQUANT.HTML

Any party obtaining a copy of these files from the author, directly or
indirectly, is granted, free of charge, a full and unrestricted irrevocable,
world-wide, paid up, royalty-free, nonexclusive right and license to deal
in this software and documentation files (the "Software"), including without
limitation the rights to use, copy, modify, merge, publish, distribute, sublicense,
and/or sell copies of the Software, and to permit persons who receive
copies from any such party to do so, with the only requirement being
that this copyright notice remain intact.

*/
//! 256-colour NeuQuant, specialized for 4 simultaneous f64 competitors.
//! Derived from color_quant 1.1.0. Keep sampling, tie order and RGBA distances.
use std::arch::x86_64::*;

type Plane = [f64; 256];
#[repr(align(64))]
struct Network {
    black: Plane,
    r: Plane,
    g: Plane,
    b: Plane,
    a: Plane,
    bias: Plane,
    freq: Plane,
}

pub(super) struct Palette {
    colors: [[u8; 4]; 256],
    starts: [u8; 256],
}

impl Network {
    #[target_feature(enable = "avx2")]
    fn compete<const BLACK: bool>(&mut self, pixel: [f64; 4]) -> usize {
        let [r, g, b, a] = pixel.map(|x| _mm256_set1_pd(x));
        let sign = _mm256_set1_pd(-0.0);
        let mut distance = _mm256_set1_pd(f64::MAX);
        let mut adjusted = distance;
        let mut closest = _mm256_setzero_pd();
        let mut biased = closest;
        let mut ids = _mm256_setr_pd(0., 1., 2., 3.);
        for i in (0..256).step_by(4) {
            // SAFETY: i <= 252, all planes have exactly 256 elements.
            unsafe {
                let d = if BLACK {
                    _mm256_loadu_pd(self.black.as_ptr().add(i))
                } else {
                    let db = _mm256_andnot_pd(
                        sign,
                        _mm256_sub_pd(_mm256_loadu_pd(self.b.as_ptr().add(i)), b),
                    );
                    let dr = _mm256_andnot_pd(
                        sign,
                        _mm256_sub_pd(_mm256_loadu_pd(self.r.as_ptr().add(i)), r),
                    );
                    let dg = _mm256_andnot_pd(
                        sign,
                        _mm256_sub_pd(_mm256_loadu_pd(self.g.as_ptr().add(i)), g),
                    );
                    let da = _mm256_andnot_pd(
                        sign,
                        _mm256_sub_pd(_mm256_loadu_pd(self.a.as_ptr().add(i)), a),
                    );
                    _mm256_add_pd(_mm256_add_pd(_mm256_add_pd(db, dr), dg), da)
                };
                let old_bias = _mm256_loadu_pd(self.bias.as_ptr().add(i));
                let score = _mm256_sub_pd(d, old_bias);
                let freq = _mm256_loadu_pd(self.freq.as_ptr().add(i));
                let decayed = _mm256_mul_pd(freq, _mm256_set1_pd(1023. / 1024.));
                _mm256_storeu_pd(self.freq.as_mut_ptr().add(i), decayed);
                _mm256_storeu_pd(
                    self.bias.as_mut_ptr().add(i),
                    _mm256_add_pd(old_bias, decayed),
                );
                closest = _mm256_blendv_pd(closest, ids, _mm256_cmp_pd::<_CMP_LT_OQ>(d, distance));
                biased =
                    _mm256_blendv_pd(biased, ids, _mm256_cmp_pd::<_CMP_LT_OQ>(score, adjusted));
                distance = _mm256_min_pd(distance, d);
                adjusted = _mm256_min_pd(adjusted, score);
                ids = _mm256_add_pd(ids, _mm256_set1_pd(4.));
            }
        }
        let nearest = if BLACK { 0 } else { winner(distance, closest) };
        self.freq[nearest] += 1. / 1024.;
        self.bias[nearest] -= 1.;
        winner(adjusted, biased)
    }

    #[inline]
    fn nudge(&mut self, i: usize, p: [f64; 4], rate: f64) {
        self.r[i] -= rate * (self.r[i] - p[0]);
        self.g[i] -= rate * (self.g[i] - p[1]);
        self.b[i] -= rate * (self.b[i] - p[2]);
        self.a[i] -= rate * (self.a[i] - p[3]);
        self.black[i] = self.b[i] + self.r[i] + self.g[i] + self.a[i];
    }
}

#[inline]
#[target_feature(enable = "avx2")]
fn winner(d: __m256d, ids: __m256d) -> usize {
    // SAFETY: both representations are four f64 lanes.
    let values: [f64; 4] = unsafe { std::mem::transmute(d) };
    let indices: [f64; 4] = unsafe { std::mem::transmute(ids) };
    let mut best = 0;
    for i in 1..4 {
        if values[i] < values[best] || (values[i] == values[best] && indices[i] < indices[best]) {
            best = i;
        }
    }
    indices[best] as usize
}

impl Palette {
    #[target_feature(enable = "avx2")]
    pub(super) fn train(speed: i32, pixels: &[u8]) -> Self {
        let gray = std::array::from_fn(|i| i as f64);
        let mut net = Network {
            black: std::array::from_fn(|i| (3 * i + (i * 16).min(255)) as f64),
            r: gray,
            g: gray,
            b: gray,
            a: std::array::from_fn(|i| (i * 16).min(255) as f64),
            freq: [1. / 256.; 256],
            bias: [0.; 256],
        };
        let len = pixels.len() / 4;
        let samples = len / speed as usize;
        let step = [499, 491, 478, 503]
            .into_iter()
            .find(|k| len % k != 0)
            .unwrap_or(503);
        let period = (samples / 128).max(1);
        let mut alpha = 1024;
        let mut radius = 2048;
        let mut pos = 0;
        for n in 1..=samples {
            let offset = 4 * pos;
            let p = std::array::from_fn(|i| pixels[offset + i] as f64);
            let i = if pixels[offset + 3] == 0 && net.black[0] == 0.0 {
                net.compete::<true>(p)
            } else {
                net.compete::<false>(p)
            };
            let rate = alpha as f64 / 1024.;
            net.nudge(i, p, rate);
            let rad = (radius >> 6) as usize;
            for delta in 1..rad {
                let rr = rad * rad;
                let k = rate * (rr - (delta - 1) * (delta - 1)) as f64 / rr as f64;
                if i + delta < 256 {
                    net.nudge(i + delta, p, k);
                }
                if i > delta {
                    net.nudge(i - delta, p, k);
                }
            }
            pos = (pos + step) % len;
            if n % period == 0 {
                alpha -= alpha / (30 + (speed - 1) / 3);
                radius -= radius / 30;
            }
        }
        let mut colors: [[u8; 4]; 256] = std::array::from_fn(|i| {
            [net.r[i], net.g[i], net.b[i], net.a[i]].map(|v| v.round() as u8)
        });
        for i in 0..256 {
            let mut low = i;
            for j in i + 1..256 {
                if colors[j][1] < colors[low][1] {
                    low = j;
                }
            }
            colors.swap(i, low);
        }
        Self::from_sorted(colors)
    }

    pub(super) fn from_sorted(colors: [[u8; 4]; 256]) -> Self {
        let mut starts = [0; 256];
        let (mut prev, mut first) = (0, 0);
        for (i, c) in colors.iter().enumerate() {
            let green = c[1] as usize;
            if green != prev {
                starts[prev] = ((first + i) / 2) as u8;
                starts[prev + 1..green].fill(i as u8);
                prev = green;
                first = i;
            }
        }
        starts[prev] = ((first + 255) / 2) as u8;
        starts[prev + 1..].fill(255);
        Self { colors, starts }
    }
    pub(super) fn color_map_rgb(&self) -> Vec<u8> {
        let mut rgb = Vec::with_capacity(768);
        for c in &self.colors {
            rgb.extend_from_slice(&c[..3]);
        }
        rgb
    }
    #[inline(always)]
    pub(super) fn index_of(&self, p: &[u8]) -> usize {
        let mut right = self.starts[p[1] as usize] as usize;
        let mut left = right.saturating_sub(1);
        let mut best = 0;
        let mut limit = u32::MAX;
        while right < 256 || left > 0 {
            let mut visit = |idx: usize| {
                let c = self.colors[idx];
                let green = u32::from(c[1].abs_diff(p[1])).pow(2);
                if green >= limit {
                    return false;
                }
                let d = green
                    + u32::from(c[2].abs_diff(p[2])).pow(2)
                    + u32::from(c[0].abs_diff(p[0])).pow(2)
                    + u32::from(c[3].abs_diff(p[3])).pow(2);
                if d < limit {
                    best = idx;
                    limit = d;
                }
                true
            };
            if right < 256 {
                if !visit(right) {
                    break;
                }
                right += 1;
            }
            if left > 0 {
                if !visit(left) {
                    break;
                }
                left -= 1;
            }
        }
        best
    }

    // Pixels with the same green value share the exact NeuQuant search
    // order. Only non-transparent, normalized (alpha 255) pixels enter bins.
    #[target_feature(enable = "avx2")]
    pub(super) fn grouped(&self, pixels: &[u8]) -> (Vec<u8>, Option<u8>) {
        #[derive(Clone, Default)]
        struct Bin {
            keys: [u32; 8],
            positions: [u32; 8],
            len: usize,
        }
        // Replaces the 32 KiB direct cache on high-miss frames.
        let mut bins = vec![Bin::default(); 256];
        let mut indices = vec![0; pixels.len() / 4];
        let mut transparent = None;
        for (i, p) in pixels.chunks_exact(4).enumerate() {
            if p[3] == 0 {
                indices[i] = *transparent.get_or_insert_with(|| self.index_of(p) as u8);
                continue;
            }
            let g = p[1] as usize;
            let bin = &mut bins[g];
            bin.keys[bin.len] = u32::from_le_bytes(p.try_into().unwrap());
            bin.positions[bin.len] = i as u32; // GIF axes are u16
            bin.len += 1;
            if bin.len == 8 {
                let ids = self.lookup8(g, bin.keys);
                for (pos, id) in bin.positions.into_iter().zip(ids) {
                    indices[pos as usize] = id as u8;
                }
                bin.len = 0;
            }
        }
        for bin in bins.iter() {
            for k in 0..bin.len {
                indices[bin.positions[k] as usize] =
                    self.index_of(&bin.keys[k].to_le_bytes()) as u8;
            }
        }
        (indices, transparent)
    }
    #[inline]
    #[target_feature(enable = "avx2")]
    fn lookup8(&self, g: usize, keys: [u32; 8]) -> [i32; 8] {
        // SAFETY: __m256i is exactly eight 32-bit lanes.
        let words: __m256i = unsafe { std::mem::transmute(keys) };
        let rb = _mm256_and_si256(words, _mm256_set1_epi32(0xff00ff));
        let mut right = self.starts[g] as usize;
        let mut left = right.saturating_sub(1);
        let mut best = _mm256_setzero_si256();
        let mut limit = _mm256_set1_epi32(i32::MAX);
        while right < 256 || left > 0 {
            let mut visit = |idx: usize| {
                let c = self.colors[idx];
                let green = (g as i32 - c[1] as i32).pow(2);
                let ga = _mm256_set1_epi32(green + (255 - c[3] as i32).pow(2));
                let x = _mm256_sub_epi16(rb, _mm256_set1_epi32(i32::from_le_bytes(c) & 0xff00ff));
                let d = _mm256_add_epi32(_mm256_madd_epi16(x, x), ga);
                // A lane exits when green >= limit. Its distance cannot win
                // this visit (d >= green), and limit = -1 freezes it thereafter.
                let done = _mm256_cmpgt_epi32(_mm256_set1_epi32(green + 1), limit);
                let win = _mm256_cmpgt_epi32(limit, d);
                best = _mm256_blendv_epi8(best, _mm256_set1_epi32(idx as i32), win);
                limit = _mm256_or_si256(done, _mm256_min_epi32(limit, d));
            };
            if right < 256 {
                visit(right);
                right += 1;
            }
            if left > 0 {
                visit(left);
                left -= 1;
            }
            if _mm256_movemask_ps(_mm256_castsi256_ps(limit)) == 255 {
                break;
            }
        }
        // SAFETY: same lane layout as the input.
        unsafe { std::mem::transmute(best) }
    }
}
