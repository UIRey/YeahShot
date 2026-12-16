use image::{buffer::ConvertBuffer, imageops::FilterType, ImageBuffer, RgbImage, Rgba};

/// Match DynamicImage::resize without making a full-size copy of the input.
pub(crate) fn fit_rgb(
    rgba: &[u8],
    width: u32,
    height: u32,
    max_edge: u32,
    filter: FilterType,
) -> Option<RgbImage> {
    if width == 0 || height == 0 {
        return None;
    }
    let src = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, rgba)?;
    if width.max(height) <= max_edge {
        return Some(src.convert());
    }
    let scale = f64::from(max_edge) / f64::from(width.max(height));
    let scaled = |v: u32| ((f64::from(v) * scale).round() as u32).max(1);
    #[cfg(target_arch = "x86_64")]
    if (matches!(filter, FilterType::Triangle) && max_edge > 0 && scaled(height) >= 4)
        || (matches!(filter, FilterType::Lanczos3)
            && use_rows(width, height, scaled(width), scaled(height)))
    {
        let (w, h) = (scaled(width), scaled(height));
        return RgbImage::from_raw(w, h, resize_rows::<3>(&src, w, h, filter, true));
    }
    Some(image::imageops::resize(&src, scaled(width), scaled(height), filter).convert())
}

pub(crate) fn resize_rgba(
    src: &ImageBuffer<Rgba<u8>, &[u8]>,
    w: u32,
    h: u32,
    filter: FilterType,
) -> Vec<u8> {
    #[cfg(target_arch = "x86_64")]
    if matches!(filter, FilterType::CatmullRom | FilterType::Lanczos3)
        && use_rows(src.width(), src.height(), w, h)
    {
        return resize_rows::<4>(src, w, h, filter, true);
    }
    image::imageops::resize(src, w, h, filter).into_raw()
}

// Keep the reference path when the row and horizontal weight table could
// cost more than image's intermediate RGBA32F frame (e.g. thin strips).
#[cfg(target_arch = "x86_64")]
fn use_rows(width: u32, height: u32, w: u32, h: u32) -> bool {
    width > 0
        && height > 0
        && w > 0
        && h > 0
        && (width, height) != (w, h)
        && u64::from(width) * u64::from(h) >= 8 * u64::from(width.max(w)) + 256
}

// Match image 0.25.10's sample centers, normalization and f32 operation
// order. In particular, simplifying the cubic before rounding changes ties.
#[cfg(target_arch = "x86_64")]
fn weight(filter: FilterType, x: f32) -> f32 {
    let a = x.abs();
    match filter {
        FilterType::Triangle => (1.0 - a).max(0.0),
        FilterType::CatmullRom => {
            let numerator = if a < 1.0 {
                9.0 * a.powi(3) - 15.0 * a.powi(2) + 6.0
            } else if a < 2.0 {
                -3.0 * a.powi(3) + 15.0 * a.powi(2) - 24.0 * a + 12.0
            } else {
                0.0
            };
            numerator / 6.0
        }
        FilterType::Lanczos3 if a < 3.0 => {
            fn sinc(x: f32) -> f32 {
                if x == 0.0 {
                    return 1.0;
                }
                let t = x * std::f32::consts::PI;
                t.sin() / t
            }
            sinc(x) * sinc(x / 3.0)
        }
        _ => 0.0,
    }
}

