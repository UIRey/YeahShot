//! Platform-independent coordinate spaces & multi-monitor geometry utilities (M0).
//!
//! Strictly separates:
//! - Screen logical points (`LogicalPoint`)
//! - Screen physical pixels (`PhysicalPoint`, `PhysicalRect`)
//! - Canvas world coordinates (`WorldPoint`)
//! - Source image raw pixels (`ImagePixelPoint`)
//!
//! Rounding happens only at capture/export physical boundaries.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogicalPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicalPoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImagePixelPoint {
    pub x: u32,
    pub y: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicalBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl PhysicalBounds {
    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.width as i32)
    }

    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.height as i32)
    }

    pub fn intersect(&self, other: &PhysicalBounds) -> Option<PhysicalBounds> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x1 > x0 && y1 > y0 {
            Some(PhysicalBounds {
                x: x0,
                y: y0,
                width: (x1 - x0) as u32,
                height: (y1 - y0) as u32,
            })
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorGeom {
    pub id: String,
    /// Physical work-area / monitor origin on the virtual desktop (may be negative).
    pub origin_x: i32,
    pub origin_y: i32,
    /// Physical pixel width and height.
    pub width: u32,
    pub height: u32,
    /// DPI / Retina scale factor (e.g. 1.0, 1.25, 1.5, 2.0).
    pub scale_factor: f64,
    pub is_primary: bool,
}

impl MonitorGeom {
    pub fn bounds(&self) -> PhysicalBounds {
        PhysicalBounds {
            x: self.origin_x,
            y: self.origin_y,
            width: self.width,
            height: self.height,
        }
    }

    pub fn safe_scale(&self) -> f64 {
        if self.scale_factor.is_finite() && self.scale_factor > 0.1 {
            self.scale_factor
        } else {
            1.0
        }
    }

    /// Converts a monitor-local logical offset into virtual-desktop physical coordinates.
    pub fn logical_to_physical(&self, local: LogicalPoint) -> PhysicalPoint {
        let s = self.safe_scale();
        PhysicalPoint {
            x: self.origin_x + (local.x * s).round() as i32,
            y: self.origin_y + (local.y * s).round() as i32,
        }
    }

    /// Converts a virtual-desktop physical point into monitor-local logical coordinates.
    pub fn physical_to_logical(&self, pt: PhysicalPoint) -> LogicalPoint {
        let s = self.safe_scale();
        LogicalPoint {
            x: (pt.x - self.origin_x) as f64 / s,
            y: (pt.y - self.origin_y) as f64 / s,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorSlice {
    pub monitor_id: String,
    pub scale_factor: f64,
    /// Intersection rect in virtual-desktop physical pixels.
    pub virtual_rect: PhysicalBounds,
    /// Intersection rect relative to this monitor's top-left physical origin.
    pub local_physical: PhysicalBounds,
    /// Intersection rect in this monitor's logical points (unrounded for macOS Retina / Win32 DPI).
    pub local_logical_origin: LogicalPoint,
    pub local_logical_size: (f64, f64),
}

/// Decomposes a cross-monitor virtual-desktop selection rectangle into per-monitor slices,
/// preserving exact scale factors across negative origins, stacked monitors, and mixed DPI.
pub fn split_virtual_rect_by_monitors(
    selection: PhysicalBounds,
    monitors: &[MonitorGeom],
) -> Vec<MonitorSlice> {
    let mut slices = Vec::new();
    for m in monitors {
        if let Some(hit) = selection.intersect(&m.bounds()) {
            let s = m.safe_scale();
            let lx = (hit.x - m.origin_x) as u32;
            let ly = (hit.y - m.origin_y) as u32;
            slices.push(MonitorSlice {
                monitor_id: m.id.clone(),
                scale_factor: s,
                virtual_rect: hit,
                local_physical: PhysicalBounds {
                    x: lx as i32,
                    y: ly as i32,
                    width: hit.width,
                    height: hit.height,
                },
                local_logical_origin: LogicalPoint {
                    x: lx as f64 / s,
                    y: ly as f64 / s,
                },
                local_logical_size: (hit.width as f64 / s, hit.height as f64 / s),
            });
        }
    }
    slices
}

/// Converts a client-space pointer position inside the canvas stage element to infinite-canvas
/// world coordinates, accounting for stage origin (e.g. sidebar offset), pan, and zoom.
pub fn screen_to_world(
    client_x: f64,
    client_y: f64,
    stage_left: f64,
    stage_top: f64,
    pan_x: f64,
    pan_y: f64,
    zoom: f64,
) -> WorldPoint {
    let z = if zoom.is_finite() && zoom > 0.01 { zoom } else { 1.0 };
    WorldPoint {
        x: (client_x - stage_left - pan_x) / z,
        y: (client_y - stage_top - pan_y) / z,
    }
}

/// Inverse of `screen_to_world`: maps world coordinates to client-space coordinates.
pub fn world_to_screen(
    world: WorldPoint,
    stage_left: f64,
    stage_top: f64,
    pan_x: f64,
    pan_y: f64,
    zoom: f64,
) -> LogicalPoint {
    let z = if zoom.is_finite() && zoom > 0.01 { zoom } else { 1.0 };
    LogicalPoint {
        x: stage_left + pan_x + world.x * z,
        y: stage_top + pan_y + world.y * z,
    }
}

/// Compensates `pan_x` when a docked left sidebar changes width by `delta_width`
/// so the world point at the center of the canvas stage stays visually anchored.
pub fn compensate_pan_x_for_sidebar(pan_x: f64, delta_sidebar_width: f64) -> f64 {
    pan_x - delta_sidebar_width * 0.5
}

/// Clamps a saved window bounds `(x, y, w, h)` into a visible monitor work area.
/// Handles unplugged monitors, negative coordinates, and DPI changes so controls remain reachable.
pub fn clamp_window_to_monitors(
    saved: PhysicalBounds,
    monitors: &[MonitorGeom],
    min_width: u32,
    min_height: u32,
) -> PhysicalBounds {
    if monitors.is_empty() {
        return saved;
    }
    // Prefer the monitor containing the window's titlebar grab area (top-center or top-left+32).
    let probe_x = saved.x.saturating_add((saved.width as i32 / 2).max(32));
    let probe_y = saved.y.saturating_add(24);
    let target = monitors
        .iter()
        .find(|m| {
            let b = m.bounds();
            probe_x >= b.x && probe_x < b.right() && probe_y >= b.y && probe_y < b.bottom()
        })
        .or_else(|| {
            // Fall back to monitor with largest intersection area
            monitors
                .iter()
                .filter_map(|m| {
                    saved
                        .intersect(&m.bounds())
                        .map(|r| (m, (r.width as u64) * (r.height as u64)))
                })
                .max_by_key(|(_, area)| *area)
                .map(|(m, _)| m)
        })
        .or_else(|| monitors.iter().find(|m| m.is_primary))
        .unwrap_or(&monitors[0]);

    let area = target.bounds();
    let w = saved.width.max(min_width).min(area.width.max(1));
    let h = saved.height.max(min_height).min(area.height.max(1));
    let max_x = area.right().saturating_sub(w as i32).max(area.x);
    let max_y = area.bottom().saturating_sub(h as i32).max(area.y);
    PhysicalBounds {
        x: saved.x.clamp(area.x, max_x),
        y: saved.y.clamp(area.y, max_y),
        width: w,
        height: h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixed_monitors() -> Vec<MonitorGeom> {
        vec![
            // Left monitor with negative X, 125% scaling
            MonitorGeom {
                id: "left".into(),
                origin_x: -1920,
                origin_y: 0,
                width: 1920,
                height: 1080,
                scale_factor: 1.25,
                is_primary: false,
            },
            // Primary Retina/4K monitor at origin, 200% scaling
            MonitorGeom {
                id: "primary".into(),
                origin_x: 0,
                origin_y: 0,
                width: 3840,
                height: 2160,
                scale_factor: 2.0,
                is_primary: true,
            },
            // Top monitor above primary (negative Y), 100% scaling
            MonitorGeom {
                id: "top".into(),
                origin_x: 400,
                origin_y: -1440,
                width: 2560,
                height: 1440,
                scale_factor: 1.0,
                is_primary: false,
            },
        ]
    }

    #[test]
    fn logical_physical_roundtrip_preserves_negative_and_retina() {
        for m in mixed_monitors() {
            let local = LogicalPoint { x: 120.0, y: 80.0 };
            let phys = m.logical_to_physical(local);
            let back = m.physical_to_logical(phys);
            assert!((back.x - local.x).abs() < 1e-6);
            assert!((back.y - local.y).abs() < 1e-6);
        }
    }

    #[test]
    fn split_selection_across_negative_left_primary_and_top_monitors() {
        let monitors = mixed_monitors();
        // Selection spans left (-400..0), primary (0..1000), and top (y: -200..0)
        let sel = PhysicalBounds {
            x: -400,
            y: -200,
            width: 1400,
            height: 700,
        };
        let slices = split_virtual_rect_by_monitors(sel, &monitors);
        assert_eq!(slices.len(), 3);

        let left = slices.iter().find(|s| s.monitor_id == "left").unwrap();
        assert_eq!(left.virtual_rect, PhysicalBounds { x: -400, y: 0, width: 400, height: 500 });
        assert_eq!(left.local_physical, PhysicalBounds { x: 1520, y: 0, width: 400, height: 500 });
        assert!((left.local_logical_size.0 - 320.0).abs() < 1e-6);

        let primary = slices.iter().find(|s| s.monitor_id == "primary").unwrap();
        assert_eq!(primary.virtual_rect, PhysicalBounds { x: 0, y: 0, width: 1000, height: 500 });
        assert!((primary.local_logical_size.0 - 500.0).abs() < 1e-6);
        assert!((primary.local_logical_size.1 - 250.0).abs() < 1e-6);

        let top = slices.iter().find(|s| s.monitor_id == "top").unwrap();
        assert_eq!(top.virtual_rect, PhysicalBounds { x: 400, y: -200, width: 600, height: 200 });
        assert_eq!(top.local_physical, PhysicalBounds { x: 0, y: 1240, width: 600, height: 200 });
    }

    #[test]
    fn screen_world_roundtrip_and_sidebar_center_anchor() {
        let stage_left_closed = 44.0;
        let stage_width_closed = 916.0;
        let pan_x = 120.0;
        let pan_y = -40.0;
        let zoom = 1.5;

        // World point at center of closed stage
        let center_client_before = stage_left_closed + stage_width_closed * 0.5;
        let w_before = screen_to_world(center_client_before, 300.0, stage_left_closed, 44.0, pan_x, 44.0 + pan_y, zoom);

        // Open sidebar by +280px -> stage_left grows by +280, stage_width shrinks by -280
        let delta = 280.0;
        let pan_x_after = compensate_pan_x_for_sidebar(pan_x, delta);
        let stage_left_open = stage_left_closed + delta;
        let stage_width_open = stage_width_closed - delta;
        let center_client_after = stage_left_open + stage_width_open * 0.5;
        let w_after = screen_to_world(center_client_after, 300.0, stage_left_open, 44.0, pan_x_after, 44.0 + pan_y, zoom);

        assert!((w_before.x - w_after.x).abs() < 1e-9);
        assert!((w_before.y - w_after.y).abs() < 1e-9);

        let back = world_to_screen(w_after, stage_left_open, 44.0, pan_x_after, 44.0 + pan_y, zoom);
        assert!((back.x - center_client_after).abs() < 1e-9);
        assert!((back.y - 300.0).abs() < 1e-9);
    }

    #[test]
    fn clamp_window_recovers_after_monitor_disconnect() {
        // Saved window was on an unplugged right monitor (x=4200), only primary remains
        let primary_only = vec![MonitorGeom {
            id: "primary".into(),
            origin_x: 0,
            origin_y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
            is_primary: true,
        }];
        let recovered = clamp_window_to_monitors(
            PhysicalBounds { x: 4200, y: 200, width: 1000, height: 700 },
            &primary_only,
            720,
            520,
        );
        assert_eq!(recovered.x, 920);
        assert_eq!(recovered.y, 200);
        assert_eq!(recovered.width, 1000);
        assert_eq!(recovered.height, 700);

        // Oversized window saved on 4K screen now restored on 1366x768 laptop screen
        let laptop = vec![MonitorGeom {
            id: "laptop".into(),
            origin_x: 0,
            origin_y: 0,
            width: 1366,
            height: 768,
            scale_factor: 1.0,
            is_primary: true,
        }];
        let shrunk = clamp_window_to_monitors(
            PhysicalBounds { x: -100, y: -50, width: 2200, height: 1200 },
            &laptop,
            720,
            520,
        );
        assert_eq!(shrunk, PhysicalBounds { x: 0, y: 0, width: 1366, height: 768 });
    }
}
