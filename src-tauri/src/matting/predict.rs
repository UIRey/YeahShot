use image::{imageops, GrayImage, RgbaImage};
use std::io::{Read, Write};
pub const SIDE: u32 = if cfg!(feature = "inspyrenet-preview") {
    768
} else {
    1024
};

pub fn model_input(src: &RgbaImage) -> RgbaImage {
    #[cfg(feature = "inspyrenet-preview")]
    {
        use fast_image_resize::{
            images::{Image, ImageRef},
            FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
        };
        let mut out = RgbaImage::new(SIDE, SIDE);
        if let (Ok(input), Ok(mut output)) = (
            ImageRef::new(src.width(), src.height(), src.as_raw(), PixelType::U8x4),
            Image::from_slice_u8(SIDE, SIDE, out.as_mut(), PixelType::U8x4),
        ) {
            // Screenshots use straight RGB, as in the original Triangle path.
            let options = ResizeOptions::new()
                .use_alpha(false)
                .resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
            if Resizer::new().resize(&input, &mut output, &options).is_ok() {
                return out;
            }
        }
    }
    imageops::resize(src, SIDE, SIDE, imageops::FilterType::Triangle)
}

/// A second orientation lets the same network see parts missed by the first
/// pass. Invert the transform before guided filtering against the source.
pub fn predict(
    src: &RgbaImage,
    retry: bool,
    input: &mut impl Write,
    output: &mut impl Read,
) -> std::io::Result<GrayImage> {
    let mut square = model_input(src);
    if retry {
        square = imageops::rotate90(&square)
    }
    let mut rgb = Vec::with_capacity((SIDE * SIDE * 3) as usize);
    for p in square.pixels() {
        rgb.extend_from_slice(&p.0[..3]);
    }
    input.write_all(b"MTG1")?;
    input.write_all(&rgb)?;
    input.flush()?;
    let mut mask = GrayImage::new(SIDE, SIDE);
    output.read_exact(mask.as_mut())?;
    Ok(if retry {
        imageops::rotate270(&mask)
    } else {
        mask
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_restores_asymmetric_landmarks() {
        let mut img = RgbaImage::new(SIDE, SIDE);
        img[(10, 57)] = image::Rgba([253, 2, 1, 255]);
        let mut response = GrayImage::new(SIDE, SIDE);
        response[(SIDE - 1 - 57, 10)] = image::Luma([201]);
        let mut bytes = Vec::new();
        let out = predict(&img, true, &mut bytes, &mut response.as_raw().as_slice()).unwrap();
        assert_eq!(bytes[4 + 3 * (10 * SIDE + SIDE - 1 - 57) as usize], 253);
        assert_eq!(out[(10, 57)][0], 201);
    }
}
