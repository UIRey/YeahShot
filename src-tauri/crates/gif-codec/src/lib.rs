//! Desktop GIF encoding. The Tauri session only owns recording state.
//! Keep this CPU-bound crate separate so its hot loops can use speed optimization.
mod buffered;
#[cfg(target_arch = "x86_64")]
mod neural;
use buffered::Input;
pub use buffered::{encode_buffered, prepare_previous, BufferedFrame};
use gif::{DisposalMethod, Encoder, Frame, Repeat};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

/// Explicit stream requests may use AVX2 unless disabled by the user.
/// The original colour quantizer is always available.
pub fn fast_quant_available() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ENABLED.get_or_init(|| {
            std::env::var("YEAHSHOT_FAST_GIF").as_deref() != Ok("0")
                && is_x86_feature_detected!("avx2")
        })
    }
    #[cfg(not(target_arch = "x86_64"))]
    false
}

#[derive(Debug, Clone)]
pub struct RecordedFrame {
    /// Output-scaled RGBA pixels (`out_w * out_h * 4`)
    pub rgba: Vec<u8>,
    /// Display duration in milliseconds (coalesced when adjacent frames are identical)
    pub delay_ms: u32,
}

/// Pure-Rust GIF89a encoder with sub-rectangle dirty bounding box + composite delta transparency.
/// Produces sharp, compact looping GIFs directly playable in browsers, WeChat, Feishu, and QQ.
pub fn encode_gif_bytes(
    width: u32,
    height: u32,
    frames: &[RecordedFrame],
    speed: i32,
    progress: Option<&Arc<AtomicU8>>,
) -> Result<Vec<u8>, String> {
    encode_recording(width, height, frames, speed, progress.map(Arc::downgrade))
}

// Probe contiguous runs across the frame. A few repeating colours favour
// the normal direct cache. This decision never changes the trained palette.
#[cfg(target_arch = "x86_64")]
fn prefer_grouped(pixels: &[u8]) -> bool {
    if pixels.len() < 4 * 65536 {
        return false;
    }
    let mut seen = vec![1u32; 4096];
    let mut hits = 0;
    for region in pixels.chunks_exact((pixels.len() / 128) * 4).take(32) {
        for p in region.chunks_exact(4).take(128) {
            let key = u32::from_le_bytes(p.try_into().unwrap());
            let slot = &mut seen[(key.wrapping_mul(0x9e3779b9) >> 20) as usize];
            if *slot == key {
                hits += 1;
                if hits >= 256 {
                    return false;
                }
            }
            *slot = key;
        }
    }
    true
}

