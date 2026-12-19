//! Optional idle release. No Tauri calls while holding a gate lock.
//! A show invalidates every earlier hide. Between destroy() and the actual
//! Destroyed event, keep the latest request instead of showing a dying HWND.
use super::{AppState, CaptureMode, PhysicalRect};
use parking_lot::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy)]
pub enum Surface {
    Settings,
    Overlay,
}

impl Surface {
    fn label(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::Overlay => "overlay",
        }
    }
}

struct Gate<T> {
    generation: u32,
    pending: Option<CancellationToken>,
    closing: bool,
    queued: Option<T>,
}
impl<T> Default for Gate<T> {
    fn default() -> Self {
        Self {
            generation: 0,
            pending: None,
            closing: false,
            queued: None,
        }
    }
}
impl<T> Gate<T> {
    fn invalidate(&mut self) {
        if let Some(old) = self.pending.take() {
            old.cancel();
        }
        self.generation = self.generation.wrapping_add(1);
    }
    fn arm(&mut self) -> Option<(u32, CancellationToken)> {
        if self.closing {
            return None;
        }
        self.invalidate();
        let token = CancellationToken::new();
        self.pending = Some(token.clone());
        Some((self.generation, token))
    }
    fn request(&mut self, request: T) -> bool {
        self.invalidate();
        if self.closing {
            self.queued = Some(request);
        }
        self.closing
    }
    fn begin(&mut self, ticket: u32) -> bool {
        if self.generation != ticket || self.closing || self.pending.is_none() {
            return false;
        }
        self.invalidate();
        self.closing = true;
        true
    }
    fn finish(&mut self) -> Option<T> {
        self.closing = false;
        self.invalidate();
        self.queued.take()
    }
}

type Capture = (CaptureMode, Option<PhysicalRect>);
#[derive(Default)]
pub struct IdleWindows {
    pub popup_tokens: Mutex<std::collections::HashMap<String, CancellationToken>>,
    settings_delay: Option<Duration>,
    overlay_delay: Option<Duration>,
    previous_overlay_hide: Mutex<Option<std::time::Instant>>,
    settings: Mutex<Gate<()>>,
    overlay: Mutex<Gate<Capture>>,
    draft: Mutex<Option<serde_json::Value>>,
    maximized: Mutex<bool>,
    placement: Mutex<Option<(PhysicalPosition<i32>, PhysicalSize<u32>)>>,
}

impl IdleWindows {
    pub fn new(settings_delay: Option<Duration>, overlay_delay: Option<Duration>) -> Self {
        Self {
            settings_delay,
            overlay_delay,
            ..Default::default()
        }
    }
    pub(super) fn settings_closing(&self) -> bool {
        self.settings_delay.is_some() && self.settings.lock().closing
    }
    pub(super) fn defer_settings(&self) -> bool {
        self.settings_delay.is_some() && self.settings.lock().request(())
    }
    pub(super) fn defer_capture(&self, mode: CaptureMode, rect: Option<PhysicalRect>) -> bool {
        self.overlay_delay.is_some() && self.overlay.lock().request((mode, rect))
    }
    pub(super) fn restore(&self, win: &WebviewWindow) {
        let saved = *self.placement.lock();
        if let Some((origin, size)) = saved {
            if win
                .monitor_from_point(origin.x as f64 + 32., origin.y as f64 + 16.)
                .ok()
                .flatten()
                .is_some()
            {
                let _ = win.set_position(origin);
                let _ = win.set_size(size);
            }
        }
        if *self.maximized.lock() {
            let _ = win.maximize();
        }
    }
}

// Record only lifecycle metadata. Never log IPC payloads, text or images.
fn log_idle(label: &str, reason: &str) {
    use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let bytes = std::mem::size_of_val(&counters) as u32;
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, bytes) };
    let memory = if ok.as_bool() {
        format!(
            ", host working set={} MiB",
            counters.WorkingSetSize / 1048576
        )
    } else {
        String::new()
    };
    crate::diagnostics::append_log("DEBUG", &format!("Idle {label}: {reason}{memory}"));
}

pub fn hidden(app: &AppHandle, surface: Surface) {
    let state = app.state::<AppState>();
    let idle = &state.idle;
    let Some(delay) = (match surface {
        Surface::Settings => idle.settings_delay,
        Surface::Overlay => idle.overlay_delay,
    }) else {
        return;
    };
    // Keep the WebView warm for a burst of screenshots. The first screenshot
    // and explicit short-delay trials retain their normal release deadline.
    let delay = if matches!(surface, Surface::Overlay) && delay == Duration::from_secs(15) {
        let now = std::time::Instant::now();
        let previous = idle.previous_overlay_hide.lock().replace(now);
        if previous.is_some_and(|t| now.duration_since(t) < Duration::from_secs(45)) {
            Duration::from_secs(45)
        } else { delay }
    } else { delay };
    let armed = match surface {
        Surface::Settings => idle.settings.lock().arm(),
        Surface::Overlay => idle.overlay.lock().arm(),
    };
    let Some((ticket, token)) = armed else {
        return;
    };
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut wait = delay;
        let mut attempts = 0u32;
        loop {
            tokio::select! {
                _ = token.cancelled() => break,
                _ = tokio::time::sleep(wait) => {}
            }
            if token.is_cancelled() {
                break;
            }
            attempts = attempts.saturating_add(1);
            if attempts == 2 {
                log_idle(
                    surface.label(),
                    match surface {
                        Surface::Settings => {
                            "retry after pending work, protected edits or no acknowledgement"
                        }
                        Surface::Overlay => "retry after active capture or pending frame",
                    },
                );
            }
            match surface {
                Surface::Settings => {
                    // No reply means busy, unsaved settings or a page still loading.
                    let _ = handle.emit_to("settings", "settings-idle-check", ticket);
                }
                Surface::Overlay => release(&handle, surface, ticket, None, None),
            }
            wait = delay.min(Duration::from_secs(15));
        }
    });
}

