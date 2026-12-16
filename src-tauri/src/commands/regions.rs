//! Bring screen-region suggestions back only to the capture that requested them.
//! Keep the screenshot out of potentially slow UI Automation calls.
use super::{AppState, CapturedFrame};
use crate::capture::{
    visual_regions::detect_visual_regions_while,
    windows_snap::{
        dedupe_detected_regions, probe_uia_regions_while, DetectedWindow, TopWindowTarget,
    },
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

pub(super) fn enrich(
    app: &AppHandle,
    frame: &CapturedFrame,
    mut regions: Vec<DetectedWindow>,
    targets: Vec<TopWindowTarget>,
) {
    let session_id = frame.id;
    let (x, y, w, h) = (frame.origin_x, frame.origin_y, frame.width, frame.height);
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let active = || {
            state
                .active_frame
                .read()
                .as_ref()
                .is_some_and(|f| f.id == session_id)
        };
        if !active() {
            return;
        }
        // Publish pixel boundaries before waiting on other applications' UIA providers.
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
        let visual = detect_visual_regions_while(&frame.rgba, w, h, &regions, &active);
        drop(frame);
        if !active() {
            return;
        }
        regions.extend(visual);
        let mut regions = dedupe_detected_regions(regions, 6);
        publish(regions.clone());
        if !targets.is_empty() && active() {
            let extra = probe_uia_regions_while(&targets, x, y, w, h, &active);
            if !extra.is_empty() && active() {
                regions.extend(extra);
                publish(dedupe_detected_regions(regions, 6));
            }
        }
    });
}
