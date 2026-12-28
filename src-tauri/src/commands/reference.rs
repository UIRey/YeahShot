//! Build a binary desktop clip from visible board items, in client pixels.
//! The WebView still paints the image. The region punches through empty
//! pixels without adding a second window or replacing the board renderer.
#[cfg(windows)]
use crate::board::{BoardLod, BoardStore};
#[cfg(windows)]
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::GetWindowRect,
};

#[derive(serde::Deserialize)]
pub struct ClipItem {
    id: String,
    lod: String,
    bounds: [i32; 4],
    visible: [i32; 4],
    radius: i32,
}

struct Mask {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Mask {
    fn new(width: usize, height: usize) -> Result<Self, String> {
        let size = width.saturating_mul(height);
        if size == 0 || size > 48_000_000 {
            return Err("请缩小画板窗口后重试".into());
        }
        Ok(Self {
            width,
            height,
            pixels: vec![0; size],
        })
    }

    fn paint(&mut self, item: &ClipItem, image: Option<&image::RgbaImage>) {
        let [l, t, r, b] = item.bounds;
        let [xl, yt, xr, yb] = item.visible;
        if l >= r || t >= b || item.bounds.iter().any(|p| p.unsigned_abs() > 4_000_000) {
            return;
        }
        let (w, h) = (r - l, b - t);
        let radius = item.radius.clamp(0, 128.min(w / 2).min(h / 2));
        let x0 = xl.max(l).max(0);
        let x1 = xr.min(r).min(self.width as i32);
        for y in yt.max(t).max(0)..yb.min(b).min(self.height as i32) {
            let py = y - t;
            let dy = (radius - py.min(h - 1 - py)).max(0);
            for x in x0..x1 {
                let px = x - l;
                let dx = (radius - px.min(w - 1 - px)).max(0);
                if dx * dx + dy * dy > radius * radius {
                    continue;
                }
                if let Some(img) = image {
                    // Use the original bounds, not the clipped rectangle, when
                    // the source extends beyond an edge of the viewport.
                    let sx = ((2 * px as u64 + 1) * img.width() as u64 / (2 * w as u64)) as u32;
                    let sy = ((2 * py as u64 + 1) * img.height() as u64 / (2 * h as u64)) as u32;
                    if img.get_pixel(sx, sy)[3] == 0 {
                        continue;
                    }
                }
                self.pixels[y as usize * self.width + x as usize] = 1;
            }
        }
    }

    // Sorted, non-overlapping rectangles for ExtCreateRegion. Merge identical
    // adjacent rows so a full-screen opaque picture needs just one rectangle.
    fn rectangles(&self) -> Result<Vec<[i32; 4]>, String> {
        let mut rects = Vec::new();
        let mut y = 0;
        while y < self.height {
            let row = &self.pixels[y * self.width..(y + 1) * self.width];
            let mut end = y + 1;
            while end < self.height && row == &self.pixels[end * self.width..(end + 1) * self.width]
            {
                end += 1;
            }
            let mut x = 0;
            while x < self.width {
                if row[x] == 0 {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < self.width && row[x] != 0 {
                    x += 1;
                }
                if rects.len() >= 250_000 {
                    return Err("素材轮廓过于复杂，请减少可见素材".into());
                }
                rects.push([start as i32, y as i32, x as i32, end as i32]);
            }
            y = end;
        }
        if rects.is_empty() {
            return Err("请先将素材移到画板可见区域".into());
        }
        Ok(rects)
    }
}

#[cfg(windows)]
pub(super) fn collect(
    board: &BoardStore,
    private: bool,
    size: (u32, u32),
    items: Vec<ClipItem>,
    valid: impl Fn() -> bool,
) -> Result<Vec<[i32; 4]>, String> {
    let mut mask = Mask::new(size.0 as usize, size.1 as usize)?;
    for item in items {
        if !valid() {
            return Ok(Vec::new());
        }
        // Keep only the recovery hint for its first three seconds.
        if item.id.is_empty() && item.lod == "hint" {
            mask.paint(&item, None);
            continue;
        }
        let Some(meta) = board.get_item(&item.id, private) else {
            continue;
        };
        let mut pixels = None;
        if meta.kind == "image" {
            let lod = match item.lod.as_str() {
                "low" => BoardLod::Low,
                "mid" => BoardLod::Mid,
                _ => BoardLod::Full,
            };
            if let Some((bytes, "image/png")) = board.shared_media(&item.id, lod, private) {
                let reader = image::ImageReader::with_format(
                    std::io::Cursor::new(bytes.as_slice()),
                    image::ImageFormat::Png,
                );
                if let Ok(img) = reader.decode() {
                    if img.color().has_alpha() {
                        pixels = Some(img.into_rgba8());
                    }
                }
            }
        }
        mask.paint(&item, pixels.as_ref());
    }
    mask.rectangles()
}

#[cfg(windows)]
fn region(rects: &[[i32; 4]], x: i32, y: i32) -> Result<HRGN, String> {
    let mut bounds = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    let mut words = Vec::<i32>::with_capacity(8 + 4 * rects.len());
    words.extend([
        std::mem::size_of::<RGNDATAHEADER>() as i32,
        RDH_RECTANGLES as i32,
        rects.len() as i32,
        (rects.len() * 16) as i32,
        0,
        0,
        0,
        0,
    ]);
    for &[l, t, r, b] in rects {
        bounds[0] = bounds[0].min(l + x);
        bounds[1] = bounds[1].min(t + y);
        bounds[2] = bounds[2].max(r + x);
        bounds[3] = bounds[3].max(b + y);
        words.extend([l + x, t + y, r + x, b + y]);
    }
    words[4..8].copy_from_slice(&bounds);
    // RGNDATAHEADER is eight 32-bit words. ExtCreateRegion copies the
    // header and all RECT data before returning.
    let clip = unsafe { ExtCreateRegion(None, (words.len() * 4) as u32, words.as_ptr().cast()) };
    if clip.is_invalid() {
        Err("无法显示素材轮廓".into())
    } else {
        Ok(clip)
    }
}

#[cfg(windows)]
pub(super) fn apply(hwnd: HWND, rects: &[[i32; 4]]) -> Result<(), String> {
    let mut origin = POINT::default();
    let mut bounds = RECT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut bounds).is_err() || !ClientToScreen(hwnd, &mut origin).as_bool()
        {
            return Err("无法定位画板".into());
        }
        let clip = region(rects, origin.x - bounds.left, origin.y - bounds.top)?;
        if SetWindowRgn(hwnd, clip, true) == 0 {
            let _ = DeleteObject(clip);
            return Err("无法显示素材轮廓".into());
        }
    }
    Ok(())
}