/// Inputs here are already normalized to opaque RGB or transparent black.
/// Keep gif's palette selection and NeuQuant training unchanged. A direct
/// mapped cache saves repeated nearest-colour searches on desktop content.
fn indexed_frame(w: u16, h: u16, pixels: &[u8], speed: i32, _fast: bool) -> Frame<'static> {
    let mut colors = std::collections::HashSet::new();
    // A bounded probe keeps the exact-palette path for simple images.
    let rich = pixels
        .chunks_exact(4)
        .step_by((pixels.len() / 32768).max(1))
        .take(8192)
        .any(|p| colors.insert(p) && colors.len() > 256);
    if !rich && pixels.len() < 4096 * 4 {
        return Frame::from_rgba_speed(w, h, &mut pixels.to_vec(), speed);
    }
    if !rich {
        // Sampling can miss rare colours. Verify the full image with a
        // small direct cache before using gif's exact sorted RGBA palette.
        let mut seen = [1u32; 512]; // invalid normalized alpha
        let overflow = pixels.len() > 8192 * 4
            && pixels.chunks_exact(4).any(|p| {
                let key = u32::from_le_bytes(p.try_into().unwrap());
                let slot = &mut seen[(key.wrapping_mul(0x9e3779b9) >> 23) as usize];
                if *slot == key {
                    return false;
                }
                *slot = key;
                colors.insert(p) && colors.len() > 256
            });
        if !overflow {
            let mut palette: Vec<[u8; 4]> =
                colors.into_iter().map(|p| p.try_into().unwrap()).collect();
            palette.sort_unstable();
            let rgb: Vec<_> = palette.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
            return map_colors::<9>(
                w,
                h,
                pixels,
                |p| palette.binary_search(&p.try_into().unwrap()).unwrap(),
                rgb,
            );
        }
    }
    #[cfg(target_arch = "x86_64")]
    if fast_quant_available() {
        let grouped = prefer_grouped(pixels);
        if _fast || grouped {
            let palette = if _fast {
                // SAFETY: fast_quant_available checks AVX2.
                unsafe { neural::Palette::train(speed, pixels) }
            } else {
                // Batch mode keeps the original training and sorted palette.
                let trained = color_quant::NeuQuant::new(speed, 256, pixels);
                neural::Palette::from_sorted(std::array::from_fn(|i| trained.lookup(i).unwrap()))
            };
            if grouped {
                // SAFETY: same AVX2 check. Inputs are opaque or transparent black.
                let (ids, transparent) = unsafe { palette.grouped(pixels) };
                return Frame::from_palette_pixels(w, h, ids, palette.color_map_rgb(), transparent);
            }
            return map_colors::<12>(
                w,
                h,
                pixels,
                |p| palette.index_of(p),
                palette.color_map_rgb(),
            );
        }
    }
    let palette = color_quant::NeuQuant::new(speed, 256, pixels);
    map_colors::<12>(
        w,
        h,
        pixels,
        |p| palette.index_of(p),
        palette.color_map_rgb(),
    )
}

fn map_colors<const BITS: u32>(
    w: u16,
    h: u16,
    pixels: &[u8],
    index_of: impl Fn(&[u8]) -> usize,
    rgb: Vec<u8>,
) -> Frame<'static> {
    let mut cache = vec![(1u32, 0u8); 1 << BITS]; // 1 cannot be a normalized RGBA key
    let mut transparent = None;
    let mut indices = Vec::with_capacity(pixels.len() / 4);
    for p in pixels.chunks_exact(4) {
        let key = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
        let slot = &mut cache[(key.wrapping_mul(0x9e3779b9) >> (32 - BITS)) as usize];
        if slot.0 != key {
            *slot = (key, index_of(p) as u8);
        }
        if key == 0 {
            transparent = Some(slot.1);
        }
        indices.push(slot.1);
    }
    Frame::from_palette_pixels(w, h, indices, rgb, transparent)
}

// The session owns the only strong progress reference. Replacing the session
// or starting another take invalidates outstanding jobs at the next frame.
pub fn encode_recording(
    width: u32,
    height: u32,
    frames: &[RecordedFrame],
    speed: i32,
    progress: Option<std::sync::Weak<AtomicU8>>,
) -> Result<Vec<u8>, String> {
    let fast = std::env::var("YEAHSHOT_FAST_GIF").as_deref() == Ok("1");
    encode_iter(
        width,
        height,
        frames
            .iter()
            .map(|f| Input::Raw(std::borrow::Cow::Borrowed(f))),
        speed,
        progress,
        fast,
        false,
    )
}

/// Consume frames as they arrive. This is a lossless handoff of input frames;
/// callers must supply already coalesced delays. No implicit frame dropping.
pub fn encode_stream(
    width: u32,
    height: u32,
    frames: impl Iterator<Item = RecordedFrame>,
    speed: i32,
) -> Result<Vec<u8>, String> {
    encode_iter(
        width,
        height,
        frames.map(|f| Input::Raw(std::borrow::Cow::Owned(f))),
        speed,
        None,
        true,
        false,
    )
}

