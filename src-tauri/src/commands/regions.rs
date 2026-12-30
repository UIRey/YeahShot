//! 4-Level Cursor-Priority Progressive Smart Region Detection:
//! - Level 1 (Immediate, delivered in `CaptureReadyPayload`): Monitor bounds, top-level windows, known Win32 child panels.
//! - Level 2 (Cursor Neighborhood): Immediate visual card/bubble/grid scan around the cursor's foreground ROI.
//! - Level 3 (Current Window & Monitor): Complete visual scan of the cursor's active monitor.
//! - Level 4 (Secondary Monitors & UI Automation): Background scan of non-cursor monitors + UIA providers.
//! Every stage checks `active()` and aborts immediately when a newer capture starts or overlay closes.

use super::{AppState, CapturedFrame};
use crate::capture::{
    perf,
    visual_regions::{detect_visual_regions_in_rect_while, detect_visual_regions_while},
    windows_snap::{
        dedupe_detected_regions, probe_uia_regions_while, DetectedWindow, TopWindowTarget,
    },
    MonitorRegion,
};
use serde::Serialize;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CaptureRegionsUpdated {
    session_id: u64,
    regions: Vec<DetectedWindow>,
}

/// Computes a compact physical ROI `(x, y, w, h)` centered around `(cursor_x, cursor_y)`
/// clipped to the cursor's foreground window (or monitor) so Level 2 visual detection
/// finishes in ~4–12ms even on dual-4K desktops.
fn compute_cursor_priority_roi(
    cursor_x: i32,
    cursor_y: i32,
    frame_w: u32,
    frame_h: u32,
    monitors: &[MonitorRegion],
    base_regions: &[DetectedWindow],
) -> (u32, u32, u32, u32) {
    const MAX_ROI_W: i32 = 1560;
    const MAX_ROI_H: i32 = 1080;

    let fw = frame_w as i32;
    let fh = frame_h as i32;
    if fw <= 0 || fh <= 0 {
        return (0, 0, frame_w, frame_h);
    }

    // Prefer the topmost foreground window containing the cursor
    let fg_win = base_regions
        .iter()
        .filter(|w| {
            w.kind != "monitor"
                && cursor_x >= w.x
                && cursor_x < w.x + w.width as i32
                && cursor_y >= w.y
                && cursor_y < w.y + w.height as i32
        })
        .min_by_key(|w| (w.z_order, (w.width as u64) * (w.height as u64)));

    let (bx, by, bw, bh) = if let Some(win) = fg_win {
        (win.x, win.y, win.width as i32, win.height as i32)
    } else if let Some(mon) = monitors.iter().find(|m| {
        cursor_x >= m.x
            && cursor_x < m.x + m.width as i32
            && cursor_y >= m.y
            && cursor_y < m.y + m.height as i32
    }) {
        (mon.x, mon.y, mon.width as i32, mon.height as i32)
    } else {
        (0, 0, fw, fh)
    };

    // If the foreground window is already moderately sized, scan the whole window directly!
    let rw = bw.min(MAX_ROI_W).max(320).min(fw);
    let rh = bh.min(MAX_ROI_H).max(240).min(fh);
    // A taskbar or small popup can be thinner than the minimum scan area.
    // Slide the whole ROI inward before clamping the cursor to its valid range.
    let origin = |cursor: i32, start: i32, size: i32, scan: i32, frame: i32| {
        let last = frame - scan;
        let low = start.clamp(0, last);
        let high = start.saturating_add(size).saturating_sub(scan).clamp(low, last);
        cursor.saturating_sub(scan / 2).clamp(low, high) as u32
    };
    (origin(cursor_x, bx, bw, rw, fw), origin(cursor_y, by, bh, rh, fh), rw as u32, rh as u32)
}

fn rect_contains(outer: (u32, u32, u32, u32), inner: (u32, u32, u32, u32)) -> bool {
    inner.0 >= outer.0
        && inner.1 >= outer.1
        && inner.0.saturating_add(inner.2) <= outer.0.saturating_add(outer.2)
        && inner.1.saturating_add(inner.3) <= outer.1.saturating_add(outer.3)
}

#[derive(Debug, Clone)]
struct Plan {
    cursor_x: i32, cursor_y: i32, monitors: Vec<MonitorRegion>,
    regions: Vec<DetectedWindow>, targets: Vec<TopWindowTarget>,
}

#[derive(Debug, Default)]
pub(crate) struct Scan {
    plan: parking_lot::Mutex<Option<Plan>>,
    // Even generations are active. Old workers cannot publish after a pause/resume.
    generation: std::sync::atomic::AtomicU64,
}

