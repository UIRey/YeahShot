use clipboard_win::{raw, Clipboard};
use image::RgbaImage;

// Bottom-up BGRA for alpha-aware consumers and padded BGR for legacy readers.
fn dib(img: &RgbaImage, alpha: bool) -> Vec<u8> {
    let header: usize = if alpha { 124 } else { 40 };
    let stride = (img.width() as usize * if alpha { 4 } else { 3 }).next_multiple_of(4);
    let size = stride * img.height() as usize;
    let mut data = vec![0; header + size];
    data[..4].copy_from_slice(&(header as u32).to_le_bytes());
    data[4..8].copy_from_slice(&img.width().to_le_bytes());
    data[8..12].copy_from_slice(&img.height().to_le_bytes());
    data[12] = 1;
    data[14] = if alpha { 32 } else { 24 };
    data[20..24].copy_from_slice(&(size as u32).to_le_bytes());
    if alpha {
        data[16] = 3; // BI_BITFIELDS
        for (slot, mask) in data[40..60].chunks_exact_mut(4).zip([
            0xff0000u32,
            0xff00,
            0xff,
            0xff000000,
            0x73524742,
        ]) {
            slot.copy_from_slice(&mask.to_le_bytes());
        }
        data[108] = 4; // LCS_GM_IMAGES
    }
    for (row, line) in img
        .rows()
        .zip(data[header..].chunks_exact_mut(stride).rev())
    {
        for (p, d) in row.zip(line.chunks_exact_mut(if alpha { 4 } else { 3 })) {
            let [r, g, b, a] = p.0;
            if alpha {
                d.copy_from_slice(&[b, g, r, a]);
            } else {
                d.copy_from_slice(
                    &[b, g, r].map(|c| 255 - (((255 - c) as u16 * a as u16 + 127) / 255) as u8),
                );
            }
        }
    }
    data
}

pub fn copy(img: &RgbaImage, owner: clipboard_win::types::HWND) -> Result<(), String> {
    let png = super::encode_rgba_to_png_bytes(img.as_raw(), img.width(), img.height())
        .ok_or("无法生成图片")?;
    let format = raw::register_format("PNG").ok_or("无法复制图片")?;
    let v5 = dib(img, true);
    let legacy = dib(img, false);
    let _guard = Clipboard::new_attempts_for(owner, 10).map_err(|_| "剪贴板正忙，请重试")?;
    raw::set(format.get(), &png).map_err(|_| "无法复制图片")?;
    raw::set_without_clear(17, &v5).map_err(|_| "无法复制透明位图")?;
    raw::set_without_clear(8, &legacy).map_err(|_| "无法复制兼容位图")?;
    Ok(())
}

#[test]
fn transparent_and_legacy_formats() {
    let img = RgbaImage::from_raw(1, 2, vec![255, 0, 0, 128, 0, 0, 0, 0]).unwrap();
    let png = super::encode_rgba_to_png_bytes(img.as_raw(), 1, 2).unwrap();
    assert_eq!(image::load_from_memory(&png).unwrap().to_rgba8(), img);
    assert_eq!(&dib(&img, true)[124..], &[0, 0, 0, 0, 0, 0, 255, 128]);
    assert_eq!(
        &dib(&img, false)[40..],
        &[255, 255, 255, 0, 127, 127, 255, 0]
    );
}