fn encode_iter<'a>(
    width: u32,
    height: u32,
    frames: impl IntoIterator<Item = Input<'a>>,
    speed: i32,
    progress: Option<std::sync::Weak<AtomicU8>>,
    fast: bool,
    prepared: bool,
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("GIF 尺寸无效".to_string());
    }
    if width > u16::MAX as u32 || height > u16::MAX as u32 {
        return Err("GIF 尺寸超出格式上限".to_string());
    }
    let mut frames = frames.into_iter().peekable();
    if frames.peek().is_none() {
        return Err("未录到有效画面帧".to_string());
    }

    let w = width as usize;
    let h = height as usize;
    let expected_len = w * h * 4;
    let quant_speed = speed.clamp(1, 30);

    let total = frames.size_hint().0.max(1);
    let mut out = Vec::with_capacity(total.min(64) * 16 * 1024);
    {
        let mut encoder = Encoder::new(&mut out, width as u16, height as u16, &[])
            .map_err(|e| format!("初始化 GIF 编码器失败: {e}"))?;
        encoder
            .set_repeat(Repeat::Infinite)
            .map_err(|e| format!("设置循环播放失败: {e}"))?;

        // Track the composite RGB pixels already painted on screen so delta transparency never drifts
        let mut ref_rgb: Vec<u8> = Vec::new();
        for (idx, frame) in frames.enumerate() {
            let (mut gif_frame, delay) = match frame {
                Input::Raw(rec) => {
                    if rec.rgba.len() != expected_len {
                        return Err(format!(
                            "第 {idx} 帧像素大小不匹配 (got {}, expected {expected_len})",
                            rec.rgba.len()
                        ));
                    }
                    if idx == 0 {
                        let mut first = rec.rgba.clone();
                        for px in first.chunks_exact_mut(4) {
                            px[3] = 255;
                        }
                        if !prepared {
                            ref_rgb = buffered::reference(&first);
                        }
                        (
                            indexed_frame(width as u16, height as u16, &first, quant_speed, fast),
                            rec.delay_ms,
                        )
                    } else {
                        let temp = buffered::delta(&rec, &mut ref_rgb, w);
                        (index_delta(&temp, quant_speed, fast), rec.delay_ms)
                    }
                }
                Input::Prepared(d) => (index_delta(d, quant_speed, fast), d.pixels.delay_ms),
            };
            gif_frame.delay = ((delay + 5) / 10).clamp(2, 600) as u16;
            gif_frame.dispose = DisposalMethod::Keep;
            encoder
                .write_frame(&gif_frame)
                .map_err(|e| format!("写入 GIF 第 {idx} 帧失败: {e}"))?;

            if let Some(job) = &progress {
                let prog = job.upgrade().ok_or_else(|| "录制已取消".to_string())?;
                let pct = (((idx + 1) * 100) / total).min(100) as u8;
                prog.store(pct, Ordering::Relaxed);
            }
        }
    }

    Ok(out)
}

fn index_delta(delta: &buffered::Delta, speed: i32, fast: bool) -> Frame<'static> {
    let mut f = indexed_frame(delta.width, delta.height, &delta.pixels.rgba, speed, fast);
    f.left = delta.left;
    f.top = delta.top;
    f
}

