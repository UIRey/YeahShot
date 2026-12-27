//! CPU composition of already captured monitors. Region metadata remains in
//! enumeration order even when physical pixel order is different.
#[derive(Debug, Clone)]
pub(super) struct RawMonitorCapture {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub scale: f32,
    pub is_primary: bool,
    pub rgba: Vec<u8>,
}

pub(super) fn compose(
    mut screens: Vec<RawMonitorCapture>,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
) -> Vec<u8> {
    if screens.len() == 1 {
        return screens.pop().unwrap().rgba;
    }
    let stride = w as usize * 4;
    let size = stride * h as usize;
    // With equal-height adjacent screens every output byte is supplied once.
    // Append full rows into spare capacity without clearing the whole desktop.
    if screens.iter().all(|s| s.y == y && s.h == h) {
        let mut ordered = screens.iter().collect::<Vec<_>>();
        ordered.sort_unstable_by_key(|s| s.x);
        let mut next = x;
        let adjacent = ordered.iter().all(|s| {
            let matches = s.x == next;
            next += s.w as i32;
            matches
        });
        if adjacent && next == x + w as i32 {
            let mut out = Vec::with_capacity(size);
            for row in 0..h as usize {
                for s in &ordered {
                    let bytes = s.w as usize * 4;
                    out.extend_from_slice(&s.rgba[row * bytes..(row + 1) * bytes]);
                }
            }
            return out;
        }
    }
    // Irregular layouts need opaque gaps and last-monitor-wins overlap.
    let mut out = [2u8, 6, 23, 255].repeat(size / 4);
    for s in screens {
        let start = (s.y - y) as usize * stride + (s.x - x) as usize * 4;
        let bytes = s.w as usize * 4;
        for row in 0..s.h as usize {
            let pos = start + row * stride;
            out[pos..pos + bytes].copy_from_slice(&s.rgba[row * bytes..(row + 1) * bytes]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn composition_matches_pixel_reference() {
        for layout in [
            vec![(0, 0, 7, 3)],
            vec![(0, -2, 1, 3), (-3, -2, 3, 3), (1, -2, 7, 3)],
            vec![(0, 2, 4, 3), (0, -2, 4, 4)],
            vec![(-3, 0, 3, 5), (0, 1, 4, 4)],
            vec![(-2, -1, 2, 4), (1, -1, 3, 4)],
            vec![(0, 0, 4, 3), (0, 0, 4, 3)],
            vec![(0, 0, 3, 3), (2, 0, 4, 3), (7, 0, 3, 3)],
        ] {
            let x = layout.iter().map(|s| s.0).min().unwrap();
            let y = layout.iter().map(|s| s.1).min().unwrap();
            let w = layout.iter().map(|s| s.0 + s.2).max().unwrap() - x;
            let h = layout.iter().map(|s| s.1 + s.3).max().unwrap() - y;
            let mut expected = [2u8, 6, 23, 255].repeat((w * h) as usize);
            let mut screens = vec![];
            for (i, (sx, sy, sw, sh)) in layout.into_iter().enumerate() {
                let mut rgba = Vec::new();
                for dy in 0..sh {
                    for dx in 0..sw {
                        let offset = (((sy - y + dy) * w + sx - x + dx) * 4) as usize;
                        let pixel = [dx as u8, dy as u8, i as u8, (dx + dy) as u8];
                        expected[offset..offset + 4].copy_from_slice(&pixel);
                        rgba.extend(pixel);
                    }
                }
                screens.push(RawMonitorCapture {
                    x: sx,
                    y: sy,
                    w: sw as u32,
                    h: sh as u32,
                    scale: 1.,
                    is_primary: i == 0,
                    rgba,
                });
            }
            let ptr = screens[0].rgba.as_ptr();
            let single = screens.len() == 1;
            let got = compose(screens, x, y, w as u32, h as u32);
            assert_eq!(got, expected);
            if single {
                assert_eq!(ptr, got.as_ptr());
            }
        }
    }
}
