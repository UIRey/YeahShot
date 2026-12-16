use crate::capture::MonitorInfo;

/// Window placement is in virtual desktop pixels. Scale UI dimensions
/// for each candidate monitor before testing whether the HUD fits.
pub(super) fn placement(
    monitors: &[MonitorInfo],
    (x, y, w, h): (i32, i32, u32, u32),
    (width, height): (u32, u32),
) -> (i32, i32, u32, u32) {
    let (cx, cy) = (x + w as i32 / 2, y + h as i32 / 2);
    let Some(host) = monitors
        .iter()
        .find(|m| cx >= m.x && cy >= m.y && cx < m.x + m.width as i32 && cy < m.y + m.height as i32)
        .or_else(|| monitors.first())
    else {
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
    for (a, b) in [
        (x + w as i32 + 14, hy),
        (x - hw - 14, hy),
        (hx, y + h as i32 + 14),
        (hx, y - hh - 14),
    ] {
        if a >= host.x && b >= host.y && a + hw <= right && b + hh <= bottom {
            return (a, b, hw as u32, hh as u32);
        }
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