// Locate the outermost changed rows first. Interior rows can only widen
// the rectangle, never change its height. Ignore input alpha as in delta_row.
fn bounds(src: &[u8], reference: &[u8], w: usize) -> Option<(usize, usize, usize, usize)> {
    let h = src.len() / (4 * w);
    let row = |y: usize| {
        let base = y * w;
        (
            &src[4 * base..4 * (base + w)],
            &reference[3 * base..3 * (base + w)],
        )
    };
    let first = |y, end: usize| {
        let (a, b) = row(y);
        #[cfg(not(target_arch = "x86_64"))]
        let skip = 0;
        #[cfg(target_arch = "x86_64")]
        let mut skip = 0;
        #[cfg(target_arch = "x86_64")]
        if end >= 16 && std::is_x86_feature_detected!("ssse3") {
            // SAFETY: checked the feature above.
            skip = unsafe { unchanged_prefix(&a[..4 * end], &b[..3 * end]) };
        }
        (skip..end).find(|&x| changed(&a[4 * x..], &b[3 * x..]))
    };
    let (top, mut left) = (0..h).find_map(|y| first(y, w).map(|x| (y, x)))?;
    let bottom = (top + 1..h)
        .rev()
        .find(|&y| first(y, w).is_some())
        .unwrap_or(top);
    let mut right = left;
    for y in top..=bottom {
        if left == 0 && right == w - 1 {
            break;
        }
        if y > top && left > 0 {
            if let Some(x) = first(y, left) {
                left = x;
            }
        }
        let (a, b) = row(y);
        if let Some(x) = (right + 1..w)
            .rev()
            .find(|&x| changed(&a[4 * x..], &b[3 * x..]))
        {
            right = x;
        }
    }
    Some((left, right, top, bottom))
}

