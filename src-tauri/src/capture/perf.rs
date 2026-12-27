//! Privacy-safe end-to-end capture pipeline telemetry.
//!
//! Records ONLY monotonic durations, pixel dimensions, monitor count, and boolean flags.
//! NEVER records screenshot pixels, window titles, file paths, clipboard contents, or OCR text.

use parking_lot::Mutex;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::OnceLock;
use std::time::Instant;

const MAX_RECORDS: usize = 64;

#[derive(Debug, Clone)]
pub struct PendingCaptureStart {
    pub started_at: Instant,
    pub cold_start: bool,
    pub mode: &'static str,
}

#[derive(Debug, Clone)]
struct ActivePerfSession {
    session_id: u64,
    started_at: Instant,
    confirm_started_at: Option<Instant>,
    output_done_at: Option<Instant>,
    record: CapturePerfRecord,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturePerfRecord {
    pub session_id: u64,
    pub mode: &'static str,
    pub width: u32,
    pub height: u32,
    pub monitor_count: u8,
    pub cold_start: bool,
    pub single_read: bool,
    pub monitor_cache_hit: bool,
    pub annotated: bool,
    /// Microseconds from hotkey/trigger
    pub monitor_layout_us: Option<u64>,
    pub pixels_frozen_us: Option<u64>,
    pub base_windows_us: Option<u64>,
    pub frame_transferred_us: Option<u64>,
    pub overlay_shown_us: Option<u64>,
    pub first_base_snap_us: Option<u64>,
    pub fine_cursor_regions_us: Option<u64>,
    pub full_regions_done_us: Option<u64>,
    /// Canvas composition and encoding, excluding time in the save dialog.
    pub compose_us: Option<u64>,
    /// Backend processing plus reported composition time, excluding IPC transport.
    pub confirm_to_output_us: Option<u64>,
    pub confirm_to_exit_us: Option<u64>,
    pub output_to_exit_us: Option<u64>,
    pub confirm_to_history_us: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricPercentilesMs {
    pub count: usize,
    pub median_ms: f64,
    pub p95_ms: f64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturePerfSummaryDto {
    pub sample_count: usize,
    pub trigger_to_freeze: MetricPercentilesMs,
    pub warm_overlay_ready: MetricPercentilesMs,
    pub cold_overlay_ready: MetricPercentilesMs,
    pub first_base_snap: MetricPercentilesMs,
    pub fine_cursor_regions: MetricPercentilesMs,
    pub raw_confirm_to_exit: MetricPercentilesMs,
    pub annotated_confirm_to_exit: MetricPercentilesMs,
    pub output_to_exit: MetricPercentilesMs,
    pub recent: Vec<CapturePerfRecord>,
}

#[derive(Default)]
struct PerfTracker {
    active: VecDeque<ActivePerfSession>,
    completed: VecDeque<CapturePerfRecord>,
}

static TRACKER: OnceLock<Mutex<PerfTracker>> = OnceLock::new();

fn tracker() -> &'static Mutex<PerfTracker> {
    TRACKER.get_or_init(|| Mutex::new(PerfTracker::default()))
}

#[inline]
fn elapsed_us(since: Instant) -> u64 {
    since.elapsed().as_micros().min(u64::MAX as u128) as u64
}

pub fn begin_trigger(cold_start: bool, mode: &'static str) -> PendingCaptureStart {
    PendingCaptureStart {
        started_at: Instant::now(),
        cold_start,
        mode,
    }
}

pub fn register_session(
    session_id: u64,
    start: PendingCaptureStart,
    width: u32,
    height: u32,
    monitor_count: usize,
    single_read: bool,
    monitor_cache_hit: bool,
    monitor_layout_us: u64,
    pixels_frozen_us: u64,
    base_windows_us: u64,
) {
    let mut guard = tracker().lock();
    while guard.active.len() >= 16 {
        if let Some(evicted) = guard.active.pop_front() {
            push_completed(&mut guard.completed, evicted.record);
        }
    }
    let rec = CapturePerfRecord {
        session_id,
        mode: start.mode,
        width,
        height,
        monitor_count: monitor_count.min(u8::MAX as usize) as u8,
        cold_start: start.cold_start,
        single_read,
        monitor_cache_hit,
        annotated: false,
        monitor_layout_us: Some(monitor_layout_us),
        pixels_frozen_us: Some(pixels_frozen_us),
        base_windows_us: Some(base_windows_us),
        first_base_snap_us: Some(base_windows_us),
        ..Default::default()
    };
    guard.active.push_back(ActivePerfSession {
        session_id,
        started_at: start.started_at,
        confirm_started_at: None,
        output_done_at: None,
        record: rec,
    });
}

fn with_session<F: FnOnce(&mut ActivePerfSession)>(session_id: u64, f: F) {
    let mut guard = tracker().lock();
    if let Some(sess) = guard
        .active
        .iter_mut()
        .rev()
        .find(|s| s.session_id == session_id)
    {
        f(sess);
    }
}

pub fn mark_frame_transferred(session_id: u64) {
    with_session(session_id, |s| {
        if s.record.frame_transferred_us.is_none() {
            s.record.frame_transferred_us = Some(elapsed_us(s.started_at));
        }
    });
}

pub fn mark_overlay_shown(session_id: u64) {
    with_session(session_id, |s| {
        if s.record.overlay_shown_us.is_none() {
            s.record.overlay_shown_us = Some(elapsed_us(s.started_at));
        }
    });
}

pub fn mark_fine_cursor_regions(session_id: u64) {
    with_session(session_id, |s| {
        if s.record.fine_cursor_regions_us.is_none() {
            s.record.fine_cursor_regions_us = Some(elapsed_us(s.started_at));
        }
    });
}

pub fn mark_full_regions_done(session_id: u64) {
    with_session(session_id, |s| {
        s.record.full_regions_done_us = Some(elapsed_us(s.started_at));
    });
}

pub fn mark_composite_start(session_id: u64, compose_us: u64) {
    mark_confirm_start(session_id, true);
    with_session(session_id, |s| {
        let elapsed = compose_us.min(elapsed_us(s.started_at));
        s.record.compose_us = Some(elapsed);
        s.confirm_started_at = s.confirm_started_at.and_then(|t| t.checked_sub(std::time::Duration::from_micros(elapsed)));
    });
}

pub fn mark_confirm_start(session_id: u64, annotated: bool) {
    with_session(session_id, |s| {
        s.confirm_started_at = Some(Instant::now());
        s.output_done_at = None;
        s.record.compose_us = None;
        s.record.annotated = annotated;
    });
}

pub fn mark_output_written(session_id: u64) {
    with_session(session_id, |s| {
        let now = Instant::now();
        s.output_done_at = Some(now);
        if let Some(t0) = s.confirm_started_at {
            s.record.confirm_to_output_us =
                Some(now.duration_since(t0).as_micros().min(u64::MAX as u128) as u64);
        }
    });
}

pub fn mark_overlay_exited(session_id: u64) {
    let maybe_log = {
        let mut guard = tracker().lock();
        let mut log_rec = None;
        if let Some(s) = guard
            .active
            .iter_mut()
            .rev()
            .find(|s| s.session_id == session_id)
        {
            let now = Instant::now();
            if let Some(t0) = s.confirm_started_at {
                s.record.confirm_to_exit_us =
                    Some(now.duration_since(t0).as_micros().min(u64::MAX as u128) as u64);
            }
            if let Some(out) = s.output_done_at {
                s.record.output_to_exit_us =
                    Some(now.duration_since(out).as_micros().min(u64::MAX as u128) as u64);
            }
            log_rec = Some(s.record.clone());
        }
        log_rec
    };
    if let Some(rec) = maybe_log {
        emit_perf_log_if_enabled(&rec);
    }
}

pub fn mark_history_persisted(session_id: u64) {
    let mut guard = tracker().lock();
    if let Some(pos) = guard
        .active
        .iter()
        .rposition(|s| s.session_id == session_id)
    {
        let mut sess = guard.active.remove(pos).unwrap();
        if let Some(t0) = sess.confirm_started_at {
            sess.record.confirm_to_history_us = Some(elapsed_us(t0));
        }
        push_completed(&mut guard.completed, sess.record);
    }
}

pub fn finish_without_history(session_id: u64) {
    let mut guard = tracker().lock();
    if let Some(pos) = guard
        .active
        .iter()
        .rposition(|s| s.session_id == session_id)
    {
        let sess = guard.active.remove(pos).unwrap();
        push_completed(&mut guard.completed, sess.record);
    }
}

fn push_completed(buf: &mut VecDeque<CapturePerfRecord>, rec: CapturePerfRecord) {
    if buf.len() >= MAX_RECORDS {
        buf.pop_front();
    }
    buf.push_back(rec);
}

fn emit_perf_log_if_enabled(rec: &CapturePerfRecord) {
    if !cfg!(debug_assertions) && std::env::var_os("YEAHSHOT_PERF_LOG").is_none() {
        return;
    }
    let fmt_ms = |v: Option<u64>| -> String {
        match v {
            Some(us) => format!("{:.2}ms", us as f64 / 1000.0),
            None => "-".to_string(),
        }
    };
    tracing::debug!(
        "[PERF] session={} {}x{} mons={} cold={} cache={} freeze={} shown={} cursor_snap={} exit={}",
        rec.session_id,
        rec.width,
        rec.height,
        rec.monitor_count,
        rec.cold_start,
        rec.monitor_cache_hit,
        fmt_ms(rec.pixels_frozen_us),
        fmt_ms(rec.overlay_shown_us),
        fmt_ms(rec.fine_cursor_regions_us),
        fmt_ms(rec.confirm_to_exit_us),
    );
}

fn compute_percentiles_us(mut values_us: Vec<u64>) -> MetricPercentilesMs {
    if values_us.is_empty() {
        return MetricPercentilesMs::default();
    }
    values_us.sort_unstable();
    let n = values_us.len();
    let median_us = if n % 2 == 1 {
        values_us[n / 2] as f64
    } else {
        (values_us[n / 2 - 1] as f64 + values_us[n / 2] as f64) * 0.5
    };
    let p95_idx = (((n as f64) * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(n - 1);
    let p95_us = values_us[p95_idx] as f64;
    MetricPercentilesMs {
        count: n,
        median_ms: (median_us / 10.0).round() / 100.0,
        p95_ms: (p95_us / 10.0).round() / 100.0,
    }
}

pub fn summary_stats() -> CapturePerfSummaryDto {
    let all: Vec<CapturePerfRecord> = {
        let guard = tracker().lock();
        guard
            .completed
            .iter()
            .cloned()
            .chain(guard.active.iter().map(|s| s.record.clone()))
            .collect()
    };

    let trigger_to_freeze = compute_percentiles_us(
        all.iter()
            .filter_map(|r| r.pixels_frozen_us)
            .collect(),
    );
    let warm_overlay_ready = compute_percentiles_us(
        all.iter()
            .filter(|r| !r.cold_start)
            .filter_map(|r| r.overlay_shown_us)
            .collect(),
    );
    let cold_overlay_ready = compute_percentiles_us(
        all.iter()
            .filter(|r| r.cold_start)
            .filter_map(|r| r.overlay_shown_us)
            .collect(),
    );
    let first_base_snap = compute_percentiles_us(
        all.iter()
            .filter_map(|r| r.first_base_snap_us)
            .collect(),
    );
    let fine_cursor_regions = compute_percentiles_us(
        all.iter()
            .filter_map(|r| r.fine_cursor_regions_us)
            .collect(),
    );
    let raw_confirm_to_exit = compute_percentiles_us(
        all.iter()
            .filter(|r| !r.annotated)
            .filter_map(|r| r.confirm_to_exit_us)
            .collect(),
    );
    let annotated_confirm_to_exit = compute_percentiles_us(
        all.iter()
            .filter(|r| r.annotated)
            .filter_map(|r| r.confirm_to_exit_us)
            .collect(),
    );
    let output_to_exit = compute_percentiles_us(
        all.iter()
            .filter_map(|r| r.output_to_exit_us)
            .collect(),
    );

    let recent_start = all.len().saturating_sub(12);
    CapturePerfSummaryDto {
        sample_count: all.len(),
        trigger_to_freeze,
        warm_overlay_ready,
        cold_overlay_ready,
        first_base_snap,
        fine_cursor_regions,
        raw_confirm_to_exit,
        annotated_confirm_to_exit,
        output_to_exit,
        recent: all[recent_start..].to_vec(),
    }
}

pub fn format_diagnostic_section() -> String {
    let s = summary_stats();
    if s.sample_count == 0 {
        return "暂无本次运行截图计时样本\n".to_string();
    }
    format!(
        "样本数: {}\n- 热键到像素冻结: P50 {:.2}ms / P95 {:.2}ms (n={})\n- 热启动遮罩显示: P50 {:.2}ms / P95 {:.2}ms (n={})\n- 冷启动遮罩显示: P50 {:.2}ms / P95 {:.2}ms (n={})\n- 首次基础吸附就绪: P50 {:.2}ms / P95 {:.2}ms (n={})\n- 光标附近精细识别: P50 {:.2}ms / P95 {:.2}ms (n={})\n- 普通确认到退场: P50 {:.2}ms / P95 {:.2}ms (n={})\n- 标注确认到退场: P50 {:.2}ms / P95 {:.2}ms (n={})\n- 写入完成到退场: P50 {:.2}ms / P95 {:.2}ms (n={})\n",
        s.sample_count,
        s.trigger_to_freeze.median_ms,
        s.trigger_to_freeze.p95_ms,
        s.trigger_to_freeze.count,
        s.warm_overlay_ready.median_ms,
        s.warm_overlay_ready.p95_ms,
        s.warm_overlay_ready.count,
        s.cold_overlay_ready.median_ms,
        s.cold_overlay_ready.p95_ms,
        s.cold_overlay_ready.count,
        s.first_base_snap.median_ms,
        s.first_base_snap.p95_ms,
        s.first_base_snap.count,
        s.fine_cursor_regions.median_ms,
        s.fine_cursor_regions.p95_ms,
        s.fine_cursor_regions.count,
        s.raw_confirm_to_exit.median_ms,
        s.raw_confirm_to_exit.p95_ms,
        s.raw_confirm_to_exit.count,
        s.annotated_confirm_to_exit.median_ms,
        s.annotated_confirm_to_exit.p95_ms,
        s.annotated_confirm_to_exit.count,
        s.output_to_exit.median_ms,
        s.output_to_exit.p95_ms,
        s.output_to_exit.count,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_and_privacy_safe_lifecycle() {
        let p = compute_percentiles_us(vec![10_000, 12_000, 14_000, 15_000, 42_000]);
        assert_eq!(p.count, 5);
        assert_eq!(p.median_ms, 14.0);
        assert_eq!(p.p95_ms, 42.0);

        let start = begin_trigger(false, "screenshot");
        register_session(900_001, start, 1920, 1080, 1, true, true, 40, 4200, 6100);
        mark_frame_transferred(900_001);
        mark_overlay_shown(900_001);
        mark_fine_cursor_regions(900_001);
        mark_full_regions_done(900_001);
        mark_confirm_start(900_001, false);
        mark_output_written(900_001);
        mark_overlay_exited(900_001);
        mark_history_persisted(900_001);

        let stats = summary_stats();
        assert!(stats.sample_count >= 1);
        let rec = stats
            .recent
            .iter()
            .find(|r| r.session_id == 900_001)
            .expect("recorded session");
        assert_eq!(rec.width, 1920);
        assert!(rec.monitor_cache_hit);
        assert!(rec.confirm_to_exit_us.is_some());
        assert!(rec.confirm_to_history_us.is_some());
    }
}
