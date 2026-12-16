use std::borrow::Cow;

/// Checked view into a frozen frame. Each row exposes only selected pixels,
/// even when the next row starts a full desktop stride away.
#[derive(Clone, Copy)]
pub(crate) struct RgbaView<'a> {
    bytes: &'a [u8],
    stride: usize,
    width: u32,
    height: u32,
}

impl<'a> RgbaView<'a> {
    pub(crate) fn new(bytes: &'a [u8], width: u32, height: u32) -> Result<Self, String> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4));
        if width == 0 || height == 0 || expected != Some(bytes.len()) {
            return Err("Invalid RGBA image dimensions or length".into());
        }
        Ok(Self {
            bytes,
            stride: width as usize * 4,
            width,
            height,
        })
    }

    pub(crate) fn crop(self, [x, y, w, h]: [u32; 4]) -> Result<Self, String> {
        if w == 0 || h == 0 {
            return Err("Selection size must be > 0".into());
        }
        let x = x.min(self.width - 1);
        let y = y.min(self.height - 1);
        let width = w.min(self.width - x);
        let height = h.min(self.height - y);
        let start = y as usize * self.stride + x as usize * 4;
        let len = (height - 1) as usize * self.stride + width as usize * 4;
        Ok(Self {
            bytes: &self.bytes[start..start + len],
            stride: self.stride,
            width,
            height,
        })
    }

    pub(crate) fn dimensions(self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(crate) fn row(self, y: usize) -> &'a [u8] {
        let start = y * self.stride;
        &self.bytes[start..start + self.width as usize * 4]
    }

    pub(crate) fn packed(self) -> Cow<'a, [u8]> {
        let size = self.width as usize * self.height as usize * 4;
        if self.bytes.len() == size {
            return Cow::Borrowed(self.bytes);
        }
        let mut pixels = Vec::with_capacity(size);
        for y in 0..self.height as usize {
            pixels.extend_from_slice(self.row(y));
        }
        Cow::Owned(pixels)
    }
}

#[test]
fn views_clip_edges_and_exclude_neighbor_pixels() {
    let bytes: Vec<_> = (0u8..120).collect();
    let frame = RgbaView::new(&bytes, 6, 5).unwrap();
    assert!(matches!(
        frame.crop([0, 1, 6, 3]).unwrap().packed(),
        Cow::Borrowed(_)
    ));
    assert!(matches!(
        frame.crop([2, 1, 3, 1]).unwrap().packed(),
        Cow::Borrowed(_)
    ));
    let crop = frame.crop([2, 1, 3, 3]).unwrap();
    assert_eq!(crop.row(0).as_ptr(), bytes[32..].as_ptr());
    assert_eq!(
        &*crop.packed(),
        [&bytes[32..44], &bytes[56..68], &bytes[80..92]].concat()
    );
    assert_eq!(crop.crop([99, 99, 9, 9]).unwrap().row(0), &bytes[88..92]);
    assert_eq!(frame.crop([5, 3, 3, 3]).unwrap().dimensions(), (1, 2));
    assert!(frame.crop([0, 0, 0, 1]).is_err());
    assert!(RgbaView::new(&bytes, u32::MAX, u32::MAX).is_err());
    assert!(RgbaView::new(&bytes[..119], 6, 5).is_err());
}