// Layer and non-client transitions can replace the window region after
// SetWindowRgn succeeds. Verify the actual shape, including interior holes.
#[cfg(windows)]
pub(super) fn matches_clip(hwnd: HWND, rects: &[[i32; 4]]) -> Result<bool, String> {
    let mut origin = POINT::default();
    let mut bounds = RECT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut bounds).is_err() || !ClientToScreen(hwnd, &mut origin).as_bool()
        {
            return Err("无法定位画板".into());
        }
        let expected = region(rects, origin.x - bounds.left, origin.y - bounds.top)?;
        let actual = CreateRectRgn(0, 0, 0, 0);
        let matches = !actual.is_invalid()
            && GetWindowRgn(hwnd, actual).0 > 0
            && EqualRgn(expected, actual).as_bool();
        let _ = DeleteObject(expected);
        if !actual.is_invalid() {
            let _ = DeleteObject(actual);
        }
        Ok(matches)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows::{core::w, Win32::UI::WindowsAndMessaging::*};

    fn item(id: &str, bounds: [i32; 4]) -> ClipItem {
        ClipItem {
            id: id.to_string(),
            bounds,
            visible: bounds,
            radius: 0,
            lod: "full".into(),
        }
    }

    #[test]
    fn scaled_holes_and_overlapping_cards_use_the_visible_union() {
        let mut pixels = image::RgbaImage::from_pixel(4, 4, image::Rgba([40, 45, 60, 255]));
        for x in 1..3 {
            for y in 1..3 {
                pixels.get_pixel_mut(x, y)[3] = 0;
            }
        }
        let mut mask = Mask::new(8, 8).unwrap();
        let mut card = item("png", [-2, 0, 6, 8]);
        card.visible = [0, 1, 6, 8];
        mask.paint(&card, Some(&pixels));
        assert_eq!(mask.pixels[4 * 8], 0);
        assert_eq!(mask.pixels[4 * 8 + 4], 1);
        assert_eq!(mask.pixels[4], 0);
        mask.paint(&item("second", [1, 3, 3, 5]), None);
        let rects = mask.rectangles().unwrap();
        let clip = region(&rects, 10, 4).unwrap();
        unsafe {
            for y in 0..8 {
                for x in 0..8 {
                    assert_eq!(
                        PtInRegion(clip, 10 + x, 4 + y).as_bool(),
                        mask.pixels[(y * 8 + x) as usize] != 0
                    );
                }
            }
            assert!(PtInRegion(clip, 11, 7).as_bool());
            assert!(!PtInRegion(clip, 10, 7).as_bool());
            assert!(DeleteObject(clip).as_bool());
        }
        assert!(Mask::new(65536, 65536).is_err());
        assert!(Mask::new(20, 20).unwrap().rectangles().is_err());
    }

    #[test]
    fn transparent_board_png_clips_real_window_and_restores() {
        let board = BoardStore::open_at(
            std::env::temp_dir().join(format!("ys-clip-{}", std::process::id())),
        );
        let mut img = image::RgbaImage::from_pixel(100, 100, image::Rgba([255, 0, 0, 255]));
        for x in 20..80 {
            for y in 20..80 {
                img.get_pixel_mut(x, y)[3] = 0;
            }
        }
        let png = crate::commands::encode_rgba_to_png_bytes(&img, 100, 100).unwrap();
        let card = board.push_image(100, 100, png, 1, false, None, true);
        let mut shape = item(&card.id, [0, 0, 100, 100]);
        shape.radius = 8;
        let rects = collect(&board, true, (120, 120), vec![shape], || true).unwrap();
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Reference test"),
                WS_POPUP,
                -20000,
                -20000,
                120,
                120,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let scratch = CreateRectRgn(0, 0, 0, 0);
            for _ in 0..100 {
                super::super::controls::apply_opacity(hwnd, 55).unwrap();
                let mut alpha = 0;
                GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), None).unwrap();
                assert_eq!(alpha, 140);
                apply(hwnd, &rects).unwrap();
                assert!(GetWindowRgn(hwnd, scratch).0 > 0);
                for (x, y, inside) in [
                    (0, 0, false),
                    (12, 12, true),
                    (50, 50, false),
                    (86, 88, true),
                    (110, 90, false),
                ] {
                    assert_eq!(PtInRegion(scratch, x, y).as_bool(), inside);
                }
                assert_ne!(SetWindowRgn(hwnd, None, false), 0);
                super::super::controls::apply_opacity(hwnd, 100).unwrap();
                assert_eq!(
                    GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_LAYERED.0 as isize,
                    0
                );
                assert_eq!(GetWindowRgn(hwnd, scratch).0, 0);
            }
            assert!(DeleteObject(scratch).as_bool());
            DestroyWindow(hwnd).unwrap();
        }
    }
}