use std::sync::atomic::Ordering;

pub(super) fn enrich(
    app: &AppHandle, frame: &CapturedFrame, cursor_x: i32, cursor_y: i32,
    monitors: Vec<MonitorRegion>, regions: Vec<DetectedWindow>, targets: Vec<TopWindowTarget>,
) {
    let plan = Plan { cursor_x, cursor_y, monitors, regions, targets };
    let mut slot = frame.scan.plan.lock();
    *slot = Some(plan.clone());
    let generation = frame.scan.generation.load(Ordering::Acquire);
    if generation % 2 == 0 { run(app, frame, plan, generation); }
}

pub(super) fn pause(app: &AppHandle, frame: &CapturedFrame, paused: bool) {
    let slot = frame.scan.plan.lock();
    let prev = frame.scan.generation.load(Ordering::Acquire);
    if (prev % 2 != 0) == paused { return; }
    frame.scan.generation.store(prev + 1, Ordering::Release);
    if !paused {
        if let Some(plan) = slot.as_ref() { run(app, frame, plan.clone(), prev + 1); }
    }
}

fn run(app: &AppHandle, frame: &CapturedFrame, plan: Plan, generation: u64) {
    let Plan { cursor_x, cursor_y, monitors, mut regions, mut targets } = plan;
    let session_id = frame.id;
    let (ox, oy, fw, fh) = (frame.origin_x, frame.origin_y, frame.width, frame.height);
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let active = || {
            state
                .active_frame
                .read()
                .as_ref()
                .is_some_and(|f| f.id == session_id && f.scan.generation.load(Ordering::Acquire) == generation)
        };
        if !active() {
            return;
        }
        let publish = |regions: Vec<DetectedWindow>| {
            if !active() {
                return;
            }
            if let Some(pending) = state.pending_payload.write().as_mut() {
                if pending.id == session_id {
                    pending.detected_windows = regions.clone();
                }
            }
            let _ = app.emit_to(
                "overlay",
                "capture-regions-updated",
                CaptureRegionsUpdated {
                    session_id,
                    regions,
                },
            );
        };

        let frame = state
            .active_frame
            .read()
            .as_ref()
            .filter(|f| f.id == session_id)
            .map(Arc::clone);
        let Some(frame) = frame else { return };

        // Determine cursor monitor index (fallback 0)
        let cursor_mon_idx = monitors
            .iter()
            .position(|m| {
                cursor_x >= m.x
                    && cursor_x < m.x + m.width as i32
                    && cursor_y >= m.y
                    && cursor_y < m.y + m.height as i32
            })
            .unwrap_or(0);

        // --- LEVEL 2: Cursor Neighborhood Fine Visual Detection ---
        let roi = compute_cursor_priority_roi(cursor_x, cursor_y, fw, fh, &monitors, &regions);
        let full_frame_rect = (0, 0, fw, fh);
        let roi_covers_all = rect_contains(roi, full_frame_rect);

        let cursor_visual = if roi_covers_all {
            detect_visual_regions_while(&frame.rgba, fw, fh, &regions, &active)
        } else {
            detect_visual_regions_in_rect_while(&frame.rgba, fw, fh, roi, &regions, &active)
        };
        if !active() {
            return;
        }
        perf::mark_fine_cursor_regions(session_id);
        if !cursor_visual.is_empty() {
            regions.extend(cursor_visual);
            regions = dedupe_detected_regions(regions, 6);
            publish(regions.clone());
        }

        // --- LEVEL 3: Current Monitor Full Visual Scan (if not already covered by Level 2 ROI) ---
        if !roi_covers_all {
            if let Some(cur_mon) = monitors.get(cursor_mon_idx) {
                let mon_rect = (
                    cur_mon.x.max(0) as u32,
                    cur_mon.y.max(0) as u32,
                    cur_mon.width,
                    cur_mon.height,
                );
                if !rect_contains(roi, mon_rect) && active() {
                    let mon_visual = detect_visual_regions_in_rect_while(
                        &frame.rgba,
                        fw,
                        fh,
                        mon_rect,
                        &regions,
                        &active,
                    );
                    if !active() {
                        return;
                    }
                    if !mon_visual.is_empty() {
                        regions.extend(mon_visual);
                        regions = dedupe_detected_regions(regions, 6);
                        publish(regions.clone());
                    }
                }
            } else if active() {
                let full_visual =
                    detect_visual_regions_while(&frame.rgba, fw, fh, &regions, &active);
                if !active() {
                    return;
                }
                if !full_visual.is_empty() {
                    regions.extend(full_visual);
                    regions = dedupe_detected_regions(regions, 6);
                    publish(regions.clone());
                }
            }

            // --- LEVEL 4A: Deferred Secondary Monitors (on-demand background processing) ---
            for (idx, sec_mon) in monitors.iter().enumerate() {
                if idx == cursor_mon_idx {
                    continue;
                }
                if !active() {
                    return;
                }
                let sec_rect = (
                    sec_mon.x.max(0) as u32,
                    sec_mon.y.max(0) as u32,
                    sec_mon.width,
                    sec_mon.height,
                );
                let sec_visual = detect_visual_regions_in_rect_while(
                    &frame.rgba,
                    fw,
                    fh,
                    sec_rect,
                    &regions,
                    &active,
                );
                if !active() {
                    return;
                }
                if !sec_visual.is_empty() {
                    regions.extend(sec_visual);
                    regions = dedupe_detected_regions(regions, 6);
                    publish(regions.clone());
                }
            }
        }

        // Release strong reference to the multi-MB RGBA buffer before probing external UIA COM providers!
        drop(frame);

        // --- LEVEL 4B: UI Automation Enrichment (prioritize cursor's foreground window first) ---
        if !targets.is_empty() && active() {
            let global_cx = ox + cursor_x;
            let global_cy = oy + cursor_y;
            targets.sort_by_key(|t| {
                let contains_cursor = global_cx >= t.left
                    && global_cx < t.right
                    && global_cy >= t.top
                    && global_cy < t.bottom;
                (!contains_cursor, t.z_order)
            });
            let extra = probe_uia_regions_while(&targets, ox, oy, fw, fh, &active);
            if !extra.is_empty() && active() {
                regions.extend(extra);
                regions = dedupe_detected_regions(regions, 6);
                publish(regions);
            }
        }
        if active() {
            if let Some(frame) = state.active_frame.read().as_ref().filter(|f| f.id == session_id) {
                let mut slot = frame.scan.plan.lock();
                if frame.scan.generation.load(Ordering::Acquire) == generation {
                    slot.take();
                    perf::mark_full_regions_done(session_id);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_priority_roi_handles_taskbars_and_corner_popups() {
        for (fw, fh, x, y, width, height, cx, cy, expected) in [
            (3840, 1080, 0, 1032, 1920, 48, 150, 1060, (0, 840, 1560, 240)),
            (3840, 1080, 1920, 1032, 1920, 48, 3839, 1079, (2280, 840, 1560, 240)),
            (3840, 1080, 3792, 0, 48, 1080, 3820, 300, (3520, 0, 320, 1080)),
            (1920, 1080, 1880, 1040, 40, 40, 1919, 1079, (1600, 840, 320, 240)),
            (160, 100, 140, 80, 20, 20, 159, 99, (0, 0, 160, 100)),
        ] {
            let window = DetectedWindow {
                x, y, width, height, title: String::new(), kind: "taskbar".into(),
                z_order: 0, source: "win32".into(),
            };
            assert_eq!(compute_cursor_priority_roi(cx, cy, fw, fh, &[], &[window]), expected);
        }
    }

    #[test]
    fn cursor_priority_roi_focuses_on_hovered_window_and_clamps_bounds() {
        let monitors = vec![
            MonitorRegion {
                x: 0,
                y: 0,
                width: 3840,
                height: 2160,
                scale_factor: 1.5,
                is_primary: true,
            },
            MonitorRegion {
                x: 3840,
                y: 0,
                width: 3840,
                height: 2160,
                scale_factor: 1.5,
                is_primary: false,
            },
        ];
        let base = vec![DetectedWindow {
            x: 4200,
            y: 300,
            width: 900,
            height: 700,
            title: "Chat".to_string(),
            kind: "window".to_string(),
            z_order: 0,
            source: "win32".to_string(),
        }];
        // Cursor inside a 900x700 window on Monitor 2 -> ROI equals that exact 900x700 window!
        let roi = compute_cursor_priority_roi(4500, 550, 7680, 2160, &monitors, &base);
        assert_eq!(roi, (4200, 300, 900, 700));

        // Cursor on empty 4K desktop -> bounded 1560x1080 neighborhood centered on cursor
        let roi_big = compute_cursor_priority_roi(1920, 1080, 7680, 2160, &monitors, &base);
        assert_eq!(roi_big.2, 1560);
        assert_eq!(roi_big.3, 1080);
        assert!(roi_big.0 <= 1920 && roi_big.0 + roi_big.2 >= 1920);
        assert!(roi_big.1 <= 1080 && roi_big.1 + roi_big.3 >= 1080);
    }
}