/// Append exactly one output row. Horizontal collages interleave the rows
/// of several images, so each sampler owns only its weights and scratch row.
pub(crate) fn collage_rows<'a>(
    rgba: &'a [u8],
    width: u32,
    height: u32,
    w: u32,
    h: u32,
) -> Option<impl FnMut(usize, &mut Vec<u8>) + 'a> {
    let src = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, rgba)?;
    let mut pixels = std::borrow::Cow::Borrowed(rgba);
    #[cfg(target_arch = "x86_64")]
    let mut sampler = None;
    if (width, height) != (w, h) {
        #[cfg(target_arch = "x86_64")]
        if use_rows(width, height, w, h) {
            sampler = Some(Box::new(row_sampler::<4>(
                &src,
                w,
                h,
                FilterType::CatmullRom,
                true,
            )));
        }
        #[cfg(target_arch = "x86_64")]
        let fallback = sampler.is_none();
        #[cfg(not(target_arch = "x86_64"))]
        let fallback = true;
        if fallback {
            pixels = std::borrow::Cow::Owned(
                image::imageops::resize(&src, w, h, FilterType::CatmullRom).into_raw(),
            );
        }
    }
    let stride = w as usize * 4;
    Some(move |y: usize, dst: &mut Vec<u8>| {
        #[cfg(target_arch = "x86_64")]
        if let Some(sample) = &mut sampler {
            let start = dst.len();
            dst.resize(start + stride, 0);
            sample(y, &mut dst[start..]);
            return;
        }
        dst.extend_from_slice(&pixels[y * stride..(y + 1) * stride]);
    })
}

#[cfg(target_arch = "x86_64")]
fn resize_rows<const CHANNELS: usize>(
    src: &ImageBuffer<Rgba<u8>, &[u8]>,
    out_w: u32,
    out_h: u32,
    filter: FilterType,
    allow_avx2: bool,
) -> Vec<u8> {
    let mut sample = row_sampler::<CHANNELS>(src, out_w, out_h, filter, allow_avx2);
    let stride = out_w as usize * CHANNELS;
    let mut output = vec![0u8; stride * out_h as usize];
    for (y, dest) in output.chunks_exact_mut(stride).enumerate() {
        sample(y, dest);
    }
    output
}

/// Preserve vertical-first accumulation and final per-channel rounding.
#[cfg(target_arch = "x86_64")]
fn row_sampler<'a, const CHANNELS: usize>(
    src: &ImageBuffer<Rgba<u8>, &'a [u8]>,
    out_w: u32,
    out_h: u32,
    filter: FilterType,
    allow_avx2: bool,
) -> impl FnMut(usize, &mut [u8]) + 'a {
    use safe_arch::*;
    let (width, height) = (src.width() as usize, src.height() as usize);
    let rgba = *src.as_raw();
    let (out_w, out_h) = (out_w as usize, out_h as usize);
    let weights = move |input: usize, output: usize, index: usize, taps: &mut Vec<f32>| {
        let ratio = input as f32 / output as f32;
        let scale = ratio.max(1.0);
        let radius = scale
            * match filter {
                FilterType::Triangle => 1.0,
                FilterType::CatmullRom => 2.0,
                FilterType::Lanczos3 => 3.0,
                _ => unreachable!(),
            };
        let center = (index as f32 + 0.5) * ratio;
        let start = ((center - radius).floor() as usize).min(input - 1);
        let end = ((center + radius).ceil() as usize).clamp(start + 1, input);
        taps.clear();
        let mut sum = 0.0;
        for x in start..end {
            let k = weight(filter, (x as f32 - (center - 0.5)) / scale);
            taps.push(k);
            sum += k;
        }
        for weight in taps {
            *weight /= sum;
        }
        start
    };
    let mut row = vec![m128::default(); width];
    let avx2 = allow_avx2 && width >= 8 && std::is_x86_feature_detected!("avx2");
    let mut taps = Vec::new();
    let mut kernel = Vec::new();
    let mut spans = Vec::with_capacity(out_w);
    for x in 0..out_w {
        let start = weights(width, out_w, x, &mut taps);
        spans.push((start, kernel.len(), taps.len()));
        kernel.extend_from_slice(&taps);
    }
    move |y: usize, dest: &mut [u8]| {
        debug_assert!(y < out_h);
        debug_assert_eq!(dest.len(), out_w * CHANNELS);
        let start = weights(height, out_h, y, &mut taps);
        if avx2 {
            let range = start * width * 4..(start + taps.len()) * width * 4;
            // SAFETY: CPU support checked here, row spans validated in the kernel.
            unsafe {
                vertical_avx2(&mut row, &rgba[range], &taps);
            }
        } else {
            row.fill(m128::default());
            for (i, &k) in taps.iter().enumerate() {
                let offset = (start + i) * width * 4;
                let pixels = rgba[offset..offset + width * 4].chunks_exact(4);
                let scale = set_splat_m128(k);
                for (acc, pixel) in row.iter_mut().zip(pixels) {
                    let packed = set_i32_m128i_s(i32::from_le_bytes(pixel.try_into().unwrap()));
                    let words = unpack_low_i8_m128i(packed, m128i::default());
                    let values = unpack_low_i16_m128i(words, m128i::default());
                    *acc += convert_to_m128_from_i32_m128i(values) * scale;
                }
            }
        }
        for (&(x, k, len), pixel) in spans.iter().zip(dest.chunks_exact_mut(CHANNELS)) {
            let mut sum = m128::default();
            for (&v, &weight) in row[x..x + len].iter().zip(&kernel[k..k + len]) {
                sum += v * set_splat_m128(weight);
            }
            pixel.copy_from_slice(&rounded_rgba(sum)[..CHANNELS]);
        }
    }
}

