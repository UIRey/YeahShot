use crate::capture::MonitorInfo;

/// Window placement is in virtual desktop pixels. Scale UI dimensions
/// for each candidate monitor before testing whether the HUD fits.
pub(super) fn placement(
    monitors: &[MonitorInfo],
    (x, y, w, h): (i32, i32, u32, u32),
    (width, height): (u32, u32),
) -> (i32, i32, u32, u32) {
    place(monitors, (x, y, w, h), (width, height), false)
}

pub(super) const STITCH: (u32, u32) = (360, 416);
pub(super) const READY: (u32, u32) = (304, 352);
pub(super) const EDIT: (u32, u32) = (400, 464);
pub(super) fn same_screen_placement(
    monitors: &[MonitorInfo],
    area: (i32, i32, u32, u32),
    size: (u32, u32),
) -> (i32, i32, u32, u32) {
    place(monitors, area, size, true)
}
fn place(
    monitors: &[MonitorInfo],
    (x, y, w, h): (i32, i32, u32, u32),
    (width, height): (u32, u32),
    same_screen: bool,
) -> (i32, i32, u32, u32) {
    let (cx, cy) = (x + w as i32 / 2, y + h as i32 / 2);
    let center = monitors
        .iter()
        .find(|m| cx >= m.x && cy >= m.y && cx < m.x + m.width as i32 && cy < m.y + m.height as i32)
        .or_else(|| monitors.first());
    let overlap = |m: &MonitorInfo| {
        let dx = ((x + w as i32).min(m.x + m.width as i32) - x.max(m.x)).max(0);
        let dy = ((y + h as i32).min(m.y + m.height as i32) - y.max(m.y)).max(0);
        i64::from(dx) * i64::from(dy)
    };
    let Some(host) = (if same_screen {
        monitors
            .iter()
            .max_by_key(|m| (overlap(m), Some(m.id) == center.map(|c| c.id)))
    } else {
        center
    }) else {
        return (x + w as i32 + 14, y, width, height);
    };
    let size = |m: &MonitorInfo| {
        let scale = m.scale_factor.max(1.0);
        (
            (width as f32 * scale)
                .round()
                .min(m.width.saturating_sub(24) as f32) as i32,
            (height as f32 * scale)
                .round()
                .min(m.height.saturating_sub(24) as f32) as i32,
        )
    };
    let (hw, hh) = size(host);
    let right = host.x + host.width as i32;
    let bottom = host.y + host.height as i32;
    let hx = x.clamp(host.x + 12, (right - hw - 12).max(host.x + 12));
    let hy = y.clamp(host.y + 12, (bottom - hh - 12).max(host.y + 12));
    let fits = |a: i32, b: i32, sw: i32, sh: i32| {
        a + sw <= x - 12 || a >= x + w as i32 + 12 || b + sh <= y - 12 || b >= y + h as i32 + 12
    };
    let sides=[(x+w as i32+14,hy),(x-hw-14,hy)];
    let vertical=[(hx,y-hh-14),(hx,y+h as i32+14)];
    let order=if height<=60 {[vertical,sides]}else{[sides,vertical]};
    for (a,b) in order.into_iter().flatten() {
        if a >= host.x && b >= host.y && a + hw <= right && b + hh <= bottom {
            return (a, b, hw as u32, hh as u32);
        }
    }
    if same_screen {
        // Pick the least obstructive corner when all four sides are full.
        let left = host.x + 12;
        let top = host.y + 12;
        let right = (right - hw - 12).max(left);
        let bottom = (bottom - hh - 12).max(top);
        let (a, b) = [(right, top), (left, top), (right, bottom), (left, bottom)]
            .into_iter()
            .min_by_key(|&(a, b)| {
                let dx = ((a + hw).min(x + w as i32) - a.max(x)).max(0);
                let dy = ((b + hh).min(y + h as i32) - b.max(y)).max(0);
                i64::from(dx) * i64::from(dy)
            })
            .unwrap();
        return (a, b, hw as u32, hh as u32);
    }
    for other in monitors.iter().filter(|m| m.id != host.id) {
        let (ow, oh) = size(other);
        for a in [other.x + 12, other.x + other.width as i32 - ow - 12] {
            let b = other.y + 12;
            if fits(a, b, ow, oh) {
                return (a, b, ow as u32, oh as u32);
            }
        }
    }
    ((right - hw - 12).max(host.x + 12), hy, hw as u32, hh as u32)
}