#[inline]
fn changed(p: &[u8], q: &[u8]) -> bool {
    p[0].abs_diff(q[0]) as u16 + p[1].abs_diff(q[1]) as u16 + p[2].abs_diff(q[2]) as u16 > 6
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
fn unchanged_prefix(src: &[u8], reference: &[u8]) -> usize {
    use std::arch::x86_64::*;
    let pack = _mm_setr_epi8(0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1);
    let mut i = 0;
    while i * 3 + 16 <= reference.len() && i * 4 + 16 <= src.len() {
        // SAFETY: both unaligned loads fit. Only the first 12 RGB bytes
        // are compared. Recheck any differing block with the exact threshold.
        unsafe {
            let a = _mm_shuffle_epi8(_mm_loadu_si128(src.as_ptr().add(i * 4).cast()), pack);
            let b = _mm_loadu_si128(reference.as_ptr().add(i * 3).cast());
            if _mm_movemask_epi8(_mm_cmpeq_epi8(a, b)) & 0xfff != 0xfff {
                break;
            }
        }
        i += 4;
    }
    i
}

fn delta_row(src: &[u8], reference: &mut [u8], dest: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("ssse3") {
        // SAFETY: the CPU feature was checked and the slice lengths match.
        let n = unsafe { delta_blocks(src, reference, dest) };
        return tail(&src[4 * n..], &mut reference[3 * n..], &mut dest[4 * n..]);
    }
    tail(src, reference, dest)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
fn delta_blocks(src: &[u8], reference: &mut [u8], dest: &mut [u8]) -> usize {
    use std::arch::x86_64::*;
    let mut i = 0;
    let expand = _mm_setr_epi8(0, 1, 2, -1, 3, 4, 5, -1, 6, 7, 8, -1, 9, 10, 11, -1);
    let pack = _mm_setr_epi8(0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1);
    let rgb = _mm_set1_epi32(0x00ffffff);
    assert_eq!(src.len(), dest.len());
    assert_eq!(src.len() / 4 * 3, reference.len());
    while i * 3 + 16 <= reference.len() {
        // SAFETY: a full 16 bytes remain in all slices. Only the first
        // 12 bytes are committed to the packed reference on each step.
        unsafe {
            let a = _mm_and_si128(rgb, _mm_loadu_si128(src.as_ptr().add(i * 4).cast()));
            let b = _mm_shuffle_epi8(
                _mm_loadu_si128(reference.as_ptr().add(i * 3).cast()),
                expand,
            );
            let d = _mm_or_si128(_mm_subs_epu8(a, b), _mm_subs_epu8(b, a));
            let pairs = _mm_maddubs_epi16(d, _mm_set1_epi8(1));
            let sum = _mm_madd_epi16(pairs, _mm_set1_epi16(1));
            let mask = _mm_cmpgt_epi32(sum, _mm_set1_epi32(6));
            let output = _mm_and_si128(mask, _mm_or_si128(a, _mm_set1_epi32(-16777216)));
            _mm_storeu_si128(dest.as_mut_ptr().add(i * 4).cast(), output);
            let merged = _mm_or_si128(_mm_andnot_si128(mask, b), output);
            let packed: [u8; 16] = std::mem::transmute(_mm_shuffle_epi8(merged, pack));
            reference[i * 3..i * 3 + 12].copy_from_slice(&packed[..12]);
        }
        i += 4;
    }
    i
}
fn tail(src: &[u8], reference: &mut [u8], dest: &mut [u8]) {
    for ((p, q), out) in src
        .chunks_exact(4)
        .zip(reference.chunks_exact_mut(3))
        .zip(dest.chunks_exact_mut(4))
    {
        if changed(p, q) {
            q.copy_from_slice(&p[..3]);
            out[..3].copy_from_slice(q);
            out[3] = 255;
        }
    }
}

#[test]
fn cached_palette_matches_gif_crate() {
    for rich in [false, true] {
        let mut pixels = Vec::new();
        for i in 0..16384usize {
            let n = if rich { i } else { i % 9 };
            let color = [n as u8, (n >> 8) as u8, (n * 13) as u8, 255];
            pixels.extend(if i % 7 == 0 { [0; 4] } else { color });
        }
        let expected = Frame::from_rgba_speed(128, 128, &mut pixels.clone(), 10);
        let got = indexed_frame(128, 128, &mut pixels, 10, true);
        assert_eq!(got.palette, expected.palette);
        assert_eq!(got.transparent, expected.transparent);
        assert!(got.buffer == expected.buffer);
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
#[test]
fn quantizer_matches_original() {
    if !is_x86_feature_detected!("avx2") {
        return;
    }
    let mut seed = 227u32;
    let mut rand = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 24) as u8
    };
    for case in 0..120 {
        let n = match case % 6 {
            0 => 499,
            1 => 1537,
            2 => 10433,
            3 => 16384,
            4 => 67089,
            _ => 259,
        };
        let mut raw = Vec::new();
        for i in 0..n {
            let mut p = [rand(), rand(), rand(), 255];
            if case % 4 == 0 {
                p[1] = 0;
            }
            if case % 5 == 1 {
                p[2] = p[0];
            }
            if case % 7 == 0 {
                p = [0, 0, 0, 255];
            }
            if i % 11 < case % 9 {
                p = [0; 4];
            }
            raw.extend_from_slice(&p);
        }
        for speed in [1, 10, 30] {
            let baseline = color_quant::NeuQuant::new(speed, 256, &raw);
            // SAFETY: runtime feature checked above.
            let fast = unsafe { neural::Palette::train(speed, &raw) };
            assert!(
                baseline.color_map_rgb() == fast.color_map_rgb(),
                "palette {case} speed={speed}"
            );
            for p in raw.chunks_exact(4).step_by(11) {
                assert_eq!(
                    baseline.index_of(p),
                    fast.index_of(p),
                    "index {case} speed={speed}"
                );
            }
        }
    }
}

#[test]
fn packed_delta_matches_scalar_on_odd_rows_and_thresholds() {
    for w in 1..=129 {
        let mut current = vec![0; 4 * w];
        let mut rgb = vec![0; 3 * w];
        for x in 0..w {
            rgb[x * 3..x * 3 + 3].copy_from_slice(&[200, 128, 14]);
            current[x * 4..x * 4 + 4].copy_from_slice(&[200 - (x % 8) as u8, 129, 15, x as u8]);
        }
        let mut expected = rgb.clone();
        let mut a = vec![0; 4 * w];
        let mut b = vec![0; 4 * w];
        tail(&current, &mut expected, &mut a);
        delta_row(&current, &mut rgb, &mut b);
        assert_eq!(a, b);
        assert_eq!(expected, rgb);
    }
}

#[test]
fn bounds_match_full_scan() {
    let mut seed = 321u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) as usize
    };
    for w in 1..=131 {
        for mode in 0..32 {
            let h = 1 + random() % 29;
            let mut src = vec![0; 4 * w * h];
            let reference = vec![80; 3 * w * h];
            let mut expected = None;
            let (mut l, mut r, mut t, mut b) = (w, 0, h, 0);
            for (i, p) in src.chunks_exact_mut(4).enumerate() {
                let delta = match mode {
                    0 => 0,
                    1 => 6,
                    2 => {
                        if i == w * h - 1 {
                            7
                        } else {
                            0
                        }
                    }
                    3 => {
                        if i == 0 {
                            7
                        } else {
                            0
                        }
                    }
                    _ => {
                        if random() % mode == 0 {
                            7
                        } else {
                            random() % 7
                        }
                    }
                };
                p.copy_from_slice(&[80 + delta as u8, 80, 80, random() as u8]);
                if delta > 6 {
                    l = l.min(i % w);
                    r = r.max(i % w);
                    t = t.min(i / w);
                    b = b.max(i / w);
                    expected = Some((l, r, t, b));
                }
            }
            assert_eq!(bounds(&src, &reference, w), expected, "w={w}, mode={mode}");
        }
    }
}