/// Equivalent to round() followed by a saturating u8 cast. Compare the
/// fraction directly: adding 0.5 first can round 0.49999997 up to 1.
#[cfg(target_arch = "x86_64")]
#[inline]
fn rounded_rgba(value: safe_arch::m128) -> [u8; 4] {
    use safe_arch::*;
    let whole = truncate_m128_to_m128i(value);
    let frac = value - convert_to_m128_from_i32_m128i(whole);
    let mask = cmp_ge_mask_m128(frac, set_splat_m128(0.5));
    // True lanes are -1. Negative results saturate to zero in the last pack.
    let rounded = sub_i32_m128i(whole, cast_to_m128i_from_m128(mask));
    let words = pack_i32_to_i16_m128i(rounded, rounded);
    get_i32_from_m128i_s(pack_i16_to_u8_m128i(words, words)).to_le_bytes()
}

/// Two RGBA pixels per vector, four independent accumulators. Keep the
/// original vertical tap order and separate f32 multiply and add operations.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vertical_avx2(row: &mut [safe_arch::m128], src: &[u8], weights: &[f32]) {
    use std::arch::x86_64::*;
    let width = row.len();
    let stride = width * 4;
    assert_eq!(src.len(), stride * weights.len());
    let bulk = width / 8 * 8;
    for x in (0..bulk).step_by(8) {
        let mut sums = [_mm256_setzero_ps(); 4];
        for (y, &weight) in weights.iter().enumerate() {
            let scale = _mm256_set1_ps(weight);
            // Each eight-pixel block ends in this row. The last load covers
            // bytes 24..32 only. No input or output alignment is required.
            let p = src.as_ptr().add(y * stride + x * 4);
            macro_rules! tap {
                ($i:literal) => {{
                    let bytes = _mm_loadl_epi64(p.add($i * 8).cast());
                    let values = _mm256_cvtepi32_ps(_mm256_cvtepu8_epi32(bytes));
                    sums[$i] = _mm256_add_ps(sums[$i], _mm256_mul_ps(values, scale));
                }};
            }
            tap!(0);
            tap!(1);
            tap!(2);
            tap!(3);
        }
        for (k, sum) in sums.into_iter().enumerate() {
            _mm256_storeu_ps(row.as_mut_ptr().add(x + k * 2).cast(), sum);
        }
    }
    for x in bulk..width {
        let mut sum = _mm_setzero_ps();
        for (y, &weight) in weights.iter().enumerate() {
            let p = src.as_ptr().add(y * stride + x * 4);
            let bytes = _mm_cvtsi32_si128(std::ptr::read_unaligned(p.cast::<i32>()));
            let values = _mm_cvtepi32_ps(_mm_cvtepu8_epi32(bytes));
            sum = _mm_add_ps(sum, _mm_mul_ps(values, _mm_set1_ps(weight)));
        }
        _mm_storeu_ps(row.as_mut_ptr().add(x).cast(), sum);
    }
}