#[test]
fn hud_tracks_destination_dpi_and_negative_origins() {
    let host = MonitorInfo {
        id: 1,
        name: "A".into(),
        x: 0,
        y: 0,
        width: 2560,
        height: 1440,
        scale_factor: 2.0,
        is_primary: true,
    };
    let left = MonitorInfo {
        id: 2,
        name: "B".into(),
        x: -1920,
        y: -120,
        width: 1920,
        height: 1080,
        scale_factor: 1.5,
        is_primary: false,
    };
    let monitors = [host, left];
    // Full-screen panorama stays on the host even if the other display is free.
    assert_eq!(
        same_screen_placement(&monitors, (0, 0, 2560, 1440), STITCH),
        (1828, 12, 720, 832)
    );
    assert_eq!(
        same_screen_placement(&monitors, (-1920, -120, 1920, 1080), STITCH),
        (-552, -108, 540, 624)
    );
    assert!(same_screen_placement(&monitors, (-1300, 0, 1600, 800), STITCH).0 < 0);
    let strip = (400, 220, 1220, 920);
    let (sx,sy,sw,sh)=same_screen_placement(&monitors,strip,(270,50));
    assert_eq!((sw,sh),(540,100));
    assert!(!overlaps(strip,Some((sx,sy,sx+sw as i32,sy+sh as i32))));
    let area = (200, 120, 640, 520);
    let (x, y, w, h) = same_screen_placement(&monitors, area, STITCH);
    assert!(!overlaps(area, Some((x, y, x + w as i32, y + h as i32))));

    assert_eq!(
        same_screen_placement(&monitors, (0, 0, 2560, 1440), READY),
        (1940, 12, 608, 704)
    );
    assert_eq!(
        same_screen_placement(&monitors, (-1920, -120, 1920, 1080), EDIT),
        (-612, -108, 600, 696)
    );
    assert!(same_screen_placement(&monitors, (-1200, 0, 1500, 900), READY).0 < 0);
    assert_eq!(
        placement(&monitors, (100, 100, 400, 400), (340, 392)),
        (514, 100, 680, 784)
    );
    assert_eq!(
        placement(&monitors, (0, 0, 2560, 1440), (348, 558)),
        (-1908, -108, 522, 837)
    );
    let (x, y, w, h) = placement(&monitors, (-1500, 400, 200, 120), (340, 392));
    assert_eq!((w, h), (510, 588));
    assert!(x >= -1288 && x + w as i32 <= 0 && y + h as i32 <= 960);
}

// Only omit the geometric mask when the OS confirms exclusion.
pub(super) fn excluded(win: &tauri::WebviewWindow) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
        let Ok(raw) = win.hwnd() else { return false };
        let mut actual = 0;
        unsafe {
            GetWindowDisplayAffinity(HWND(raw.0), &mut actual).is_ok()
                && actual == WDA_EXCLUDEFROMCAPTURE.0
        }
    }
    #[cfg(not(windows))]
    {
        let _ = win;
        false
    }
}

#[cfg(windows)]
pub(super) fn exclude(win: &tauri::WebviewWindow, on: bool) -> bool {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
    let Ok(raw) = win.hwnd() else { return false };
    let hwnd = HWND(raw.0);
    let flag = if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
    let mut actual = 0;
    unsafe {
        SetWindowDisplayAffinity(hwnd, flag).is_ok()
            && GetWindowDisplayAffinity(hwnd, &mut actual).is_ok()
            && actual == flag.0
    }
}
#[cfg(not(windows))]
pub(super) fn exclude(_: &tauri::WebviewWindow, _: bool) -> bool {
    false
}

pub(super) fn bounds(win: &tauri::WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    #[cfg(windows)]
    {
        use windows::Win32::{
            Foundation::{HWND, RECT},
            UI::WindowsAndMessaging::GetWindowRect,
        };
        let mut r = RECT::default();
        unsafe {
            GetWindowRect(HWND(win.hwnd().ok()?.0), &mut r).ok()?;
        }
        Some((r.left, r.top, r.right, r.bottom))
    }
    #[cfg(not(windows))]
    {
        let p = win.outer_position().ok()?;
        let s = win.outer_size().ok()?;
        Some((p.x, p.y, p.x + s.width as i32, p.y + s.height as i32))
    }
}

pub(super) fn overlaps(area: (i32, i32, u32, u32), bounds: Option<(i32, i32, i32, i32)>) -> bool {
    let (x, y, w, h) = area;
    bounds.is_none_or(|(l, t, r, b)| l < x + w as i32 && r > x && t < y + h as i32 && b > y)
}
#[test]
fn unknown_or_overlapping_hud_requires_exclusion() {
    let area = (-900, 20, 900, 400);
    assert!(overlaps(area, None));
    assert!(overlaps(area, Some((-10, 90, 250, 440))));
    assert!(!overlaps(area, Some((0, 90, 250, 440))));
}