#[test]
fn palette_boundary_and_sampling_aliases() {
    for count in [1, 2, 255, 256, 257, 511] {
        let mut pixels = Vec::new();
        for i in 0..32768 {
            // The 8192-point probe sees only transparent black.
            let n = if i % 4 == 0 {
                0
            } else {
                1 + (i / 4) % (count - 1).max(1)
            };
            pixels.extend(if n == 0 || count == 1 {
                [0; 4]
            } else {
                [(n - 1) as u8, ((n - 1) >> 8) as u8, 0, 255]
            });
        }
        let expected = Frame::from_rgba_speed(256, 128, &mut pixels.clone(), 10);
        for fast in [false, true] {
            let got = indexed_frame(256, 128, &mut pixels, 10, fast);
            assert_eq!(got.palette, expected.palette);
            assert_eq!(got.transparent, expected.transparent);
            assert!(got.buffer == expected.buffer, "colors={count},fast={fast}");
        }
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
#[test]
fn grouped_lookup_matches_neuquant_for_every_pixel() {
    if !is_x86_feature_detected!("avx2") {
        return;
    }
    let mut seed = 12345u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed.to_le_bytes()
    };
    for case in 0..6 {
        let mut data = Vec::new();
        for i in 0..(257 * 257) {
            let [r, g, b, _] = random();
            let p = match case {
                0 => [r, g, b, 255],
                1 => [r, 0, b, 255],
                2 => [r, 255, b, 255],
                3 => [r, 127, b, 255],
                4 if i % 7 == 0 => [0; 4],
                5 => [r & 0xf0, g & 0xf0, b & 0xf0, 255],
                _ => [r, g, b, 255],
            };
            data.extend(p);
        }
        if case == 0 {
            assert!(prefer_grouped(&data));
        }
        let baseline = color_quant::NeuQuant::new(10, 256, &data);
        let palette =
            neural::Palette::from_sorted(std::array::from_fn(|i| baseline.lookup(i).unwrap()));
        // SAFETY: AVX2 was checked above.
        let (ids, transparent) = unsafe { palette.grouped(&data) };
        assert_eq!(
            transparent,
            (case == 4).then(|| baseline.index_of(&[0; 4]) as u8)
        );
        assert_eq!(ids.len(), data.len() / 4);
        for (p, id) in data.chunks_exact(4).zip(ids) {
            assert_eq!(baseline.index_of(p), id as usize, "case={case} p={p:?}");
        }
    }
    assert!(!prefer_grouped(&vec![255; 4 * 65536]));
}
pub mod postprocess;