#[tauri::command]
pub fn take_idle_draft(window: WebviewWindow) -> Option<serde_json::Value> {
    if window.label() != "settings" {
        return None;
    }
    window.state::<AppState>().idle.draft.lock().take()
}

#[tauri::command]
pub fn release_clean_settings(
    window: WebviewWindow,
    ticket: u32,
    tab: Option<String>,
    draft: Option<serde_json::Value>,
) {
    if window.label() == "settings" {
        release(window.app_handle(), Surface::Settings, ticket, tab, draft);
    }
}

fn release(
    app: &AppHandle,
    surface: Surface,
    ticket: u32,
    tab: Option<String>,
    draft: Option<serde_json::Value>,
) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let state = handle.state::<AppState>();
        let idle = &state.idle;
        let Some(win) = handle.get_webview_window(surface.label()) else {
            return;
        };
        if win.is_visible().unwrap_or(true) {
            return;
        }
        match surface {
            Surface::Settings => {
                if state
                    .opening_settings
                    .load(std::sync::atomic::Ordering::Acquire)
                    || state
                        .pending_workbench
                        .load(std::sync::atomic::Ordering::Acquire)
                    || win.is_minimized().unwrap_or(true)
                {
                    return;
                }
                let (Ok(origin), Ok(size)) = (win.outer_position(), win.inner_size()) else {
                    return;
                };
                let Ok(maximized) = win.is_maximized() else {
                    return;
                };
                if !idle.settings.lock().begin(ticket) {
                    return;
                }
                // Commit only after the gate rejects stale acknowledgements from earlier hides.
                *idle.draft.lock() = draft;
                *idle.maximized.lock() = maximized;
                if !maximized {
                    *idle.placement.lock() = Some((origin, size));
                }
                if let Some(tab) = tab {
                    crate::popup::remember_tab(tab);
                }
            }
            Surface::Overlay => {
                if state
                    .opening_overlay
                    .load(std::sync::atomic::Ordering::Acquire)
                    || !state.frame_stack.read().is_empty()
                    || state.active_frame.read().is_some()
                    || state.pending_payload.read().is_some()
                    || !idle.overlay.lock().begin(ticket)
                {
                    return;
                }
            }
        }
        if let Err(err) = win.destroy() {
            tracing::warn!("Unable to release idle {} window: {err}", surface.label());
            destroyed(&handle, surface.label());
            if !win.is_visible().unwrap_or(true) {
                hidden(&handle, surface);
            }
        } else {
            tauri::async_runtime::spawn_blocking(move || {
                log_idle(surface.label(), "destruction requested")
            });
        }
    });
}

pub(super) fn destroyed(app: &AppHandle, label: &str) {
    let state = app.state::<AppState>();
    let idle = &state.idle;
    match label {
        "settings" if idle.settings_delay.is_some() => {
            let queued = idle.settings.lock().finish();
            if queued.is_some() {
                super::present_settings(app);
            }
        }
        "overlay" if idle.overlay_delay.is_some() => {
            let queued = idle.overlay.lock().finish();
            if let Some((mode, rect)) = queued {
                if let Err(err) = super::trigger_capture_with_rect(app, mode, rect) {
                    tracing::warn!("Capture after idle release failed: {err}");
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reopening_rejects_late_acknowledgements() {
        let mut gate = Gate::default();
        let (old, cancel) = gate.arm().unwrap();
        assert!(!gate.request(()));
        assert!(cancel.is_cancelled());
        let (new, _) = gate.arm().unwrap();
        assert!(!gate.begin(old));
        assert!(gate.begin(new));
        assert!(!gate.begin(new));
        assert!(gate.arm().is_none());
        assert_eq!(gate.finish(), None);
        assert!(!gate.begin(new));
    }
    #[test]
    fn coalesce_during_destroy_and_replay_once() {
        let mut gate = Gate::default();
        let (first, old) = gate.arm().unwrap();
        let (next, _) = gate.arm().unwrap();
        assert!(old.is_cancelled());
        assert!(!gate.begin(first));
        assert!(gate.begin(next));
        assert!(gate.request(7));
        assert!(gate.request(8));
        assert_eq!(gate.finish(), Some(8));
        assert_eq!(gate.finish(), None);
        assert!(!gate.request(9));
    }
}