#[test]
fn borrowed_resizing_matches_original_pixels() {
    for (w, h) in [(9, 19), (713, 437), (537, 845), (1, 642)] {
        let rgba: Vec<u8> = (0..w * h * 4)
            .map(|i| ((i * 131 + i / 7) % 251) as u8)
            .collect();
        for filter in [FilterType::Triangle, FilterType::Lanczos3] {
            let img = image::RgbaImage::from_raw(w, h, rgba.clone()).unwrap();
            let original = image::DynamicImage::ImageRgba8(img);
            let expected = if w.max(h) > 480 {
                original.resize(480, 480, filter).to_rgb8()
            } else {
                original.to_rgb8()
            };
            assert!(fit_rgb(&rgba, w, h, 480, filter).unwrap() == expected);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn vector_rounding_matches_half_ties_and_saturation() {
    for i in -512..=768 {
        let x = i as f32 + 0.5;
        let values = [x.next_down(), x, x.next_up(), i as f32];
        assert_eq!(rounded_rgba(values.into()), values.map(|v| v.round() as u8));
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn streaming_filters_match_reference_for_both_vertical_paths() {
    use FilterType::*;
    let mut state = 701u32;
    for i in 0..80 {
        let (w, h, tw, th) = match i {
            0 => (1, 1, 100, 100),
            1 => (2, 51, 1, 97),
            2 => (511, 8, 127, 1),
            3 => (301, 251, 301, 251),
            4 => (1001, 701, 333, 234),
            _ => (i + 1, 1 + i * 47 % 123, 1 + i * 11 % 137, 1 + i * 17 % 161),
        };
        let data = (0..w * h * 4)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect::<Vec<_>>();
        let src = ImageBuffer::<Rgba<u8>, _>::from_raw(w, h, data.as_slice()).unwrap();
        for filter in [Triangle, CatmullRom, Lanczos3] {
            let expected = image::imageops::resize(&src, tw, th, filter);
            let actual = resize_rgba(&src, tw, th, filter);
            assert!(
                actual == *expected.as_raw(),
                "{filter:?} {w}x{h} -> {tw}x{th}"
            );
            if (w, h) != (tw, th) {
                for avx2 in [false, true] {
                    let rgba = resize_rows::<4>(&src, tw, th, filter, avx2);
                    assert!(rgba == *expected.as_raw(), "{filter:?} {i} avx2={avx2}");
                    let rgb = resize_rows::<3>(&src, tw, th, filter, avx2);
                    assert!(rgb
                        .chunks_exact(3)
                        .zip(expected.pixels())
                        .all(|(a, b)| a == &b.0[..3]));
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn streaming_triangle_matches_reference() {
    let mut state = 123456789u32;
    for (w, h, limit) in [
        (17, 13, 12),
        (301, 97, 82),
        (551, 1001, 340),
        (1783, 761, 340),
        (1920, 1080, 480),
        (513, 512, 511),
        (340, 7, 205),
        (5, 489, 401),
    ] {
        let mut image = image::RgbaImage::new(w, h);
        for v in image.as_mut() {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            *v = (state >> 24) as u8;
        }
        let actual = fit_rgb(&image, w, h, limit, FilterType::Triangle).unwrap();
        let expected = image::DynamicImage::ImageRgba8(image)
            .resize(limit, limit, FilterType::Triangle)
            .to_rgb8();
        assert_eq!(actual.dimensions(), expected.dimensions());
        assert!(actual == expected, "{w}x{h} => {limit}");
    }
}
