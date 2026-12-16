//! Windows can read an entire tiled desktop with a single SRCCOPY.
//! Reject ambiguous geometry. The caller retains per-monitor capture as fallback.
use super::{capture_region_win32_gdi, GdiSource, Monitor, RawMonitorCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

fn desktop() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

fn tiles(screens: &[RawMonitorCapture], (x, y, w, h): (i32, i32, i32, i32)) -> bool {
    if w <= 0 || h <= 0 || x.checked_add(w).is_none() || y.checked_add(h).is_none() {
        return false;
    }
    let mut remaining = w as i64 * h as i64;
    for (i, s) in screens.iter().enumerate() {
        let r = s.x as i64 + s.w as i64;
        let b = s.y as i64 + s.h as i64;
        if s.w == 0
            || s.h == 0
            || s.x < x
            || s.y < y
            || r > i64::from(x + w)
            || b > i64::from(y + h)
        {
            return false;
        }
        for p in &screens[..i] {
            if i64::from(p.x) < r
                && i64::from(p.y) < b
                && i64::from(s.x) < p.x as i64 + p.w as i64
                && i64::from(s.y) < p.y as i64 + p.h as i64
            {
                return false;
            }
        }
        remaining -= s.w as i64 * s.h as i64;
    }
    remaining == 0
}

pub(super) fn capture(monitors: &[Monitor]) -> Option<(Vec<RawMonitorCapture>, Vec<u8>)> {
    let bounds = desktop();
    let mut screens = Vec::with_capacity(monitors.len());
    for m in monitors {
        screens.push(RawMonitorCapture {
            x: m.x().ok()?,
            y: m.y().ok()?,
            w: m.width().ok()?,
            h: m.height().ok()?,
            scale: m.scale_factor().ok()?,
            is_primary: m.is_primary().ok()?,
            rgba: Vec::new(),
        });
    }
    if !tiles(&screens, bounds) {
        return None;
    }
    let (x, y, w, h) = bounds;
    let pixels = capture_region_win32_gdi(x, y, w as u32, h as u32, GdiSource::Desktop).ok()?;
    if desktop() != bounds {
        return None;
    }
    Some((screens, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn screen(x: i32, y: i32, w: u32, h: u32) -> RawMonitorCapture {
        RawMonitorCapture {
            x,
            y,
            w,
            h,
            is_primary: false,
            scale: 1.,
            rgba: vec![],
        }
    }
    #[test]
    fn contiguous_tiles_only() {
        let b = (-4, -2, 8, 4);
        assert!(tiles(&[screen(-4, -2, 8, 4)], b));
        assert!(tiles(
            &[
                screen(0, 0, 4, 2),
                screen(-4, -2, 4, 4),
                screen(0, -2, 4, 2)
            ],
            b
        ));
        assert!(!tiles(&[screen(-4, -2, 4, 4), screen(-1, -2, 4, 4)], b));
        assert!(!tiles(&[screen(-4, -2, 4, 4), screen(0, -2, 3, 4)], b));
        assert!(!tiles(&[screen(-4, -2, 4, 4), screen(1, -2, 4, 4)], b));
        assert!(!tiles(&[screen(-4, -2, u32::MAX, 4)], b));
        assert!(!tiles(&[], (i32::MAX, 0, 3, 3)));
        assert!(!tiles(&[screen(0, 0, 0, 4)], (0, 0, 0, 4)));
    }
}
