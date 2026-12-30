#[cfg(windows)]
mod quick_frame;
pub mod idle;
pub mod matting;
pub(crate) mod regions;

#[tauri::command]
pub fn set_region_scan_paused(app: AppHandle, state: State<'_, AppState>, session_id: u64, paused: bool) {
    let frame = state.active_frame.read().clone();
    if let Some(frame) = frame.filter(|f| f.id == session_id) {
        regions::pause(&app, &frame, paused);
    }
}
use crate::capture::{
    self, CaptureMode, CaptureReadyPayload, CapturedFrame, MonitorInfo, PhysicalRect,
};
use crate::diagnostics;
use crate::gif_rec::{self, GifRecConfig, GifRecPhase, GifRecSession, GifRecStatusDto};
use crate::layout::{self, ParagraphBlock};
use crate::ocr;
use crate::pin::{ColorPinInfo, PinData, PinKind, PinMetaDto};
use crate::segment::{self, AlignedPairDto, PairInput};
use crate::stitch::{
    StitchCompositor, StitchFrameMeta, StitchMode, StitchSession, StitchStatusDto,
};
use crate::storage::history::{HistoryItem, HistoryKind, HistoryStats, HistoryStore};
use crate::storage::{self, AppSettings, ModelProfile, SettingsDto, UpdateSettingsPayload};
use crate::translate::{self, ApiTestResult, TranslateEvent};
use arboard::{Clipboard, ImageData};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use chrono::{Local, Utc};
use image::{ImageBuffer, Rgba};
use parking_lot::RwLock;
use serde::Serialize;
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tauri::ipc::Channel;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl,
    WebviewWindowBuilder,
};
use tauri_plugin_autostart::ManagerExt as AutostartManagerExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};
use tokio_util::sync::CancellationToken;

static NEXT_PIN_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_STITCH_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_GIF_ID: AtomicU64 = AtomicU64::new(1);
#[allow(dead_code)]
static NEXT_STAGE_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
pub struct StagedClipEntry {
    pub is_collage: bool,
    pub id: String,
    pub depth: u8,
    pub width: u32,
    pub height: u32,
    pub created_label: String,
    pub rgba: Vec<u8>,
    pub png_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedClipDto {
    pub is_collage: bool,
    pub id: String,
    pub depth: u8,
    pub width: u32,
    pub height: u32,
    pub created_label: String,
}

impl StagedClipEntry {
    pub fn to_dto(&self) -> StagedClipDto {
        StagedClipDto {
            id: self.id.clone(),
            is_collage: self.is_collage,
            depth: self.depth,
            width: self.width,
            height: self.height,
            created_label: self.created_label.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeGlassStatus {
    pub active_tier: String,
    pub configured_tier: String,
    pub adaptive_enabled: bool,
    pub last_fps: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardSnapshotDto {
    pub kind: String, // "image" | "text" | "empty"
    pub text: String,
    pub image_data_url: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkbenchTranslateResult {
    pub source_text: String,
    pub translated_text: String,
    pub target_lang: String,
    pub engine_label: String,
    pub elapsed_ms: u64,
    pub blocks: Vec<ParagraphBlock>,
    pub translations: HashMap<usize, String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryQueryResult {
    pub items: Vec<HistoryItem>,
    pub stats: HistoryStats,
    pub pending: bool,
}

pub struct AppState {
    pub idle: idle::IdleWindows,
    pub settings: RwLock<AppSettings>,
    pending_workbench: AtomicBool,
    opening_settings: AtomicBool,
    settings_pending: AtomicU64,
    opening_overlay: AtomicBool,
    /// Single unified virtual-desktop frame spanning ALL connected monitors
    pub active_frame: RwLock<Option<Arc<CapturedFrame>>>,
    /// Nested capture frame stack (max 3 total layers: up to 2 stacked + 1 active)
    pub frame_stack: RwLock<Vec<Arc<CapturedFrame>>>,
    /// Debounce timestamp (450ms) to prevent accidental double-tap on Alt+F1
    pub last_nested_trigger: RwLock<Option<Instant>>,
    /// Debounce timestamp (220ms) to prevent double-firing when both Win32 hook and window fallback see a hotkey
    pub last_capture_trigger: RwLock<Option<Instant>>,
    pub pending_payload: RwLock<Option<CaptureReadyPayload>>,
    pub hotkey_warnings: RwLock<Vec<String>>,
    pub active_cancel: RwLock<Option<CancellationToken>>,
    /// Active pinned desktop windows keyed by window label (`pin-1`, `pin-2`, ...)
    pub pins: RwLock<HashMap<String, Arc<PinData>>>,
    /// V2.0 Unified history store (translate / screenshot / color)
    pub history: Arc<HistoryStore>,
    /// V2.0 Adaptive glass runtime status reported by overlay FPS monitor
    pub runtime_glass_tier: RwLock<String>,
    pub runtime_fps: RwLock<f32>,
    /// V2.1 Active 1D Scroll / 2D Map Pan-and-Stitch session
    pub stitch: RwLock<Option<StitchSession>>,
    pub stitch_cancel: RwLock<Option<CancellationToken>>,
    pub active_stitch_hud_label: RwLock<Option<String>>,
    /// V2.8 Active Pure-Rust Dynamic GIF Recording session
    pub gif_rec: RwLock<Option<GifRecSession>>,
    pub active_gif_hud_label: RwLock<Option<String>>,
    pub gif_cancel: RwLock<Option<CancellationToken>>,
    /// V2.1.2 Independent persistent staged clips from nested L2/L3 captures (survives L1 close!)
    pub staged_clips: RwLock<Vec<Arc<StagedClipEntry>>>,
    /// V3.0 Lightweight PureRef-style Infinite Canvas Board ("画板")
    board: crate::board::BoardStore,
    private_board: crate::board::BoardStore,
    /// Number of clips collected to the board during the active capture session (prevents
    /// popping up the board after a normal copy/cancel screenshot when old items exist).
    pub session_staged_count: std::sync::atomic::AtomicUsize,
    /// Detached text task and pending handoff.
    pub text: text_task::Tasks,
    /// Active OCR tier model download cancellation token.
    pub ocr_download_cancel: RwLock<Option<CancellationToken>>,
    /// Session id that has finished painting and called `reveal_overlay` (prevents stale-frame flash)
    pub revealed_session_id: std::sync::atomic::AtomicU64,
}

impl AppState {
    pub(crate) fn board_for(&self, private: bool) -> &crate::board::BoardStore {
        if private { &self.private_board } else { &self.board }
    }

    pub(crate) fn switch_board_mode(&self, app: &AppHandle) {
        ocr::set_private_mode(self.settings.read().incognito_mode);
        self.private_board.clear_all(true);
        crate::board::emit_board_updated(app, self);
    }

    pub fn new() -> Self {
        let settings = storage::load_settings();
        ocr::set_private_mode(settings.incognito_mode);
        let initial_tier = settings.glass_tier.clone();
        ocr::set_active_tier(ocr::OcrTier::from_str_lossy(&settings.ocr_tier));
        let history = Arc::new(HistoryStore::open());
        history.prune(settings.history_max_mb, settings.history_retention_days);

        Self {
            idle: idle::IdleWindows::default(),
            settings: RwLock::new(settings),
            pending_workbench: AtomicBool::new(false),
            opening_settings: AtomicBool::new(false),
            settings_pending: AtomicU64::new(1),
            opening_overlay: AtomicBool::new(false),
            active_frame: RwLock::new(None),
            frame_stack: RwLock::new(Vec::new()),
            last_nested_trigger: RwLock::new(None),
            last_capture_trigger: RwLock::new(None),
            pending_payload: RwLock::new(None),
            hotkey_warnings: RwLock::new(Vec::new()),
            active_cancel: RwLock::new(None),
            pins: RwLock::new(HashMap::new()),
            history,
            runtime_glass_tier: RwLock::new(initial_tier),
            runtime_fps: RwLock::new(60.0),
            stitch: RwLock::new(None),
            stitch_cancel: RwLock::new(None),
            active_stitch_hud_label: RwLock::new(None),
            gif_rec: RwLock::new(None),
            active_gif_hud_label: RwLock::new(None),
            gif_cancel: RwLock::new(None),
            staged_clips: RwLock::new(Vec::new()),
            board: crate::board::BoardStore::new(),
            private_board: crate::board::BoardStore::new(),
            session_staged_count: std::sync::atomic::AtomicUsize::new(0),
            text: Default::default(),
            ocr_download_cancel: RwLock::new(None),
            revealed_session_id: std::sync::atomic::AtomicU64::new(0),
        }
    }

    pub fn cancel_active_translation(&self) {
        if let Some(tok) = self.active_cancel.write().take() {
            tok.cancel();
        }
    }
}

/// Disables Windows 11 DWM automatic 8px corner rounding and 1px native window border on
/// transparent borderless floating windows so our CSS `rounded-2xl` surface is the sole crisp edge.
#[cfg(windows)]
pub(crate) fn disable_dwm_window_chrome(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_DONOTROUND,
    };
    if let Ok(raw) = win.hwnd() {
        let hwnd = HWND(raw.0);
        let no_round = DWMWCP_DONOTROUND;
        let no_border: u32 = 0xFFFFFFFE; // DWMWA_COLOR_NONE
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &no_round as *const _ as *const _,
                std::mem::size_of_val(&no_round) as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &no_border as *const _ as *const _,
                std::mem::size_of_val(&no_border) as u32,
            );
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn disable_dwm_window_chrome(_win: &tauri::WebviewWindow) {}

pub fn ensure_overlay_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    if let Some(win) = app.get_webview_window("overlay") {
        return Ok(win);
    }

    WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))
        .title("YeahShot Overlay")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(false)
        .visible(false)
        .inner_size(800.0, 600.0)
        .build()
        .map_err(|e| format!("Failed to create overlay window: {e}"))
}

pub fn hide_overlay(app: &AppHandle) {
    conceal_overlay(app);
    idle::hidden(app, idle::Surface::Overlay);
}

fn conceal_overlay(app: &AppHandle) {
    // Read the id before the window call, which can dispatch nested messages.
    let id = app.state::<AppState>().active_frame.read().as_ref().map(|f| f.id);
    conceal_overlay_session(app, id);
}

fn conceal_overlay_session(app: &AppHandle, id: Option<u64>) {
    #[cfg(windows)]
    if let Some(id)=id{quick_frame::stop(app,id);}
    if let Some(win) = app.get_webview_window("overlay") {
        let _ = win.hide();
        if let Some(id) = id {
            let _ = win.emit_to("overlay", "overlay-hidden", id);
        }
    }
}

#[cfg(windows)]
fn position_spanning_overlay_hidden(
    window: &tauri::WebviewWindow,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOSENDCHANGING,
    };

    let _ = window.set_position(PhysicalPosition::new(x, y));
    let _ = window.set_size(PhysicalSize::new(width, height));

    if let Ok(hwnd_raw) = window.hwnd() {
        let hwnd = HWND(hwnd_raw.0);
        // Position & size while still hidden (NO SWP_SHOWWINDOW) so stale previous canvas NEVER flashes!
        let flags = SWP_NOACTIVATE | SWP_NOSENDCHANGING | SWP_NOOWNERZORDER;
        unsafe {
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, width as i32, height as i32, flags);
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn position_spanning_overlay_hidden(
    window: &tauri::WebviewWindow,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<(), String> {
    window
        .set_position(PhysicalPosition::new(x, y))
        .map_err(|e| e.to_string())?;
    window
        .set_size(PhysicalSize::new(width, height))
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(windows)]
fn show_spanning_overlay(
    window: &tauri::WebviewWindow,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
        SetWindowPos, HWND_TOPMOST, SWP_NOOWNERZORDER, SWP_NOSENDCHANGING, SWP_SHOWWINDOW,
    };

    if let Ok(hwnd_raw) = window.hwnd() {
        let hwnd = HWND(hwnd_raw.0);
        let flags = SWP_SHOWWINDOW | SWP_NOSENDCHANGING | SWP_NOOWNERZORDER;
        unsafe {
            let fg = GetForegroundWindow();
            let cur_tid = GetCurrentThreadId();
            let fg_tid = if !fg.0.is_null() {
                GetWindowThreadProcessId(fg, None)
            } else {
                0
            };
            let attached = fg_tid != 0
                && fg_tid != cur_tid
                && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, width as i32, height as i32, flags);
            let _ = BringWindowToTop(hwnd);
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, width as i32, height as i32, flags);
            let _ = SetForegroundWindow(hwnd);
            if attached {
                let _ = AttachThreadInput(cur_tid, fg_tid, false);
            }
        }
    }

    let _ = window.show();
    let _ = window.set_focus();
    Ok(())
}

#[cfg(not(windows))]
fn show_spanning_overlay(
    window: &tauri::WebviewWindow,
    _x: i32,
    _y: i32,
    _width: u32,
    _height: u32,
) -> Result<(), String> {
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn reveal_overlay(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: u64,
) -> Result<(), String> {
    let frame = {
        let stack = state.frame_stack.read();
        let active = state.active_frame.read();
        let Some(frame) = active.as_ref().filter(|f| f.id == session_id) else {
            return Ok(());
        };
        state.revealed_session_id.store(session_id, Ordering::SeqCst);
        capture::perf::mark_overlay_shown(session_id);
        // A child only acknowledges its paint. The parent window is visible.
        if !stack.is_empty() {
            return Ok(());
        }
        frame.clone()
    };
    #[cfg(windows)]
    if quick_frame::ready(&app,session_id){return Ok(())}
    if let Some(overlay) = app.get_webview_window("overlay") {
        show_spanning_overlay(
            &overlay,
            frame.origin_x,
            frame.origin_y,
            frame.width,
            frame.height,
        )?;
    }
    Ok(())
}

pub fn trigger_capture_with_rect(
    app: &AppHandle,
    mode: CaptureMode,
    auto_select_rect: Option<PhysicalRect>,
) -> Result<(), String> {
    if auto_select_rect.is_none() {
        let state = app.state::<AppState>();
        let mut last = state.last_capture_trigger.write();
        if last.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(220)) {
            return Ok(());
        }
        *last = Some(Instant::now());
    }
    if text_task::defer_capture(app,mode) {return Ok(())}
    if app.state::<AppState>().idle.defer_capture(mode, auto_select_rect) { return Ok(()); }
    // Creating a WebView synchronously in a tray callback can deadlock the
    // Windows message loop. A cold tray launch has no prewarmed overlay.
    if app.get_webview_window("overlay").is_none() {
        let state = app.state::<AppState>();
        if state.opening_overlay.swap(true, Ordering::AcqRel) { return Ok(()); }
        let handle = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(err) = perform_capture(&handle, mode, auto_select_rect) {
                diagnostics::append_log("ERROR", &format!("Cold capture failed: {err}"));
                idle::hidden(&handle,idle::Surface::Overlay);
            }
            handle.state::<AppState>().opening_overlay.store(false, Ordering::Release);
        });
        return Ok(());
    }
    let result=perform_capture(app, mode, auto_select_rect);
    if result.is_err(){idle::hidden(app,idle::Surface::Overlay);}
    result
}

fn perform_capture(
    app: &AppHandle,
    mode: CaptureMode,
    auto_select_rect: Option<PhysicalRect>,
) -> Result<(), String> {
    let cold = app.get_webview_window("overlay").is_none();
    let mode_tag = match mode {
        CaptureMode::Screenshot => "screenshot",
        CaptureMode::Translate => "translate",
        CaptureMode::Ocr => "ocr",
        CaptureMode::ColorPicker => "color_picker",
    };
    let perf_start = capture::perf::begin_trigger(cold, mode_tag);

    let state = app.state::<AppState>();
    state.cancel_active_translation();
    conceal_overlay(app);
    // A delayed reveal must not reopen the old screenshot on capture failure.
    *state.active_frame.write() = None;
    state.frame_stack.write().clear();
    *state.pending_payload.write() = None;
    state.session_staged_count.store(0, Ordering::Release);

    let grab_started = Instant::now();
    let board_was_hidden = crate::board::hide_before_capture(app);
    let vd_res = capture::capture_virtual_desktop();
    crate::board::restore_after_capture(app, board_was_hidden);
    let vd = vd_res?;
    if matches!(mode, CaptureMode::Translate | CaptureMode::Ocr) {
        // Pre-warm isolated OCR ONNX worker in the background while user drags selection box
        crate::ocr::prewarm_async();
    }
    let grab_ms = grab_started.elapsed().as_millis();
    capture::perf::register_session(
        vd.frame.id,
        perf_start,
        vd.frame.width,
        vd.frame.height,
        vd.monitors.len(),
        vd.single_read,
        vd.monitor_cache_hit,
        vd.monitor_layout_us,
        vd.pixels_frozen_us,
        vd.base_windows_us,
    );
    let (
        glass_tier,
        adaptive_glass,
        vlm_enabled,
        ai_phrase_align,
        prompt_template_id,
        color_format,
        target_lang,
    ) = {
        let s = state.settings.read();
        (
            s.glass_tier.clone(),
            s.adaptive_glass,
            s.vlm_enabled,
            s.ai_phrase_align,
            s.prompt_template_id.clone(),
            s.color_format.clone(),
            s.target_lang.clone(),
        )
    };

    let session_id = vd.frame.id;
    let base_regions = vd.detected_windows.clone();
    let uia_targets = vd.top_window_targets;
    let frame_arc = vd.frame.clone();
    let monitors_for_enrich = vd.monitors.clone();
    let enrich_cx = vd.cursor_x;
    let enrich_cy = vd.cursor_y;

    let payload = CaptureReadyPayload {
        gif_recording:gif_active(&state),
        id: session_id,
        mode,
        width: frame_arc.width,
        height: frame_arc.height,
        origin_x: frame_arc.origin_x,
        origin_y: frame_arc.origin_y,
        scale_factor: frame_arc.primary_scale,
        cursor_x: vd.cursor_x,
        cursor_y: vd.cursor_y,
        glass_tier,
        adaptive_glass,
        vlm_enabled,
        ai_phrase_align,
        nest_depth: 1,
        nested_hotkey: state.settings.read().hotkeys.nested_capture.clone(),
        prompt_template_id,
        color_format,
        target_lang,
        monitors: vd.monitors,
        detected_windows: base_regions.clone(),
        auto_select_rect,
    };

    *state.active_frame.write() = Some(frame_arc.clone());
    *state.pending_payload.write() = Some(payload.clone());

    #[cfg(windows)]
    if mode!=CaptureMode::ColorPicker && auto_select_rect.is_none()
        && std::env::var_os("YEAHSHOT_DISABLE_QUICK_FRAME").is_none(){
        quick_frame::begin(app,frame_arc.clone());
    }
    let overlay = match ensure_overlay_window(app) {
        Ok(w)=>w,
        Err(e)=>{cancel_capture(app.clone(),app.state(),session_id);return Err(e)}
    };
    if !state.active_frame.read().as_ref().is_some_and(|f|f.id==session_id){
        idle::hidden(app,idle::Surface::Overlay);
        return Ok(())
    }
    if let Err(err)=position_spanning_overlay_hidden(
        &overlay,
        frame_arc.origin_x,
        frame_arc.origin_y,
        frame_arc.width,
        frame_arc.height,
    ){cancel_capture(app.clone(),app.state(),session_id);return Err(err)}

    let _ = app.emit_to("overlay", "capture-ready", &payload);

    // Safety-net reveal (400ms): normally frontend paints the new frame and calls `reveal_overlay` in ~15-25ms,
    // guaranteeing ZERO flash of the previous screenshot!
    let app_reveal = app.clone();
    let ox = frame_arc.origin_x;
    let oy = frame_arc.origin_y;
    let fw = frame_arc.width;
    let fh = frame_arc.height;
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let state = app_reveal.state::<AppState>();
        if state
            .revealed_session_id
            .load(std::sync::atomic::Ordering::SeqCst)
            == session_id
        {
            return;
        }
        let still_active = state
            .active_frame
            .read()
            .as_ref()
            .map(|f| f.id == session_id)
            .unwrap_or(false);
        #[cfg(windows)]
        if quick_frame::owns(session_id){return;}
        if still_active {
            if let Some(ov) = app_reveal.get_webview_window("overlay") {
                let _ = show_spanning_overlay(&ov, ox, oy, fw, fh);
            }
        }
    });

    let elapsed=grab_started.elapsed().as_millis();
    if elapsed >= 100 {
        tauri::async_runtime::spawn_blocking(move || {
            diagnostics::append_log("DEBUG", &format!(
                "Capture {session_id}: cold={cold} grab={grab_ms}ms editor-dispatch={elapsed}ms"
            ));
        });
    }
    regions::enrich(
        app,
        &frame_arc,
        enrich_cx,
        enrich_cy,
        monitors_for_enrich,
        base_regions,
        uia_targets,
    );
    Ok(())
}

pub fn trigger_capture(app: &AppHandle, mode: CaptureMode) -> Result<(), String> {
    trigger_capture_with_rect(app, mode, None)
}

pub fn trigger_repeat_translate(app: &AppHandle) -> Result<(), String> {
    text_task::repeat(app)
}

pub fn trigger_clipboard_workbench(app: &AppHandle) {
    app.state::<AppState>().pending_workbench.store(true, Ordering::Release);
    present_settings(app);
    let _ = app.emit_to("settings", "workbench-clipboard-translate", ());
}

/// A cold WebView may miss the event. The settings listener consumes the
/// pending request once, after registration, including React strict remounts.
#[tauri::command]
pub fn take_workbench_trigger(window: tauri::WebviewWindow, state: State<'_,AppState>) -> bool {
    window.label() == "settings"
        && !state.idle.settings_closing()
        && state.pending_workbench.swap(false, Ordering::AcqRel)
}

// One ticket per WebView. A late timeout cannot reopen an already hidden window.
static NEXT_SETTINGS: AtomicU64 = AtomicU64::new(2);
fn display_settings(win: &tauri::WebviewWindow) {
    controls::restore(win.app_handle());
    let state = win.app_handle().state::<AppState>();
    let incognito = state.settings.read().incognito_mode;
    let on_top = state.board_for(incognito).always_on_top(incognito);
    let _ = win.set_always_on_top(on_top);
    let _ = win.show();
    let _ = win.unminimize();
    let _ = win.set_focus();
    let _ = win.emit("settings-shown", ());
}
pub fn disarm_settings(app: &AppHandle) {
    app.state::<AppState>().settings_pending.store(0, Ordering::Release);
}
fn reveal_settings(app: &AppHandle, ticket: u64) {
    if ticket == 0 { return; }
    let state = app.state::<AppState>();
    if let Some(win) = app.get_webview_window("settings") {
        if state.settings_pending.compare_exchange(ticket, 0, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            display_settings(&win);
        }
    }
}
pub fn settings_watchdog(app: &AppHandle) {
    let ticket = app.state::<AppState>().settings_pending.load(Ordering::Acquire);
    if ticket == 0 { return; }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        reveal_settings(&app, ticket);
    });
}
#[tauri::command]
pub async fn settings_ready(window: tauri::WebviewWindow) {
    if window.label() != "settings" { return; }
    let app = window.app_handle();
    let ticket = app.state::<AppState>().settings_pending.load(Ordering::Acquire);
    if ticket == 0 { return; }
    tokio::time::sleep(std::time::Duration::from_millis(16)).await;
    reveal_settings(app, ticket);
}
pub fn present_settings(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.idle.defer_settings() { return; }
    if let Some(win) = app.get_webview_window("settings") {
        if state.settings_pending.load(Ordering::Acquire) == 0 { display_settings(&win); }
        return;
    }
    if state.opening_settings.swap(true, Ordering::AcqRel) { return; }
    state.settings_pending.store(NEXT_SETTINGS.fetch_add(1, Ordering::Relaxed), Ordering::Release);
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(config) = app.config().app.windows.iter().find(|w| w.label == "settings") {
            match WebviewWindowBuilder::from_config(&app, config).and_then(|b| b.visible(false).build()) {
                Ok(win) => {
                    sync_titlebar(&win); app.state::<AppState>().idle.restore(&win);
                    settings_watchdog(&app);
                }
                Err(err) => {
                    disarm_settings(&app);
                    app.state::<AppState>().pending_workbench.store(false, Ordering::Release);
                    diagnostics::append_log("ERROR", &format!("Open settings failed: {err}"));
                }
            }
        }
        app.state::<AppState>().opening_settings.store(false, Ordering::Release);
    });
}

fn push_nested(
    stack: &mut Vec<Arc<CapturedFrame>>,
    active: &mut Option<Arc<CapturedFrame>>,
    parent_id: u64,
    depth: usize,
    child: Arc<CapturedFrame>,
) -> bool {
    if depth >= 3 || stack.len() + 1 != depth || active.as_ref().map(|f| f.id) != Some(parent_id) {
        return false;
    }
    if let Some(parent) = active.replace(child) {
        stack.push(parent);
    }
    true
}

#[test]
fn nested_commit_rejects_canceled_replaced_or_popped_parent() {
    let frame = |id| Arc::new(CapturedFrame {
        id, width: 1, height: 1, origin_x: 0, origin_y: 0, primary_scale: 1.,
        scan: Default::default(),
        selection_cache: Default::default(), rgba: vec![0; 4],
    });
    let mut stack = vec![];
    let mut active = None;
    assert!(!push_nested(&mut stack, &mut active, 1, 1, frame(2)));
    active = Some(frame(3));
    assert!(!push_nested(&mut stack, &mut active, 1, 1, frame(4)));
    assert!(!push_nested(&mut stack, &mut active, 3, 2, frame(4)));
    assert!(stack.is_empty());
    assert!(push_nested(&mut stack, &mut active, 3, 1, frame(5)));
    assert!(push_nested(&mut stack, &mut active, 5, 2, frame(6)));
    assert!(!push_nested(&mut stack, &mut active, 6, 3, frame(7)));
    assert_eq!(active.unwrap().id, 6);
    assert_eq!(stack.iter().map(|f| f.id).collect::<Vec<_>>(), [3, 5]);
}

/// Nested capture (`Alt+F1`): captures the live screen INCLUDING the active YeahShot overlay
/// (translations, Big Bang droplets, annotations) as a new layer up to depth 3, with 220ms debounce.
pub fn trigger_nested_capture(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();

    // A parent must be drawable before the renderer can snapshot it. In
    // particular, do not supersede a slow frame fetch with another BitBlt.
    let parent = state.active_frame.read().as_ref().map(|frame| frame.id);
    let Some(parent_id) = parent else { tracing::debug!("Nested shortcut ignored without an active screenshot"); return Ok(()); };
    if parent_id != state.revealed_session_id.load(Ordering::SeqCst)
        || !app.get_webview_window("overlay").is_some_and(|w|w.is_visible().unwrap_or(false)) {
        return Ok(());
    }

    // Guard against a simultaneous WebView fallback and OS shortcut.
    {
        let mut last = state.last_nested_trigger.write();
        if let Some(t) = *last {
            if t.elapsed().as_millis() < 220 {
                return Ok(());
            }
        }
        *last = Some(Instant::now());
    }

    let current_depth = state.frame_stack.read().len() + 1;
    if current_depth >= 3 {
        let _ = app.emit_to("overlay", "nested-limit-reached", 3u8);
        return Ok(());
    }

    // Ask overlay to hide transient helper hints for 1 frame before capturing
    let _ = app.emit_to("overlay", "nested-capture-prepare", ());

    let app_handle = app.clone();
    std::thread::spawn(move || {
        // Minimal 16ms (1 vsync) wait for transient helper pill to hide — removes L2 stutter!
        std::thread::sleep(std::time::Duration::from_millis(16));
        let state = app_handle.state::<AppState>();

        if state.active_frame.read().as_ref().map(|f| f.id) != Some(parent_id) {
            return;
        }
        if state.frame_stack.read().len() + 1 >= 3 {
            let _ = app_handle.emit_to("overlay", "nested-limit-reached", 3u8);
            return;
        }

        // Capture live virtual desktop INCLUDING WS_EX_LAYERED transparent YeahShot overlay (`CAPTUREBLT`)!
        let vd = match capture::capture_virtual_desktop_including_layered() {
            Ok(v) => v,
            Err(e) => {
                diagnostics::append_log("ERROR", &format!("Nested capture failed: {e}"));
                let _ = app_handle.emit_to("overlay", "nested-capture-aborted", e);
                return;
            }
        };

        let next_depth = (current_depth + 1) as u8;

        let (
            glass_tier,
            adaptive_glass,
            vlm_enabled,
            ai_phrase_align,
            prompt_template_id,
            color_format,
            target_lang,
        ) = {
            let s = state.settings.read();
            (
                s.glass_tier.clone(),
                s.adaptive_glass,
                s.vlm_enabled,
                s.ai_phrase_align,
                s.prompt_template_id.clone(),
                s.color_format.clone(),
                s.target_lang.clone(),
            )
        };

        let session_id = vd.frame.id;
        let base_regions = vd.detected_windows.clone();
        let frame_arc = vd.frame.clone();
        let nested_monitors = vd.monitors.clone();
        let nested_cx = vd.cursor_x;
        let nested_cy = vd.cursor_y;

        let payload = CaptureReadyPayload {
        gif_recording:gif_active(&state),
            id: session_id,
            mode: CaptureMode::Screenshot,
            width: frame_arc.width,
            height: frame_arc.height,
            origin_x: frame_arc.origin_x,
            origin_y: frame_arc.origin_y,
            scale_factor: frame_arc.primary_scale,
            cursor_x: vd.cursor_x,
            cursor_y: vd.cursor_y,
            glass_tier,
            adaptive_glass,
            vlm_enabled,
            ai_phrase_align,
            nest_depth: next_depth,
            nested_hotkey: state.settings.read().hotkeys.nested_capture.clone(),
            prompt_template_id,
            color_format,
            target_lang,
            monitors: vd.monitors,
            detected_windows: base_regions.clone(),
            auto_select_rect: None,
        };

        // The parent may have been popped or canceled during BitBlt.
        // Keep the same lock order as nested pop and idle release.
        {
            let mut stack = state.frame_stack.write();
            let mut active = state.active_frame.write();
            if !push_nested(&mut stack, &mut active, parent_id, current_depth, frame_arc.clone()) {
                return;
            }
            *state.pending_payload.write() = Some(payload.clone());
        }

        let _ = app_handle.emit_to("overlay", "nested-capture-ready", &payload);

        regions::enrich(
            &app_handle,
            &frame_arc,
            nested_cx,
            nested_cy,
            nested_monitors,
            base_regions,
            Vec::new(),
        );
    });

    Ok(())
}

#[tauri::command]
pub fn set_hotkey_recording(app: AppHandle, state: State<'_, AppState>, paused: bool) {
    capture::hotkey_hook::set_recording_paused(paused);
    if paused {
        controls::reset_keys();
        // Also pause OS RegisterHotKey bindings while the user is recording a new shortcut
        // in Settings, otherwise pressing existing modifier combos (e.g. Alt+Q / Alt+B) gets
        // swallowed at the OS kernel level before reaching the Settings input box.
        let _ = app.global_shortcut().unregister_all();
    } else {
        let settings = state.settings.read().clone();
        register_all_hotkeys(&app, &settings);
    }
}

fn hotkey_action_slot(action: capture::hotkey_hook::HookAction) -> usize {
    use capture::hotkey_hook::HookAction;
    match action {
        HookAction::Capture(CaptureMode::Screenshot) => 0,
        HookAction::Capture(CaptureMode::Translate) => 1,
        HookAction::Capture(CaptureMode::ColorPicker) => 2,
        HookAction::Capture(CaptureMode::Ocr) => 3,
        HookAction::RepeatTranslate => 4,
        HookAction::ClipboardTranslate => 5,
        HookAction::ClipboardHistory => 6,
        HookAction::NestedCapture => 7,
        HookAction::ToggleBoard => 8,
    }
}

/// Lock-free 180ms deduplicator so running `WH_KEYBOARD_LL` alongside OS `RegisterHotKey`
/// (which also fires over elevated Administrator foreground windows) never double-triggers.
fn should_dispatch_hotkey(action: capture::hotkey_hook::HookAction) -> bool {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::OnceLock;
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    static LAST_MS: [AtomicU64; 9] = [
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
    ];
    let now = (EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64).max(1);
    let slot = &LAST_MS[hotkey_action_slot(action)];
    let prev = slot.load(Ordering::Acquire);
    if prev != 0 && now.saturating_sub(prev) < 180 {
        return false;
    }
    slot.compare_exchange(prev, now, Ordering::SeqCst, Ordering::Relaxed)
        .is_ok()
}

fn dispatch_hotkey_action(app: &AppHandle, action: capture::hotkey_hook::HookAction) {
    use capture::hotkey_hook::HookAction;
    if capture::hotkey_hook::is_recording_paused() || !should_dispatch_hotkey(action) {
        return;
    }
    match action {
        HookAction::Capture(mode) => {
            if let Err(e) = capture_from_shortcut(app, mode) {
                diagnostics::append_log("ERROR", &format!("Hotkey capture failed ({mode:?}): {e}"));
            }
        }
        HookAction::RepeatTranslate => {
            if let Err(e) = trigger_repeat_translate(app) {
                diagnostics::append_log("ERROR", &format!("Repeat translate hotkey failed: {e}"));
            }
        }
        HookAction::ClipboardHistory => crate::popup::open(app, false),
        HookAction::ClipboardTranslate => {
            trigger_clipboard_workbench(app);
        }
        HookAction::NestedCapture => {
            if let Err(e) = trigger_nested_capture(app) {
                diagnostics::append_log("ERROR", &format!("Nested capture hotkey failed: {e}"));
            }
        }
        HookAction::ToggleBoard => {
            crate::board::toggle_board_window(app);
        }
    }
}

pub fn register_all_hotkeys(app: &AppHandle, settings: &AppSettings) -> Vec<String> {
    let mut warnings = Vec::new();
    let manager = app.global_shortcut();
    let _ = manager.unregister_all();
    controls::reset_keys();

    use capture::hotkey_hook::{self, HookAction, HookBinding};

    let entries: [(&str, &str, HookAction); 8] = [
        ("剪贴板历史",&settings.hotkeys.clipboard_history,HookAction::ClipboardHistory),
        (
            "截图翻译",
            &settings.hotkeys.translate_capture,
            HookAction::Capture(CaptureMode::Translate),
        ),
        (
            "普通截图",
            &settings.hotkeys.screenshot_capture,
            HookAction::Capture(CaptureMode::Screenshot),
        ),
        (
            "嵌套叠加截图",
            &settings.hotkeys.nested_capture,
            HookAction::NestedCapture,
        ),
        (
            "打开/隐藏画板",
            &settings.hotkeys.board_toggle,
            HookAction::ToggleBoard,
        ),
        (
            "屏幕取色",
            &settings.hotkeys.color_picker,
            HookAction::Capture(CaptureMode::ColorPicker),
        ),
        (
            "重译上次选区",
            &settings.hotkeys.repeat_translate,
            HookAction::RepeatTranslate,
        ),
        (
            "剪贴板快速翻译",
            &settings.hotkeys.clipboard_translate,
            HookAction::ClipboardTranslate,
        ),
    ];

    // On Windows, strict low-level keyboard hook completely swallows F1/Alt+F1 before browsers/Explorer
    // can trigger Help windows, while modifier combos ALSO register silently with OS `RegisterHotKey`
    // so hotkeys keep working even when an Administrator (UIPI-elevated) window has foreground focus!
    let mut hook_active = false;
    #[cfg(windows)]
    if settings.strict_hotkey_hook {
        let app_dispatch = app.clone();
        hotkey_hook::ensure_installed(move |action| {
            dispatch_hotkey_action(&app_dispatch, action);
        });

        let mut hook_bindings: Vec<HookBinding> = Vec::with_capacity(entries.len());
        for (label, raw_shortcut, action) in entries {
            let trimmed = raw_shortcut.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((vk, ctrl, alt, shift, win)) = hotkey_hook::parse_shortcut_to_vk(trimmed) {
                hook_bindings.push(HookBinding {
                    vk,
                    ctrl,
                    alt,
                    shift,
                    win,
                    action,
                });
            } else {
                warnings.push(format!("{label} 热键 ({trimmed}) 格式暂不支持强力拦截，请检查按键名"));
            }
        }
        if hotkey_hook::is_installed() {
            hotkey_hook::update_bindings(true, hook_bindings);
            hook_active = true;
        } else {
            diagnostics::append_log(
                "WARN",
                "WH_KEYBOARD_LL hook failed to install; falling back to global_shortcut registration",
            );
        }
    }

    if !hook_active {
        hotkey_hook::update_bindings(false, Vec::new());
    }

    for (label, raw_shortcut, action) in entries {
        let trimmed = raw_shortcut.trim();
        if trimmed.is_empty() {
            continue;
        }
        // When WH_KEYBOARD_LL is active, only mirror modifier combos (Ctrl/Alt/Shift/Win) to OS
        // RegisterHotKey for UIPI elevated-window compatibility; keep bare keys like `F1` hook-only.
        if hook_active {
            let has_modifier = hotkey_hook::parse_shortcut_to_vk(trimmed)
                .is_some_and(|(_, ctrl, alt, shift, win)| ctrl || alt || shift || win);
            if !has_modifier {
                continue;
            }
        }
        match trimmed.parse::<Shortcut>() {
            Ok(shortcut) => {
                let app_handle = app.clone();
                let res = manager.on_shortcut(shortcut, move |_app, _sc, event| {
                    if event.state == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        dispatch_hotkey_action(&app_handle, action);
                    }
                });
                if let Err(err) = res {
                    if !hook_active {
                        warnings.push(format!(
                            "{label} 热键 ({trimmed}) 注册失败，可能与其他软件冲突：{err}"
                        ));
                    }
                }
            }
            Err(err) => {
                if !hook_active {
                    warnings.push(format!("{label} 热键 ({trimmed}) 格式无效：{err}"));
                }
            }
        }
    }

    let state = app.state::<AppState>();
    *state.hotkey_warnings.write() = warnings.clone();
    controls::rebind(app);
    warnings
}

pub(crate) fn default_ext_for_format_pub(format: &str) -> &'static str {
    default_ext_for_format(format)
}

pub(crate) fn write_rgba_by_settings_pub(
    target_path: PathBuf,
    rgba: &[u8],
    width: u32,
    height: u32,
    format: &str,
    quality: u8,
    automatic: bool,
) -> Result<PathBuf, String> {
    write_rgba_by_settings(target_path, rgba, width, height, format, quality, automatic)
}

pub(crate) fn next_pin_label() -> String {
    let pin_num = NEXT_PIN_ID.fetch_add(1, Ordering::Relaxed);
    format!("pin-{pin_num}")
}

pub(crate) async fn try_native_picture_pub(
    app: &AppHandle,
    pin: &Arc<PinData>,
    origin: Option<(i32, i32)>,
) -> bool {
    try_native_picture(app, pin, origin).await
}

pub(crate) fn open_webview_pin(
    app: &AppHandle,
    state: &AppState,
    pin_data: Arc<PinData>,
    screen_x: i32,
    screen_y: i32,
) -> Result<String, String> {
    let label = pin_data.id.clone();
    let scale = app
        .monitor_from_point(screen_x as f64, screen_y as f64)
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .unwrap_or(1.0);
    let bar = (34.0 * scale).ceil() as u32;
    let dock = 40 + bar;
    let min_width = (256.0 * scale).ceil() as u32;
    let win_x = screen_x.saturating_sub(24);
    let win_y = screen_y.saturating_sub(dock as i32);
    let win_w = (pin_data.width + 48).max(min_width);
    let win_h = pin_data.height + dock + 12 + bar;
    state.pins.write().insert(label.clone(), pin_data);
    let pin_win = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("pin.html".into()))
        .title(format!("YeahShot {label}"))
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(false)
        .visible(false)
        .inner_size(win_w.max(60) as f64, win_h.max(60) as f64)
        .build()
        .inspect_err(|_| {
            state.pins.write().remove(&label);
        })
        .map_err(|e| format!("Failed to build pin window: {e}"))?;
    disable_dwm_window_chrome(&pin_win);
    let _ = pin_win.set_position(PhysicalPosition::new(win_x, win_y));
    let _ = pin_win.set_size(PhysicalSize::new(win_w.max(60), win_h.max(60)));
    let _ = pin_win.show();
    let _ = pin_win.set_focus();
    Ok(label)
}

pub(crate) async fn start_text_from_rgba(
    app: &AppHandle,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    translate: bool,
) -> Result<(), String> {
    text_task::start_from_rgba(app, width, height, rgba, translate).await
}

fn default_ext_for_format(format: &str) -> &'static str {
    match format {
        "jpeg" | "jpg" => "jpg",
        "webp" => "webp",
        _ => "png",
    }
}

fn prepare_export_rgba(
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    scale_mode: &str,
    primary_scale: f32,
) -> (u32, u32, Vec<u8>) {
    if scale_mode == "logical" && primary_scale > 1.02 {
        let tw = ((width as f32 / primary_scale).round() as u32).max(1);
        let th = ((height as f32 / primary_scale).round() as u32).max(1);
        if tw < width || th < height {
            if let Some(img) = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, rgba.as_slice()) {
                let resized =
                    crate::image_util::resize_rgba(&img, tw, th, image::imageops::FilterType::Lanczos3);
                return (tw, th, resized);
            }
        }
    }
    (width, height, rgba)
}

// Reserve quick-save names atomically, including concurrent saves.
fn reserve_export(mut path: PathBuf) -> Result<(PathBuf, fs::File), String> {
    match fs::File::create_new(&path) {
        Ok(file) => return Ok((path, file)),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("无法创建文件：{e}")),
    }
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    for suffix in 1..=u32::MAX {
        path.set_file_name(format!("{stem}_{suffix}.{ext}"));
        match fs::File::create_new(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("无法创建文件：{e}")),
        }
    }
    Err("同名文件过多".into())
}

// Never truncate a confirmed Save As destination before encoding succeeds.
// A sibling file keeps the final rename on the same filesystem.
pub(crate) fn write_export_file(
    path: PathBuf,
    automatic: bool,
    write: impl FnOnce(fs::File) -> Result<(), String>,
) -> Result<PathBuf, String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let candidate = if automatic {
        path.clone()
    } else {
        path.with_file_name(format!(
            ".yeahshot-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    };
    let (reserved, file) = reserve_export(candidate)?;
    let result = write(file).and_then(|()| {
        if !automatic {
            fs::rename(&reserved, &path)
                .map_err(|e| format!("无法替换文件，请检查权限或文件占用情况：{e}"))?;
        }
        Ok(())
    });
    if let Err(error) = result {
        let _ = fs::remove_file(&reserved);
        return Err(error);
    }
    Ok(if automatic { reserved } else { path })
}

pub(crate) fn write_export_bytes(
    path: PathBuf,
    automatic: bool,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    write_export_file(path, automatic, |mut file| {
        std::io::Write::write_all(&mut file, bytes).map_err(|e| format!("写入文件失败：{e}"))
    })
}

fn write_rgba_by_settings(
    target_path: PathBuf,
    rgba: &[u8],
    width: u32,
    height: u32,
    configured_format: &str,
    quality: u8,
    automatic: bool,
) -> Result<PathBuf, String> {
    let ext = target_path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| default_ext_for_format(configured_format).to_string());

    let img = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, rgba)
        .ok_or_else(|| "Failed to build image buffer".to_string())?;

    if matches!(ext.as_str(), "jpg" | "jpeg")
        && (width == 0 || height == 0 || width > u16::MAX as u32 || height > u16::MAX as u32)
    {
        return Err("JPEG 尺寸超出范围，请改用 PNG".to_string());
    }
    write_export_file(target_path, automatic, |file| {
        match ext.as_str() {
            "jpg" | "jpeg" => {
                use std::io::{BufWriter, Write};
                // The JPEG bit writer emits single bytes. Buffer them and let
                // encode_image read RGBA blocks instead of cloning the RGB plane.
                let capacity = (width as usize * height as usize)
                    .saturating_mul(3)
                    .min(16 * 1024);
                let mut writer = BufWriter::with_capacity(capacity, file);
                image::codecs::jpeg::JpegEncoder::new_with_quality(
                    &mut writer,
                    quality.clamp(60, 100),
                )
                .encode_image(&img)
                .map_err(|e| format!("Failed to encode JPEG: {e}"))?;
                writer
                    .flush()
                    .map_err(|e| format!("Failed to write JPEG: {e}"))?;
            }
            "webp" => {
                let enc = image::codecs::webp::WebPEncoder::new_lossless(file);
                enc.encode(rgba, width, height, image::ExtendedColorType::Rgba8)
                    .map_err(|e| format!("Failed to encode WebP: {e}"))?;
            }
            _ => {
                use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
                use image::ImageEncoder;
                use std::io::{BufWriter, Write};
                let mut writer = BufWriter::with_capacity(64 * 1024, file);
                PngEncoder::new_with_quality(&mut writer, CompressionType::Fast, PngFilter::Sub)
                    .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
                    .map_err(|e| format!("Failed to save PNG: {e}"))?;
                writer
                    .flush()
                    .map_err(|e| format!("Failed to write PNG: {e}"))?;
            }
        }
        Ok(())
    })
}

fn decode_image_data_url_to_rgba(data_url: &str) -> Result<(u32, u32, Vec<u8>), String> {
    let raw_b64 = match data_url.find(";base64,") {
        Some(idx) => &data_url[idx + 8..],
        None => data_url,
    };
    let bytes = BASE64
        .decode(raw_b64.trim())
        .map_err(|e| format!("Invalid image base64: {e}"))?;
    let dyn_img =
        image::load_from_memory(&bytes).map_err(|e| format!("无法解码图片数据: {e}"))?;
    let rgba_img = dyn_img.into_rgba8();
    Ok((rgba_img.width(), rgba_img.height(), rgba_img.into_raw()))
}

#[tauri::command]
pub fn get_pending_capture(state: State<'_, AppState>) -> Option<CaptureReadyPayload> {
    state.pending_payload.read().clone()
}

/// The settings command must finish hiding its own window before capture.
/// The hotkey route does not call this helper.
pub fn hide_settings_for_capture(app: &AppHandle) -> Result<(), String> {
    let Some(window) = app.get_webview_window("settings") else { return Ok(()); };
    controls::restore(app);
    disarm_settings(app);
    window.hide().map_err(|err| format!("无法隐藏设置窗口：{err}"))?;
    let _ = window.emit("settings-hidden", ());
    idle::hidden(app, idle::Surface::Settings);
    #[cfg(windows)]
    let synced = !window.is_visible().unwrap_or(true)
        && unsafe { windows::Win32::Graphics::Dwm::DwmFlush().is_ok() };
    #[cfg(not(windows))]
    let synced = false;
    if !synced {
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
    if window.is_visible().unwrap_or(true) {
        return Err("设置窗口仍然可见，请稍后重试截图".into());
    }
    Ok(())
}

// A shortcut captures the desktop as shown, even when settings has focus.
// Explicit UI buttons use start_capture and hide settings before grabbing.
fn capture_from_shortcut(app: &AppHandle, mode: CaptureMode) -> Result<(), String> {
    let state = app.state::<AppState>();
    let active = state.active_frame.read().as_ref().map(|f|f.id);
    #[cfg(windows)]
    let selecting = active.is_some_and(quick_frame::owns);
    #[cfg(not(windows))]
    let selecting = false;
    if mode == CaptureMode::Screenshot && active.is_some()
        && (state.opening_overlay.load(Ordering::Acquire)
            || selecting
            || app.get_webview_window("overlay").is_some_and(|w|w.is_visible().unwrap_or(false))) {
        tracing::debug!("Preserved active selection on repeated screenshot shortcut");
        return Ok(());
    }
    trigger_capture(app, mode)
}

#[tauri::command]
pub async fn capture_hotkey(app:AppHandle, mode:String)->Result<(),String>{
    match mode.as_str(){
        "screenshot" | "translate" | "color_picker" => capture_from_shortcut(&app,CaptureMode::from_str(&mode)),
        "repeat_translate" => trigger_repeat_translate(&app),
        "clipboard_translate" => { trigger_clipboard_workbench(&app); Ok(()) },
        "clipboard_history" => { crate::popup::open(&app,false); Ok(()) },
        _ => Err("Unknown shortcut".into())
    }
}

#[tauri::command]
pub fn start_capture(app: AppHandle, mode: String) -> Result<(), String> {
    let settings_was_visible = app
        .get_webview_window("settings")
        .is_some_and(|w| w.is_visible().unwrap_or(false));
    let hide_res = if settings_was_visible {
        hide_settings_for_capture(&app)
    } else {
        Ok(())
    };
    let result = hide_res.and_then(|_| {
        if mode == "repeat_translate" {
            trigger_repeat_translate(&app)
        } else if mode == "clipboard_translate" {
            trigger_clipboard_workbench(&app);
            Ok(())
        } else if mode == "clipboard_history" {
            crate::popup::open(&app, false);
            Ok(())
        } else {
            trigger_capture(&app, CaptureMode::from_str(&mode))
        }
    });
    if result.is_err() && settings_was_visible {
        present_settings(&app);
    }
    result
}

#[tauri::command]
pub fn trigger_nested_capture_cmd(app: AppHandle) -> Result<(), String> {
    trigger_nested_capture(&app)
}

pub(crate) fn encode_rgba_to_png_bytes(rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
    use image::ImageEncoder;
    if width == 0 || height == 0 || rgba.len() < (width as usize).checked_mul(height as usize)?.checked_mul(4)? {
        return None;
    }
    let mut buf = Vec::with_capacity((width as usize * height as usize / 2).min(2 * 1024 * 1024));
    PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, PngFilter::Sub)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .ok()?;
    Some(buf)
}

fn push_staged_clip(
    state: &AppState, depth: u8, width: u32, height: u32, rgba: Vec<u8>,
    png_bytes: Vec<u8>, is_collage: bool,
) -> Arc<StagedClipEntry> {
    let incognito = state.settings.read().incognito_mode;
    let board_item = state.board_for(incognito).push_image(width, height, png_bytes.clone(), depth, is_collage, None, incognito);
    state.session_staged_count.fetch_add(1, Ordering::AcqRel);
    let entry = Arc::new(StagedClipEntry {
        id: board_item.id,
        is_collage,
        depth,
        width,
        height,
        created_label: board_item.created_label,
        rgba,
        png_bytes,
    });
    entry
}

#[allow(dead_code)]
fn insert_staged(clips: &mut Vec<Arc<StagedClipEntry>>, entry: Arc<StagedClipEntry>) {
    let is_collage = entry.is_collage;
    clips.insert(0, entry);
    // Keep eight source slots independent of generated results.
    let mut remaining = if is_collage { 2usize } else { 8 };
    clips.retain(|clip| {
        if clip.is_collage != is_collage { return true; }
        if remaining == 0 { return false; }
        remaining -= 1;
        true
    });
}

/// Reveals or refreshes the board ONLY if clips were actively collected during this session,
/// keeping normal copy/save/cancel screenshot short-paths unobtrusive!
pub fn show_staged_tray_if_non_empty(app: &AppHandle) {
    let state = app.state::<AppState>();
    let added = state.session_staged_count.swap(0, Ordering::AcqRel);
    if added == 0 {
        return;
    }
    let incognito = state.settings.read().incognito_mode;
    if state.board_for(incognito).count(incognito) == 0 {
        return;
    }
    let _ = app.emit_to("settings", "board-session-added", added);
    crate::board::open_board_window(app, false);
}

#[tauri::command]
pub fn get_staged_clips(state: State<'_, AppState>) -> Vec<StagedClipDto> {
    let incognito = state.settings.read().incognito_mode;
    state.board_for(incognito).staged_dtos(incognito)
}

#[tauri::command]
pub fn copy_staged_clip(state: State<'_, AppState>, id: String) -> Result<String, String> {
    crate::board::copy_board_item(state, id)
}

#[tauri::command]
pub async fn save_staged_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    custom_path: Option<String>,
) -> Result<String, String> {
    let origin = crate::board::current_export_origin(&state);
    crate::board::save_board_item(app, id, custom_path, origin).await
}

fn write_staged_png(
    found: &StagedClipEntry,
    dir_str: &str,
    custom_path: Option<String>,
) -> Result<String, String> {
    let automatic = custom_path.is_none();
    let target_path = if let Some(p) = custom_path {
        PathBuf::from(p)
    } else {
        let dir = PathBuf::from(dir_str);
        fs::create_dir_all(&dir).map_err(|e| format!("创建截图目录失败: {e}"))?;
        let ts = Local::now().format("%Y%m%d_%H%M%S");
        if found.is_collage {
            dir.join(format!("YeahShot_Collage_{ts}.png"))
        } else {
            dir.join(format!("YeahShot_L{}_{ts}.png", found.depth))
        }
    };

    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }

    let target_path = write_export_bytes(target_path, automatic, &found.png_bytes)?;
    Ok(target_path.to_string_lossy().into_owned())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchSaveResult {
    saved: usize,
    failed: Vec<String>,
    incognito: bool,
    indexed: usize,
}

fn save_staged_batch(
    clips: &[Arc<StagedClipEntry>],
    dir: &str,
    history: Option<&HistoryStore>,
    max_mb: u32,
    days: u32,
) -> BatchSaveResult {
    let mut paths = Vec::new();
    let mut failed = Vec::new();
    // The history index inserts at the front, just like the tray.
    for (i, clip) in clips.iter().enumerate().rev() {
        match write_staged_png(clip, dir, None) {
            Ok(path) => {
                if let Some(store) = history {
                    store.add_screenshot(
                        &clip.rgba,
                        clip.width,
                        clip.height,
                        path.clone(),
                        max_mb,
                        days,
                    );
                }
                paths.push(path);
            }
            Err(e) => failed.push(format!("第 {} 张：{e}", i + 1)),
        }
    }
    let indexed = history.map_or(0, |store| store.count_saved_paths(&paths));
    BatchSaveResult {
        saved: paths.len(),
        failed,
        incognito: history.is_none(),
        indexed,
    }
}

#[tauri::command]
pub async fn save_all_staged_clips(
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    view: bool,
) -> Result<BatchSaveResult, String> {
    if !matches!(window.label(), "staged-tray" | "settings") {
        return Err("请从画板保存".into());
    }
    let clips = state.staged_clips.read().clone();
    if clips.is_empty() {
        return Err("收集箱为空".into());
    }
    let (dir, private, mb, days) = {
        let s = state.settings.read();
        (
            s.screenshot_dir.clone(),
            s.incognito_mode,
            s.history_max_mb,
            s.history_retention_days,
        )
    };
    let history = (!private).then(|| state.history.clone());
    let result = tauri::async_runtime::spawn_blocking(move || {
        save_staged_batch(&clips, &dir, history.as_deref(), mb, days)
    })
    .await
    .map_err(|e| e.to_string())?;
    if view && result.indexed > 0 {
        if result.failed.is_empty() && result.indexed == result.saved {
            let _ = window.minimize();
        }
        crate::popup::navigate_settings(&app, "history".into());
    }
    Ok(result)
}

#[tauri::command]
pub fn remove_staged_clip(app: AppHandle, state: State<'_, AppState>, id: String) -> Vec<StagedClipDto> {
    let incognito = state.settings.read().incognito_mode;
    let _ = state.board_for(incognito).remove_items(&[id], incognito);
    crate::board::emit_board_updated(&app, &state);
    state.board_for(incognito).staged_dtos(incognito)
}

#[tauri::command]
pub fn clear_staged_clips(app: AppHandle, state: State<'_, AppState>) {
    let incognito = state.settings.read().incognito_mode;
    state.board_for(incognito).clear_all(incognito);
    crate::board::emit_board_updated(&app, &state);
    crate::board::hide_board_window(&app);
}

/// 0ms Multi-Region Collect: adds the current selection (raw or annotated) into the Board
/// WITHOUT closing or re-capturing the frozen screen so the user can collect multiple regions in a row!
#[tauri::command]
pub fn stage_selection_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    annotated_png_base64: Option<String>,
    session_id: u64,
) -> Result<StagedClipDto, String> {
    let frame = export_frame(&state, session_id)?;
    let cur_depth = (state.frame_stack.read().len() + 1) as u8;
    let (cw, ch, rgba) = if let Some(b64) = annotated_png_base64 {
        decode_image_data_url_to_rgba(&b64)?
    } else {
        capture::crop_rgba(&frame, x, y, width, height)?
    };
    drop(frame);
    let png = encode_rgba_to_png_bytes(&rgba, cw, ch).ok_or("收集截图失败")?;
    let dto = push_staged_clip(&state, cur_depth, cw, ch, rgba, png, false).to_dto();
    // Live-update board if already open (without stealing focus from overlay!)
    crate::board::emit_board_updated(&app, &state);
    Ok(dto)
}

fn compose_collage_rgba(
    clips: &[(u32, u32, impl AsRef<[u8]>)],
    horizontal: bool,
    align_max: bool,
    gutter: u32,
    pad: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let Some(cross) = clips.iter().map(|c| if horizontal { c.1 } else { c.0 }).max() else {
        return Err("暂存箱为空，无法拼图".to_string());
    };
    const TOO_LARGE: &str = "拼图尺寸过大，请减少图片数量或关闭对齐";
    let margin = pad.checked_mul(2).ok_or(TOO_LARGE)?;
    let mut length = margin;
    let mut layout = Vec::with_capacity(clips.len());
    for (w, h, pixels) in clips {
        let pixels = pixels.as_ref();
        if *w == 0 || *h == 0 || u64::from(*w) * u64::from(*h) != (pixels.len() / 4) as u64 {
            return Err("暂存截图尺寸无效".to_string());
        }
        let (along, across) = if horizontal { (*w, *h) } else { (*h, *w) };
        let scaled = if align_max && across != cross {
            let n = (along as f64 * (cross as f64 / across as f64)).round().max(1.0);
            if n > u32::MAX as f64 { return Err(TOO_LARGE.into()); }
            n as u32
        } else {
            along
        };
        if !layout.is_empty() {
            length = length.checked_add(gutter).ok_or(TOO_LARGE)?;
        }
        length = length.checked_add(scaled).ok_or(TOO_LARGE)?;
        let side = if align_max { cross } else { across };
        let (tw, th) = if horizontal { (scaled, side) } else { (side, scaled) };
        layout.push((tw, th));
    }
    let span = cross.checked_add(margin).ok_or(TOO_LARGE)?;
    let (out_w, out_h) = if horizontal { (length, span) } else { (span, length) };
    let bytes = (out_w as usize).checked_mul(out_h as usize)
        .and_then(|n| n.checked_mul(4)).ok_or(TOO_LARGE)?;

    // Borrow matching images and sample aligned ones directly into the canvas.
    let mut normalized = Vec::with_capacity(clips.len());
    for ((w, h, pixels), (tw, th)) in clips.iter().zip(layout) {
        let append = crate::image_util::collage_rows(pixels.as_ref(), *w, *h, tw, th)
            .ok_or(TOO_LARGE)?;
        normalized.push((tw, th, append));
    }
    let mut canvas = Vec::new();
    canvas.try_reserve_exact(bytes).map_err(|_| TOO_LARGE)?;
    // Append in display order. Write the background only where it is
    // visible, without clearing or painting over the image rows first.
    fn background(dst: &mut Vec<u8>, pixels: usize) {
        let start = dst.len();
        dst.resize(start + pixels * 4, 0);
        for px in dst[start..].chunks_exact_mut(4) {
            px.copy_from_slice(&[11, 18, 32, 255]);
        }
    }
    let full_row = out_w as usize;
    let pad = pad as usize;
    let gutter = gutter as usize;
    background(&mut canvas, full_row * pad);
    if horizontal {
        for y in 0..cross {
            background(&mut canvas, pad);
            for (i, (cw, ch, append)) in normalized.iter_mut().enumerate() {
                if i != 0 { background(&mut canvas, gutter); }
                let top = (cross - *ch) / 2;
                if y < top || y - top >= *ch {
                    background(&mut canvas, *cw as usize);
                } else {
                    append((y - top) as usize, &mut canvas);
                }
            }
            background(&mut canvas, pad);
        }
    } else {
        for (i, (cw, ch, mut append)) in normalized.into_iter().enumerate() {
            if i != 0 { background(&mut canvas, full_row * gutter); }
            let left = pad + ((cross - cw) / 2) as usize;
            let right = full_row - left - cw as usize;
            for y in 0..ch as usize {
                background(&mut canvas, left);
                append(y, &mut canvas);
                background(&mut canvas, right);
            }
        }
    }
    background(&mut canvas, full_row * pad);
    debug_assert_eq!(canvas.len(), bytes);
    Ok((out_w, out_h, canvas))
}

/// One-click Vertical or Horizontal Collage of all collected clips in `staged_clips`.
#[tauri::command]
pub fn stitch_staged_clips(
    app: AppHandle,
    state: State<'_, AppState>,
    direction: String,
    action: String,
    custom_path: Option<String>,
    align_max: Option<bool>,
) -> Result<String, String> {
    // Chronological order (oldest collected first -> top/left)
    let horizontal = direction == "horizontal";
    let should_align = align_max.unwrap_or(true);
    let (count, (ow, oh, rgba)) = {
        let clips: Vec<_> = state.staged_clips.read().iter().filter(|c| !c.is_collage).cloned().collect();
        if clips.len() < 2 {
            return Err("至少需要 2 张收集的截图才能拼图".to_string());
        }
        let ordered: Vec<_> = clips.iter().rev()
            .map(|c| (c.width, c.height, c.rgba.as_slice()))
            .collect();
        (clips.len(), compose_collage_rgba(&ordered, horizontal, should_align, 16, 16)?)
    };

    let (img_format, img_quality, dir_str, incognito, hist_mb, hist_days) = {
        let s = state.settings.read();
        (
            s.image_format.clone(),
            s.image_quality,
            s.screenshot_dir.clone(),
            s.incognito_mode,
            s.history_max_mb,
            s.history_retention_days,
        )
    };

    let png = encode_rgba_to_png_bytes(&rgba, ow, oh).ok_or("拼图编码失败")?;
    let message = if action == "save" {
        let automatic = custom_path.is_none();
        let target_path = if let Some(p) = custom_path {
            PathBuf::from(p)
        } else {
            let dir = PathBuf::from(dir_str);
            fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {e}"))?;
            let ts = Local::now().format("%Y%m%d_%H%M%S");
            let ext = default_ext_for_format(&img_format);
            let tag = if horizontal { "H" } else { "V" };
            dir.join(format!("YeahShot_Collage_{tag}_{ts}.{ext}"))
        };
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
        }
        let target_path = write_rgba_by_settings(target_path, &rgba, ow, oh, &img_format, img_quality, automatic)?;
        let path_str = target_path.to_string_lossy().into_owned();
        if !incognito {
            state
                .history
                .add_screenshot(&rgba, ow, oh, path_str.clone(), hist_mb, hist_days);
        }
        format!("已保存拼图 ({ow}×{oh})")
    } else {
        if !incognito {
            state
                .history
                .add_screenshot(&rgba, ow, oh, String::new(), hist_mb, hist_days);
        }
        let mut clipboard =
            Clipboard::new().map_err(|e| format!("Failed to open system clipboard: {e}"))?;
        clipboard
            .set_image(ImageData {
                width: ow as usize,
                height: oh as usize,
                bytes: Cow::Borrowed(&rgba),
            }).inspect(|_|crate::clipboard::watcher::mark_own())
            .map_err(|e| format!("复制拼图失败: {e}"))?;
        format!(
            "已{}拼图并复制 ({ow}×{oh}，共 {} 张)",
            if horizontal { "横向" } else { "纵向" },
            count
        )
    };
    push_staged_clip(&state, 0, ow, oh, rgba, png, true);
    let updated: Vec<_> = state.staged_clips.read().iter().map(|c| c.to_dto()).collect();
    let _ = app.emit_to("staged-tray", "staged-clips-updated", updated);
    Ok(message)
}

// Match the frame and mutate both slots under the same locks as push_nested.
// A repeated close for L3 must never pop L2 or cancel its translation.
fn finish_layer(
    stack: &mut Vec<Arc<CapturedFrame>>,
    active: &mut Option<Arc<CapturedFrame>>,
    session_id: u64,
    parent_id: Option<u64>,
) -> bool {
    if active.as_ref().map(|f| f.id) != Some(session_id) {
        return false;
    }
    if let Some(parent) = parent_id {
        if stack.last().map(|f| f.id) != Some(parent) {
            return false;
        }
        *active = stack.pop();
    } else {
        // A reloaded renderer can have the current snapshot but no parents.
        // It must still be able to dismiss the whole matching capture.
        stack.clear();
        *active = None;
    }
    true
}

#[test]
fn close_only_releases_the_requested_layer_once() {
    let frame = |id| Arc::new(CapturedFrame {
        id, width: 1, height: 1, origin_x: 0, origin_y: 0, primary_scale: 1.,
        scan: Default::default(),
        selection_cache: Default::default(), rgba: vec![0; 4],
    });
    let mut stack = vec![frame(1), frame(2)];
    let mut active = Some(frame(3));
    let child = Arc::downgrade(active.as_ref().unwrap());
    assert!(!finish_layer(&mut stack, &mut active, 3, Some(1)));
    assert!(!finish_layer(&mut stack, &mut active, 1, None));
    assert!(finish_layer(&mut stack, &mut active, 3, Some(2)));
    assert!(child.upgrade().is_none());
    assert!(!finish_layer(&mut stack, &mut active, 3, Some(2)));
    assert!(finish_layer(&mut stack, &mut active, 2, Some(1)));
    assert!(!finish_layer(&mut stack, &mut active, 1, Some(2)));
    assert!(finish_layer(&mut stack, &mut active, 1, None));
    assert!(active.is_none() && stack.is_empty());
    active = Some(frame(4));
    assert!(!finish_layer(&mut stack, &mut active, 1, None));
    assert_eq!(active.as_ref().unwrap().id, 4);
    assert!(push_nested(&mut stack, &mut active, 4, 1, frame(5)));
    assert!(finish_layer(&mut stack, &mut active, 5, None));
    assert!(active.is_none() && stack.is_empty());
}

fn close_layer(state: &AppState, session_id: u64, parent_id: Option<u64>) -> bool {
    let mut stack = state.frame_stack.write();
    let mut active = state.active_frame.write();
    if !finish_layer(&mut stack, &mut active, session_id, parent_id) {
        return false;
    }
    state.revealed_session_id.store(parent_id.unwrap_or(0), Ordering::SeqCst);
    *state.pending_payload.write() = None;
    state.cancel_active_translation();
    true
}

#[tauri::command]
pub fn cancel_capture(app: AppHandle, state: State<'_, AppState>, session_id: u64) -> bool {
    if !close_layer(&state, session_id, None) {
        return false;
    }
    // Window operations can dispatch more messages. Never hold the locks
    // during hide, or clear a replacement capture after it returns.
    conceal_overlay_session(&app, Some(session_id));
    idle::hidden(&app, idle::Surface::Overlay);
    // Pop up independent L2/L3 staged selector tray if user captured nested clips during this session!
    show_staged_tray_if_non_empty(&app);
    true
}

/// Pops the current nested layer (L2/L3) back to the previous layer and frees top frame memory immediately.
#[tauri::command]
pub fn pop_nested_capture(state: State<'_, AppState>, session_id: u64, parent_id: u64) -> bool {
    close_layer(&state, session_id, Some(parent_id))
}

/// Copies a staged nested screenshot (PNG data URL) back into the system clipboard without closing L1!
#[tauri::command]
pub fn copy_staged_png(png_base64: String) -> Result<(), String> {
    let (cw, ch, rgba) = decode_image_data_url_to_rgba(&png_base64)?;
    let mut clipboard =
        Clipboard::new().map_err(|e| format!("Failed to open system clipboard: {e}"))?;
    clipboard
        .set_image(ImageData {
            width: cw as usize,
            height: ch as usize,
            bytes: Cow::Owned(rgba),
        }).inspect(|_|crate::clipboard::watcher::mark_own())
        .map_err(|e| format!("Failed to copy staged image: {e}"))
}

#[tauri::command]
pub fn cancel_translation(state: State<'_, AppState>) {
    state.cancel_active_translation();
}

fn export_frame(state: &AppState, session_id: u64) -> Result<Arc<CapturedFrame>, String> {
    if let Some(frame)=state.text.frame(session_id){return Ok(frame)}
    state.active_frame.read().as_ref()
        .filter(|frame| frame.id == session_id)
        .cloned()
        .ok_or_else(|| "截图已切换，请重新选择".to_string())
}

// Export may complete after the next capture. Retire only its own layer.
fn finish_export(app: &AppHandle, state: &AppState, session_id: u64) {
    let parent = state.frame_stack.read().last().map(|frame| frame.id);
    if close_layer(state, session_id, parent) {
        if parent.is_none() {
            conceal_overlay_session(app, Some(session_id));
            idle::hidden(app, idle::Surface::Overlay);
            show_staged_tray_if_non_empty(app);
        }
        capture::perf::mark_overlay_exited(session_id);
    }
}

#[tauri::command]
pub fn get_capture_perf_summary() -> capture::perf::CapturePerfSummaryDto {
    capture::perf::summary_stats()
}

#[tauri::command]
pub fn copy_selection_image(
    app: AppHandle,
    state: State<'_, AppState>,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    session_id: u64,
    keep_overlay_for_nest: Option<bool>,
) -> Result<Option<String>, String> {
    capture::perf::mark_confirm_start(session_id, false);
    let frame = export_frame(&state, session_id)?;

    let (raw_w, raw_h, raw_rgba) = capture::crop_rgba(&frame, x, y, width, height)?;
    let (export_scale_mode, incognito, hist_mb, hist_days) = {
        let s = state.settings.read();
        (
            s.export_scale_mode.clone(),
            s.incognito_mode,
            s.history_max_mb,
            s.history_retention_days,
        )
    };
    let (cw, ch, rgba) =
        prepare_export_rgba(raw_rgba, raw_w, raw_h, &export_scale_mode, frame.primary_scale);

    drop(frame);
    copy_export(
        &app,
        &state,
        session_id,
        (cw, ch, rgba),
        keep_overlay_for_nest.unwrap_or(false),
        (incognito, hist_mb, hist_days),
        None,
    )
}

#[tauri::command]
pub fn copy_annotated_png(
    app: AppHandle,
    state: State<'_, AppState>,
    png_base64: String,
    session_id: u64,
    keep_overlay_for_nest: Option<bool>,
) -> Result<Option<String>, String> {
    capture::perf::mark_confirm_start(session_id, true);
    export_frame(&state, session_id)?;
    let (cw, ch, rgba) = decode_image_data_url_to_rgba(&png_base64)?;

    let policy = {
        let s = state.settings.read();
        (s.incognito_mode, s.history_max_mb, s.history_retention_days)
    };
    copy_export(
        &app,
        &state,
        session_id,
        (cw, ch, rgba),
        keep_overlay_for_nest.unwrap_or(false),
        policy,
        Some(png_base64),
    )
}

fn copy_export(
    app: &AppHandle,
    state: &AppState,
    session_id: u64,
    (width, height, rgba): (u32, u32, Vec<u8>),
    keep_nested: bool,
    (incognito, max_mb, days): (bool, u32, u32),
    original_url: Option<String>,
) -> Result<Option<String>, String> {
    let depth = (state.frame_stack.read().len() + 1) as u8;
    let result = Clipboard::new().and_then(|mut clipboard| {
        clipboard
            .set_image(ImageData {
                width: width as usize,
                height: height as usize,
                bytes: Cow::Borrowed(&rgba),
            })
            .inspect(|_| crate::clipboard::watcher::mark_own())
    });

    if let Err(e) = result {
        // Preserve history even on clipboard failure, without hiding the overlay.
        if !incognito {
            state.history.enqueue_screenshot(
                rgba,
                (width, height),
                String::new(),
                None,
                max_mb,
                days,
                Some(session_id),
            );
        } else {
            capture::perf::finish_without_history(session_id);
        }
        return Err(format!("复制截图失败：{e}"));
    }

    capture::perf::mark_output_written(session_id);

    // Only a nested L2/L3 copy needs an in-memory PNG for the staged strip.
    let nested_png = if keep_nested && depth > 1 {
        encode_rgba_to_png_bytes(&rgba, width, height)
    } else {
        None
    };

    // Immediately exit/pop the overlay BEFORE history thumbnail/PNG/index I/O!
    finish_export(app, state, session_id);

    if let Some(png) = nested_png {
        let url = original_url.unwrap_or_else(|| {
            let mut url = String::with_capacity(22 + png.len().div_ceil(3) * 4);
            url.push_str("data:image/png;base64,");
            BASE64.encode_string(&png, &mut url);
            url
        });
        if !incognito {
            state.history.enqueue_screenshot(
                rgba.clone(),
                (width, height),
                String::new(),
                Some(png.clone()),
                max_mb,
                days,
                Some(session_id),
            );
        } else {
            capture::perf::finish_without_history(session_id);
        }
        push_staged_clip(state, depth, width, height, rgba, png, false);
        return Ok(Some(url));
    }

    if !incognito {
        state.history.enqueue_screenshot(
            rgba,
            (width, height),
            String::new(),
            None,
            max_mb,
            days,
            Some(session_id),
        );
    } else {
        capture::perf::finish_without_history(session_id);
    }
    Ok(None)
}

fn header_str<'a>(req: &'a tauri::ipc::Request<'_>, name: &str) -> Option<&'a str> {
    req.headers().get(name).and_then(|v| v.to_str().ok())
}

fn decode_binary_annotated_payload<'a>(
    req: &'a tauri::ipc::Request<'_>,
) -> Result<(u64, String, u32, u32, &'a [u8]), String> {
    let session_id = header_str(req, "x-session-id")
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| "缺少有效的 session_id".to_string())?;
    let format = header_str(req, "x-format").unwrap_or("png").to_ascii_lowercase();
    let width = header_str(req, "x-width")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let height = header_str(req, "x-height")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let raw = match req.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => bytes.as_slice(),
        tauri::ipc::InvokeBody::Json(_) => {
            return Err("需要二进制图像数据负载".to_string());
        }
    };
    if raw.is_empty() {
        return Err("导出图像数据为空".to_string());
    }
    Ok((session_id, format, width, height, raw))
}

/// Stage 6 Binary IPC for Annotated Copy: accepts raw RGBA (for small/medium selections, zero PNG encode/decode!)
/// or raw PNG bytes (for >1.2MP / 4K selections, zero Base64 inflation!).
#[tauri::command]
pub fn copy_annotated_bytes(
    app: AppHandle,
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> Result<Option<String>, String> {
    let (session_id, fmt, width, height, raw) = decode_binary_annotated_payload(&request)?;
    let keep_nested = header_str(&request, "x-keep-nested")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let compose_us = header_str(&request, "x-compose-us").and_then(|s| s.parse().ok()).unwrap_or(0);
    capture::perf::mark_composite_start(session_id, compose_us);
    export_frame(&state, session_id)?;

    let (cw, ch, rgba) = if fmt == "rgba" {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .filter(|&n| n > 0)
            .ok_or_else(|| "无效的二进制 RGBA 尺寸".to_string())?;
        if raw.len() != expected {
            return Err("RGBA 字节长度与尺寸不匹配".to_string());
        }
        (width, height, raw.to_vec())
    } else {
        let img = image::load_from_memory(raw)
            .map_err(|e| format!("解码标注 PNG 失败: {e}"))?
            .to_rgba8();
        (img.width(), img.height(), img.into_raw())
    };

    let policy = {
        let s = state.settings.read();
        (s.incognito_mode, s.history_max_mb, s.history_retention_days)
    };
    copy_export(&app, &state, session_id, (cw, ch, rgba), keep_nested, policy, None)
}

/// Stage 6 Binary IPC for Annotated Save:
/// - When saving 1:1 PNG (the default path!), writes the frontend's binary PNG bytes directly to disk
///   with ZERO PNG decode+re-encode on the foreground thread, immediately exits the overlay, and
///   decodes on the background history worker solely to build the 480px JPEG thumbnail!
/// - When saving JPG/WebP or logical 1x scaled output, decodes binary PNG/RGBA without Base64 and applies
///   configured quality & scale settings cleanly.
#[tauri::command]
pub fn save_annotated_bytes(
    app: AppHandle,
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> Result<String, String> {
    let (session_id, fmt, width, height, raw) = decode_binary_annotated_payload(&request)?;
    let custom_path = header_str(&request, "x-custom-path-b64")
        .filter(|s| !s.is_empty())
        .map(|b64| BASE64.decode(b64).ok().and_then(|bytes| String::from_utf8(bytes).ok())
            .filter(|p| !p.is_empty()).ok_or_else(|| "保存路径无效，请重新选择".to_string()))
        .transpose()?;

    let compose_us = header_str(&request, "x-compose-us").and_then(|s| s.parse().ok()).unwrap_or(0);
    capture::perf::mark_composite_start(session_id, compose_us);
    let primary_scale = export_frame(&state, session_id)?.primary_scale;

    let (img_format, scale_mode, dir_str, incognito, hist_mb, hist_days) = {
        let s = state.settings.read();
        (
            s.image_format.clone(),
            s.export_scale_mode.clone(),
            s.screenshot_dir.clone(),
            s.incognito_mode,
            s.history_max_mb,
            s.history_retention_days,
        )
    };

    let is_1to1 = state.text.frame(session_id).is_some()
        || scale_mode != "logical_1x"
        || (primary_scale - 1.0).abs() < 0.01;
    let target_is_png = custom_path
        .as_deref()
        .map(|p| p.to_ascii_lowercase().ends_with(".png"))
        .unwrap_or_else(|| default_ext_for_format(&img_format) == "png");

    // Fast path: raw binary PNG + 1:1 PNG target -> direct disk write with 0 foreground decode/re-encode!
    if fmt == "png" && is_1to1 && target_is_png {
        let automatic = custom_path.is_none();
        let target_path = if let Some(p) = custom_path {
            PathBuf::from(p)
        } else {
            let dir = PathBuf::from(dir_str);
            let ts = Local::now().format("%Y%m%d_%H%M%S");
            dir.join(format!("YeahShot_{ts}.png"))
        };
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create parent dir: {e}"))?;
        }
        let target_path = write_export_bytes(target_path, automatic, raw)?;
        let path_str = target_path.to_string_lossy().into_owned();
        capture::perf::mark_output_written(session_id);

        finish_export(&app, &state, session_id);

        if !incognito {
            // Pass empty `rgba` + `Some(raw)` PNG bytes: worker decodes in background to build 480px thumbnail!
            state.history.enqueue_screenshot(
                Vec::new(),
                (width, height),
                path_str.clone(),
                Some(raw.to_vec()),
                hist_mb,
                hist_days,
                Some(session_id),
            );
        } else {
            capture::perf::finish_without_history(session_id);
        }
        return Ok(path_str);
    }

    let pixels = if fmt == "rgba" {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .filter(|&n| n > 0)
            .ok_or_else(|| "无效的二进制 RGBA 尺寸".to_string())?;
        if raw.len() != expected {
            return Err("RGBA 字节长度与尺寸不匹配".to_string());
        }
        (width, height, raw.to_vec())
    } else {
        let img = image::load_from_memory(raw)
            .map_err(|e| format!("解码标注 PNG 失败: {e}"))?
            .to_rgba8();
        (img.width(), img.height(), img.into_raw())
    };
    save_capture(&app, &state, session_id, custom_path, primary_scale, pixels)
}

#[tauri::command]
pub fn save_annotated_png(
    app: AppHandle,
    state: State<'_, AppState>,
    png_base64: String,
    custom_path: Option<String>,
    session_id: u64,
) -> Result<String, String> {
    capture::perf::mark_confirm_start(session_id, true);
    let primary_scale = export_frame(&state, session_id)?.primary_scale;
    let pixels = decode_image_data_url_to_rgba(&png_base64)?;
    drop(png_base64);
    save_capture(&app, &state, session_id, custom_path, primary_scale, pixels)
}

#[tauri::command]
pub fn save_selection_image(
    app: AppHandle,
    state: State<'_, AppState>,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    custom_path: Option<String>,
    session_id: u64,
) -> Result<String, String> {
    capture::perf::mark_confirm_start(session_id, false);
    let frame = export_frame(&state, session_id)?;

    let pixels = capture::crop_rgba(&frame, x, y, width, height)?;
    let primary_scale = frame.primary_scale;
    drop(frame);
    save_capture(&app, &state, session_id, custom_path, primary_scale, pixels)
}

fn save_capture(
    app: &AppHandle,
    state: &AppState,
    session_id: u64,
    custom_path: Option<String>,
    primary_scale: f32,
    (raw_w, raw_h, raw_rgba): (u32, u32, Vec<u8>),
) -> Result<String, String> {
    let (img_format, img_quality, scale_mode, dir_str, incognito, hist_mb, hist_days) = {
        let s = state.settings.read();
        (
            s.image_format.clone(),
            s.image_quality,
            s.export_scale_mode.clone(),
            s.screenshot_dir.clone(),
            s.incognito_mode,
            s.history_max_mb,
            s.history_retention_days,
        )
    };
    let (cw,ch,rgba)=if state.text.frame(session_id).is_some(){(raw_w,raw_h,raw_rgba)}else{prepare_export_rgba(raw_rgba, raw_w, raw_h, &scale_mode, primary_scale)};

    let automatic = custom_path.is_none();
    let target_path = if let Some(p) = custom_path {
        PathBuf::from(p)
    } else {
        let dir = PathBuf::from(dir_str);
        let ts = Local::now().format("%Y%m%d_%H%M%S");
        let ext = default_ext_for_format(&img_format);
        dir.join(format!("YeahShot_{ts}.{ext}"))
    };

    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create parent dir: {e}"))?;
    }

    let target_path = write_rgba_by_settings(
        target_path, &rgba, cw, ch, &img_format, img_quality, automatic,
    )?;
    let path_str = target_path.to_string_lossy().into_owned();
    capture::perf::mark_output_written(session_id);

    // Immediately hide/pop overlay as soon as target file write succeeds!
    finish_export(app, state, session_id);

    if !incognito {
        state.history.enqueue_screenshot(
            rgba,
            (cw, ch),
            path_str.clone(),
            None,
            hist_mb,
            hist_days,
            Some(session_id),
        );
    } else {
        capture::perf::finish_without_history(session_id);
    }

    Ok(path_str)
}

/// V1.5 Desktop Pin-to-Screen: MUST be `async fn` on Windows!
#[tauri::command]
pub async fn create_pin_window(
    app: AppHandle,
    state: State<'_, AppState>,
    kind: PinKind,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    annotated_png_base64: Option<String>,
    corner_radius: Option<u32>,
    blocks: Option<Vec<ParagraphBlock>>,
    translations: Option<HashMap<usize, String>>,
    color_info: Option<ColorPinInfo>,
    session_id: u64,
) -> Result<String, String> {
    export_frame(&state, session_id)?;
    let pin_num = NEXT_PIN_ID.fetch_add(1, Ordering::Relaxed);
    let label = format!("pin-{pin_num}");

    let (screen_x, screen_y, win_w, win_h, pin_data) = match kind {
        PinKind::Color => {
            if let Some(ci) = color_info.as_ref() {
                let s = state.settings.read();
                if !s.incognito_mode {
                    state.history.add_color(
                        ci.hex.clone(),
                        ci.rgb.clone(),
                        ci.hsl.clone(),
                        ci.oklch.clone(),
                        ci.contrast_white.clone(),
                        ci.contrast_black.clone(),
                        s.history_max_mb,
                        s.history_retention_days,
                    );
                }
            }
            let (cx, cy) = capture::get_cursor_physical_pos();
            let data = PinData {
                id: label.clone(),
                kind: PinKind::Color, tack:None, corner_radius:0,
                width: 248,
                height: 156,
                rgba: Vec::new(),
                blocks: Vec::new(),
                translations: HashMap::new(),
                color_info,
            };
            (
                cx.saturating_sub(120),
                cy.saturating_sub(70),
                248u32,
                156u32,
                data,
            )
        }
        _ => {
            let frame = export_frame(&state, session_id)?;
            let (cw, ch, rgba) = if let Some(b64) = annotated_png_base64 {
                decode_image_data_url_to_rgba(&b64)?
            } else {
                capture::crop_rgba(&frame, x, y, width, height)?
            };
            let sx = frame.origin_x + x as i32;
            let sy = frame.origin_y + y as i32;
            let data = PinData {
                id: label.clone(),
                corner_radius:corner_radius.unwrap_or_default().min(cw.min(ch)/2),
                tack:crate::pin::tack::reserve(state.settings.read().paper_pins),
                kind,
                width: cw,
                height: ch,
                rgba,
                blocks: blocks.unwrap_or_default(),
                translations: translations.unwrap_or_default(),
                color_info: None,
            };
            (sx, sy, cw, ch, data)
        }
    };

    finish_export(&app, &state, session_id);

    let scale = app.monitor_from_point(screen_x as f64, screen_y as f64)
        .ok().flatten().map(|m| m.scale_factor()).unwrap_or(1.0);
    let bar = (34.0 * scale).ceil() as u32;
    let dock = 40 + bar;
    let min_width = (256.0 * scale).ceil() as u32;

    let (win_x, win_y, win_w, win_h, is_color) = match pin_data.kind {
        PinKind::Color => (
            screen_x, screen_y, (win_w as f64 * scale).round() as u32,
            (win_h as f64 * scale).round() as u32, true,
        ),
        _ => (
            screen_x.saturating_sub(24),
            screen_y.saturating_sub(dock as i32),
            (win_w+48).max(min_width),
            win_h + dock + 12 + bar,
            false,
        ),
    };

    #[cfg(windows)]
    if is_color && std::env::var("YEAHSHOT_NATIVE_COLORS").as_deref() != Ok("0") {
        if let Some(info) = pin_data.color_info.clone() {
            let (tx, rx) = tokio::sync::oneshot::channel();
            let queued = app.run_on_main_thread(move || {
                let result = crate::pin::card::create(info, win_x, win_y, true, |s| copy_text(s).is_ok());
                let _ = tx.send(result.is_ok());
            });
            if queued.is_ok() && rx.await.unwrap_or(false) {
                return Ok(label);
            }
            tracing::warn!("Native color pin unavailable, opening WebView instead");
        }
    }

    let pin_data = Arc::new(pin_data);
    if try_native_picture(&app, &pin_data, Some((screen_x, screen_y))).await {
        return Ok(label);
    }
    state.pins.write().insert(label.clone(), pin_data);

    let pin_win = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("pin.html".into()))
        .title(format!("YeahShot Pin {pin_num}"))
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(true)
        .visible(false)
        .inner_size(win_w.max(60) as f64, win_h.max(60) as f64)
        .build()
        .inspect_err(|_| { state.pins.write().remove(&label); })
        .map_err(|e| format!("Failed to build pin window: {e}"))?;

    disable_dwm_window_chrome(&pin_win);
    let _ = pin_win.set_position(PhysicalPosition::new(win_x, win_y));
    let _ = pin_win.set_size(PhysicalSize::new(win_w.max(60), win_h.max(60)));
    let _ = pin_win.show();
    let _ = pin_win.set_focus();

    Ok(label)
}

#[tauri::command]
pub fn get_pin_data(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Option<PinMetaDto> {
    state
        .pins
        .read()
        .get(window.label())
        .map(|d| d.to_dto())
}

#[tauri::command]
pub fn close_pin_window(window: tauri::WebviewWindow) -> Result<(), String> {
    window.close().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn copy_pin_image(window: tauri::WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    let pin = state
        .pins
        .read()
        .get(window.label())
        .cloned()
        .ok_or_else(|| "Pin data not found".to_string())?;
    copy_pin_pixels(&pin)
}

#[tauri::command]
pub fn send_pin_to_board(
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let pin = state
        .pins
        .read()
        .get(window.label())
        .cloned()
        .ok_or_else(|| "未找到贴图数据".to_string())?;
    let incognito = state.settings.read().incognito_mode;
    if matches!(pin.kind, PinKind::Color) {
        if let Some(ref info) = pin.color_info {
            let secondary = [info.rgb.as_str(), info.hsl.as_str(), info.oklch.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            state.board_for(incognito).push_text(
                info.hex.clone(),
                if secondary.is_empty() { None } else { Some(secondary) },
                Some("color".to_string()),
                Some("桌面色卡".to_string()),
                None,
                incognito,
            );
        } else {
            return Err("色卡信息不可用".to_string());
        }
    } else {
        if pin.rgba.is_empty() || pin.width == 0 || pin.height == 0 {
            return Err("贴图像素数据不可用".to_string());
        }
        let png = encode_rgba_to_png_bytes(&pin.rgba, pin.width, pin.height)
            .ok_or_else(|| "编码贴图 PNG 失败".to_string())?;
        state.board_for(incognito)
            .push_image(pin.width, pin.height, png, 1, false, None, incognito);
    }
    crate::board::emit_board_updated(&app, &state);
    crate::board::open_board_window(&app, true);
    Ok(())
}

#[tauri::command]
pub fn save_pin_image(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    custom_path: Option<String>,
) -> Result<String, String> {
    let pin = state
        .pins
        .read()
        .get(window.label())
        .cloned()
        .ok_or_else(|| "未找到贴图数据".to_string())?;
    if pin.rgba.is_empty() || pin.width == 0 || pin.height == 0 {
        return Err("贴图像素数据不可用".to_string());
    }
    let (incognito, img_format, img_quality, dir_str, hist_mb, hist_days) = {
        let s = state.settings.read();
        (
            s.incognito_mode,
            s.image_format.clone(),
            s.image_quality,
            s.screenshot_dir.clone(),
            s.history_max_mb,
            s.history_retention_days,
        )
    };
    let automatic = custom_path.is_none();
    let target_path = if let Some(p) = custom_path {
        PathBuf::from(p)
    } else {
        let dir = PathBuf::from(&dir_str);
        fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {e}"))?;
        let ts = Local::now().format("%Y%m%d_%H%M%S");
        let ext = default_ext_for_format(&img_format);
        dir.join(format!("YeahShot_Pin_{ts}.{ext}"))
    };
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    let final_path = write_rgba_by_settings(
        target_path,
        &pin.rgba,
        pin.width,
        pin.height,
        &img_format,
        img_quality,
        automatic,
    )?;
    let path_str = final_path.to_string_lossy().into_owned();
    if !incognito {
        state
            .history
            .add_screenshot(&pin.rgba, pin.width, pin.height, path_str.clone(), hist_mb, hist_days);
    }
    Ok(path_str)
}

#[tauri::command]
pub async fn fetch_remote_image_data_url(
    state: State<'_, AppState>,
    url: String,
    referer: Option<String>,
) -> Result<Option<String>, String> {
    let trimmed = url.trim().to_string();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Ok(None);
    }
    let proxy_url = state.settings.read().proxy_url.clone();
    let (eff_proxy, no_proxy) = crate::translate::resolve_effective_proxy(&proxy_url);
    let mut builder = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(8))
        .timeout(std::time::Duration::from_secs(16))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36");
    if !eff_proxy.is_empty() {
        if let Ok(mut p) = reqwest::Proxy::all(&eff_proxy) {
            if !no_proxy.is_empty() {
                p = p.no_proxy(reqwest::NoProxy::from_string(&no_proxy));
            }
            builder = builder.proxy(p);
        }
    }
    let client = builder.build().map_err(|e| format!("初始化网络客户端失败: {e}"))?;
    let mut req = client.get(&trimmed).header(
        reqwest::header::ACCEPT,
        "image/avif,image/webp,image/apng,image/gif,image/*,*/*;q=0.8",
    );
    if let Some(ref rf) = referer {
        if rf.starts_with("http://") || rf.starts_with("https://") {
            req = req.header(reqwest::header::REFERER, rf);
        }
    }
    let Ok(resp) = req.send().await else {
        return Ok(None);
    };
    if !resp.status().is_success() {
        return Ok(None);
    }
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !(ct.starts_with("image/") || ct == "application/octet-stream" || ct.is_empty()) {
        return Ok(None);
    }
    if resp.content_length().unwrap_or(0) > 20 * 1024 * 1024 {
        return Err("远程图片过大（超过 20MB）".to_string());
    }
    let Ok(bytes) = resp.bytes().await else {
        return Ok(None);
    };
    if bytes.is_empty() || bytes.len() > 20 * 1024 * 1024 {
        return Ok(None);
    }
    let mime = if ct.starts_with("image/") {
        ct.split(';').next().unwrap_or("image/png").trim().to_string()
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png".to_string()
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg".to_string()
    } else if bytes.starts_with(b"GIF8") {
        "image/gif".to_string()
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp".to_string()
    } else {
        return Ok(None);
    };
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(Some(format!("data:{mime};base64,{b64}")))
}

async fn try_native_picture(app: &AppHandle, pin: &Arc<PinData>, origin: Option<(i32, i32)>) -> bool {
    #[cfg(windows)]
    if matches!(pin.kind, PinKind::Image) && pin.corner_radius == 0
        && std::env::var("YEAHSHOT_NATIVE_IMAGES").as_deref() != Ok("0")
    {
        let data = Arc::clone(pin);
        let (tx, rx) = tokio::sync::oneshot::channel();
        if app.run_on_main_thread(move || {
            let created = crate::pin::picture::create(data, origin, true, |p| copy_pin_pixels(p).is_ok());
            let _ = tx.send(created.is_ok());
        }).is_ok() {
            return rx.await.unwrap_or(false);
        }
    }
    false
}

pub(crate) fn copy_pin_pixels(pin: &PinData) -> Result<(), String> {
    if pin.rgba.is_empty() {
        return Err("No image buffer on this pin".to_string());
    }
    let mut clipboard =
        Clipboard::new().map_err(|e| format!("Failed to open system clipboard: {e}"))?;
    clipboard
        .set_image(ImageData {
            width: pin.width as usize,
            height: pin.height as usize,
            bytes: Cow::Owned(pin.rgba.clone()),
        }).inspect(|_|crate::clipboard::watcher::mark_own())
        .map_err(|e| format!("Failed to copy pin image: {e}"))
}

#[tauri::command]
pub fn set_pin_click_through(window: tauri::WebviewWindow, ignore: bool) -> Result<(), String> {
    window
        .set_ignore_cursor_events(ignore)
        .map_err(|e| e.to_string())
}

fn parse_web_url(input: &str) -> Result<tauri::Url, String> {
    if input.chars().any(char::is_control)
        || !(input.starts_with("https://") || input.starts_with("http://"))
    {
        return Err("仅支持有效的 HTTP 或 HTTPS 网址".into());
    }
    let url = tauri::Url::parse(input).map_err(|e| format!("无效网址: {e}"))?;
    if !url.has_host() {
        return Err("网址缺少主机名".into());
    }
    Ok(url)
}

#[test]
fn web_urls_preserve_query_parameters() {
    let url = parse_web_url("https://example.org/?q=one&lang=zh").unwrap();
    assert_eq!(url.query(), Some("q=one&lang=zh"));
    assert!(parse_web_url("file:///test").is_err());
    assert!(parse_web_url("https://example.org/\0").is_err());
}

#[tauri::command]
pub async fn open_search_popup(app: AppHandle, url: String, title: Option<String>) -> Result<(), String> {
    let trimmed = url.trim();
    let parsed_url = parse_web_url(trimmed)?;
    let win_title = title.unwrap_or_else(|| "YeahShot 快速搜索".to_string());

    if let Some(existing) = app.get_webview_window("search-popup") {
        let _ = existing.set_title(&win_title);
        let _ = existing.navigate(parsed_url);
        let _ = existing.set_always_on_top(true);
        let _ = existing.show();
        let _ = existing.unminimize();
        let _ = existing.set_focus();
        return Ok(());
    }

    let popup = WebviewWindowBuilder::new(&app, "search-popup", WebviewUrl::External(parsed_url))
        .title(&win_title)
        .always_on_top(true)
        .resizable(true)
        .center()
        .inner_size(560.0, 700.0)
        .build()
        .map_err(|e| format!("Failed to open search popup: {e}"))?;

    sync_titlebar(&popup); let _ = popup.show();
    let _ = popup.set_focus();
    Ok(())
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    let parsed_url = parse_web_url(trimmed)?;
    #[cfg(windows)]
    {
        use windows::core::{w, HSTRING, PCWSTR};
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let url = HSTRING::from(parsed_url.as_str());
        let result = unsafe {
            ShellExecuteW(HWND::default(), w!("open"), &url, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
        };
        if result.0 as isize <= 32 {
            return Err(format!("打开浏览器失败 ({})", result.0 as isize));
        }
    }
    Ok(())
}

/// Resolves whether to invoke the configured LLM (`use_llm == true`, manual AI 精翻)
/// or use the default built-in ultra-fast translator (`use_llm == false`).
fn resolve_llm_for_request(
    settings: &AppSettings,
    use_llm: bool,
) -> Result<Option<(String, String, String)>, String> {
    if !use_llm {
        return Ok(None);
    }
    let base = settings.api_base_url.trim().to_string();
    let model = settings.api_model.trim().to_string();
    let api_key = settings.decrypted_api_key().unwrap_or_default();
    let is_local = base.contains("127.0.0.1") || base.contains("localhost");
    if settings.provider_id == "builtin_free"
        || base.is_empty()
        || model.is_empty()
        || (api_key.trim().is_empty() && !is_local)
    {
        return Err(
            "请在「翻译与视觉」中配置 AI 精翻。"
                .to_string(),
        );
    }
    Ok(Some((base, model, api_key)))
}

/// Translates a standalone text snippet (defaults to fast built-in engine; set `use_llm = true` for manual AI 精翻).
#[tauri::command]
pub async fn translate_text_snippet(
    state: State<'_, AppState>,
    text: String,
    target_lang: Option<String>,
    prompt_template_id: Option<String>,
    use_llm: Option<bool>,
) -> Result<String, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }

    let settings = state.settings.read().clone();
    let req_lang = target_lang.unwrap_or_else(|| settings.target_lang.clone());
    let prompt_id = prompt_template_id.unwrap_or_else(|| settings.prompt_template_id.clone());

    let block = ParagraphBlock {
        id: 1,
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 20.0,
        avg_line_height_px: 16.0,
        font_size_px: 14.0,
        font_weight: 400,
        line_count: 1,
        raw_text: trimmed.to_string(),
        bg_color: "#000000".to_string(),
        text_color: "#FFFFFF".to_string(),
        is_complex_bg: false,
    };

    let (resolved_name, resolved_iso) = translate::resolve_target_lang(&req_lang, &[block.clone()]);
    let llm_cfg = resolve_llm_for_request(&settings, use_llm.unwrap_or(false))?;

    let mut out = String::new();
    let cancel = CancellationToken::new();

    if let Some((base_url, model, api_key)) = llm_cfg {
        translate::stream_translate_blocks(
            &[block],
            &resolved_name,
            &base_url,
            &model,
            &api_key,
            &settings.proxy_url,
            &prompt_id,
            &settings.custom_prompt,
            cancel,
            |_, delta| out.push_str(&delta),
            |_| {},
        )
        .await?;
    } else {
        translate::translate_blocks_free(
            &[block],
            resolved_iso,
            &settings.proxy_url,
            cancel,
            |_, delta| out.push_str(&delta),
            |_| {},
        )
        .await?;
    }

    Ok(out.trim().to_string())
}

/// V2.0 Inline AI Word/Phrase Explanation (used by Big Bang & Workbench).
#[tauri::command]
pub async fn explain_text_snippet(
    state: State<'_, AppState>,
    snippet: String,
    context: Option<String>,
) -> Result<String, String> {
    let trimmed = snippet.trim();
    if trimmed.is_empty() {
        return Err("请先选中需要释义的词句".to_string());
    }

    let settings = state.settings.read().clone();
    let api_key = settings.decrypted_api_key().unwrap_or_default();
    let is_local_llm =
        settings.api_base_url.contains("127.0.0.1") || settings.api_base_url.contains("localhost");

    if settings.provider_id == "builtin_free" || (api_key.trim().is_empty() && !is_local_llm) {
        return Err("请在「翻译与视觉」中配置 AI 精翻后再试。".to_string());
    }

    translate::explain_snippet(
        trimmed,
        context.as_deref().unwrap_or(""),
        &settings.api_base_url,
        &settings.api_model,
        &api_key,
        &settings.proxy_url,
    )
    .await
}

fn can_use_vlm(settings: &AppSettings) -> Result<(String, String, String), String> {
    let base = settings.vlm_base_url.trim().to_string();
    let model = settings.vlm_model.trim().to_string();
    if base.is_empty() || model.is_empty() {
        return Err("请在「翻译与视觉」中设置视觉翻译服务。".to_string());
    }
    let key = settings.decrypted_vlm_api_key().unwrap_or_default();
    let is_local = base.contains("127.0.0.1") || base.contains("localhost");
    if key.trim().is_empty() && !is_local {
        return Err("VLM 视觉模型未配置 API Key，请在设置中填写视觉模型 Key（若与主模型同服务商则自动复用）。".to_string());
    }
    Ok((base, model, key))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrSelectionResultDto {
    pub blocks: Vec<ParagraphBlock>,
    pub elapsed_ms: u64,
    pub engine_name: String,
}

#[tauri::command]
pub async fn ocr_selection(
    state: State<'_, AppState>,
    session_id: u64,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    revision: Option<u64>,
) -> Result<OcrSelectionResultDto, String> {
    let task_run = if state.text.frame(session_id).is_some() {
        Some(state.text.begin_ocr(session_id, revision)?)
    } else {
        None
    };
    let frame = match &task_run {
        Some((frame, _, _)) => frame.clone(),
        None => export_frame(&state, session_id)?,
    };

    let ocr_start = Instant::now();
    let rect = [x, y, width, height];
    let (engine_name, blocks) = if let Some(hit) = state
        .text
        .recognized(session_id)
        .or_else(|| frame.selection_cache.cached(rect))
    {
        hit
    } else {
        tokio::task::spawn_blocking(move || ocr::recognize_frame(&frame, rect))
            .await
            .map_err(|e| format!("OCR 线程异常：{e}"))??
    };

    if let Some((_, rev, cancel)) = task_run {
        if cancel.is_cancelled() {
            return Err("任务已更新".into());
        }
        state.text.remember(session_id, rev, &engine_name, &blocks);
    }
    Ok(OcrSelectionResultDto {
        blocks,
        elapsed_ms: ocr_start.elapsed().as_millis() as u64,
        engine_name,
    })
}

fn retry_blocks(blocks:&[ParagraphBlock],completed:Option<&HashMap<String,String>>)
 ->(Vec<ParagraphBlock>,Vec<usize>,HashMap<usize,String>){
    // Providers require consecutive one-based labels, even for a sparse retry.
    let mut collected_translations = HashMap::<usize, String>::new();
    let mut pending = Vec::new();
    let mut source_ids = Vec::new();
    for b in blocks {
        if let Some(text)=completed.and_then(|m|m.get(&b.id.to_string())).filter(|v|!v.trim().is_empty()) {
            collected_translations.insert(b.id,text.clone());
        } else {
            source_ids.push(b.id);
            let mut item = b.clone();
            item.id = source_ids.len();
            pending.push(item);
        }
    }

    (pending,source_ids,collected_translations)
}

#[test]
fn partial_retry_uses_dense_provider_ids_and_preserves_completed_blocks(){
    let blocks:Vec<_>=(1..=4).map(|id|ParagraphBlock{id,x:0.,y:0.,width:20.,height:15.,
        font_size_px:12.,font_weight:400,avg_line_height_px:14.,line_count:1,
        raw_text:format!("source {id}"),bg_color:String::new(),text_color:String::new(),is_complex_bg:false}).collect();
    let completed=HashMap::from([("1".into(),"first".into()),("3".into(),"third".into()),("4".into()," ".into())]);
    let (pending,ids,kept)=retry_blocks(&blocks,Some(&completed));
    assert_eq!(ids,vec![2,4]);
    assert_eq!(pending[0].id,1);
    assert_eq!(pending[1].id,2);
    assert_eq!(pending[1].raw_text,"source 4");
    assert_eq!(kept[&3],"third");
    assert_eq!(kept.len(),2);
}

#[tauri::command]
pub async fn translate_selection(
    state: State<'_, AppState>,
    session_id: u64,
    revision: u64,
    rect: Option<PhysicalRect>,
    completed: Option<HashMap<String, String>>,
    target_lang: Option<String>,
    use_vlm: Option<bool>,
    use_llm: Option<bool>,
    prompt_template_id: Option<String>,
    on_event: Channel<TranslateEvent>,
) -> Result<(), String> {
    let (frame, cancel, x, y, width, height) = if let Some(r) = rect {
        let frame = export_frame(&state, session_id)?;
        let cancel = CancellationToken::new();
        if let Some(prev) = state.active_cancel.write().replace(cancel.clone()) {
            prev.cancel();
        }
        state.text.remember_area(
            frame.origin_x + r.x as i32,
            frame.origin_y + r.y as i32,
            r.width,
            r.height,
        );
        (frame, cancel, r.x, r.y, r.width, r.height)
    } else {
        let (frame, cancel) = state.text.translate(session_id, revision)?;
        let (w, h) = (frame.width, frame.height);
        (frame, cancel, 0, 0, w, h)
    };

    let settings = state.settings.read().clone();
    let req_lang = target_lang.unwrap_or_else(|| settings.target_lang.clone());
    let prompt_id = prompt_template_id.unwrap_or_else(|| settings.prompt_template_id.clone());
    let force_vlm = use_vlm.unwrap_or(false);
    let force_llm = use_llm.unwrap_or(false);

    let total_start = Instant::now();
    let _ = on_event.send(TranslateEvent::OcrStarted);

    // Helper closure for VLM visual direct-translate path
    let run_vlm_path = |(cw, ch, vlm_rgba): (u32, u32, Vec<u8>), existing_raw: String| {
        let settings = settings.clone();
        let req_lang = req_lang.clone();
        let prompt_id = prompt_id.clone();
        let cancel = cancel.clone();
        let on_event = on_event.clone();
        let history = state.history.clone();
        let text_tasks = &state.text;

        async move {
            let (vlm_base, vlm_model, vlm_key) = match can_use_vlm(&settings) {
                Ok(v) => v,
                Err(e) => {
                    let _ = on_event.send(TranslateEvent::Error { message: e });
                    return Ok(());
                }
            };

            let target_hint = translate::resolve_target_lang_name(&req_lang);
            let display_lang = match req_lang.as_str() {
                "zh" => "简体中文".to_string(),
                "en" => "English".to_string(),
                "ja" => "日本語".to_string(),
                "ko" => "한국어".to_string(),
                _ => "智能双语".to_string(),
            };
            let vlm_label = format!("VLM · {vlm_model}");

            let block = ParagraphBlock {
                id: 1,
                x: 4.0,
                y: 4.0,
                width: (cw.saturating_sub(8)).max(24) as f32,
                height: (ch.saturating_sub(8)).max(24) as f32,
                avg_line_height_px: ((ch as f32) * 0.12).clamp(14.0, 26.0),
                font_size_px: ((ch as f32) * 0.09).clamp(12.0, 22.0),
                font_weight: 400,
                line_count: 2,
                raw_text: existing_raw.clone(),
                bg_color: "#0F172A".to_string(),
                text_color: "#F8FAFC".to_string(),
                is_complex_bg: true,
            };

            let _ = on_event.send(TranslateEvent::OcrCompleted {
                blocks: vec![block.clone()],
                elapsed_ms: total_start.elapsed().as_millis() as u64,
                engine_name: "VLM-Vision".to_string(),
                detected_target_lang: display_lang.clone(),
                provider_label: vlm_label.clone(),
            });

            let mut full_translated = String::new();
            let res = translate::stream_vlm_translate_image(
                &vlm_rgba,
                cw,
                ch,
                settings.vlm_max_edge_px,
                &target_hint,
                &vlm_base,
                &vlm_model,
                &vlm_key,
                &settings.proxy_url,
                &prompt_id,
                &settings.custom_prompt,
                cancel.clone(),
                |delta| {
                    full_translated.push_str(&delta);
                    let _ = on_event.send(TranslateEvent::BlockDelta { block_id: 1, delta });
                },
            )
            .await;

            if cancel.is_cancelled() {
                return Ok(());
            }

            let _ = on_event.send(TranslateEvent::BlockDone { block_id: 1 });
            match res {
                Ok(()) => {
                    let trimmed = full_translated.trim().to_string();
                    if !trimmed.is_empty() {
                        let mut map = HashMap::new();
                        map.insert(1usize, trimmed.clone());
                        text_tasks.record_translation_done(
                            session_id,
                            revision,
                            vec![block.clone()],
                            map,
                            true,
                        );
                    }
                    if !settings.incognito_mode && !trimmed.is_empty() {
                        let history_src = if block.raw_text.is_empty() {
                            "[视觉翻译]".to_string()
                        } else {
                            block.raw_text.clone()
                        };
                        history.add_translation(
                            history_src,
                            trimmed,
                            display_lang,
                            vlm_label.clone(),
                            Some((&vlm_rgba, cw, ch)),
                            settings.history_max_mb,
                            settings.history_retention_days,
                        );
                    }
                    let _ = on_event.send(TranslateEvent::Finished {
                        total_ms: total_start.elapsed().as_millis() as u64,
                        provider_label: vlm_label,
                    });
                }
                Err(msg) => {
                    if settings.incognito_mode {
                        diagnostics::append_log("ERROR", "VLM translate failed (incognito mode; details omitted)");
                    } else {
                        diagnostics::append_log("ERROR", &format!("VLM translate failed: {msg}"));
                    }
                    let _ = on_event.send(TranslateEvent::Error { message: msg });
                }
            }
            Ok::<(), String>(())
        }
    };

    if force_vlm {
        let crop = capture::crop_rgba(&frame, x, y, width, height)?;
        drop(frame);
        return run_vlm_path(crop, String::new()).await;
    }

    let llm_cfg = match resolve_llm_for_request(&settings, force_llm) {
        Ok(v) => v,
        Err(msg) => {
            let _ = on_event.send(TranslateEvent::Error { message: msg });
            return Ok(());
        }
    };

    let provider_label = match &llm_cfg {
        Some((_, model, _)) => format!("AI 精翻 · {model}"),
        None => "内置极速翻译".to_string(),
    };

    let ocr_start = Instant::now();
    // Only history and VLM need actual pixels on a cache hit.
    let rect = [x, y, width, height];
    let hit = state.text.recognized(session_id).or_else(||frame.selection_cache.cached(rect));
    let (engine_name, blocks, history_crop) = if let Some((engine, blocks)) = hit {
        let pixels=(!settings.incognito_mode).then(||capture::crop_rgba(&frame,x,y,width,height)).transpose()?;
        drop(frame);
        (engine, blocks, pixels)
    } else {
        let (ocr_res, frame) = tokio::task::spawn_blocking(move || {
            let result = ocr::recognize_frame(&frame, rect);
            (result, frame)
        })
        .await
        .map_err(|e| format!("OCR 线程异常：{e}"))?;

        if cancel.is_cancelled() {
            return Ok(());
        }

        // Materialize a packed selection only for history or visual fallback.
        // Consume the frame here so it cannot stay alive during network I/O.
        let crop = move || {
            let pixels = capture::crop_rgba(&frame, x, y, width, height);
            drop(frame);
            pixels
        };
        let (engine_name, blocks) = match ocr_res {
            Ok(res) => res,
            Err(msg) => {
                if settings.vlm_enabled && can_use_vlm(&settings).is_ok() {
                    if settings.incognito_mode {
                        diagnostics::append_log("WARN", "OCR failed, auto-falling back to VLM (incognito)");
                    } else {
                        diagnostics::append_log("WARN", &format!("OCR failed, auto-falling back to VLM: {msg}"));
                    }
                    return run_vlm_path(crop()?, String::new()).await;
                }
                let _ = on_event.send(TranslateEvent::Error { message: msg });
                return Ok(());
            }
        };

        if blocks.is_empty() {
            // Auto-fallback to VLM when OCR sees nothing (e.g. stylized art text / vertical manga / formulas)
            if settings.vlm_enabled && can_use_vlm(&settings).is_ok() {
                diagnostics::append_log("INFO", "Local OCR found 0 blocks; auto-upgrading to VLM fallback.");
                return run_vlm_path(crop()?, String::new()).await;
            }
            let _ = on_event.send(TranslateEvent::Error {
                message: "选区内未识别到可翻译文字（若为艺术字/漫画/公式，可点击「视觉重译」使用 VLM）".to_string(),
            });
            return Ok(());
        }
        (engine_name, blocks, (!settings.incognito_mode).then(crop).transpose()?)
    };
    if cancel.is_cancelled() {
        return Ok(());
    }

    let ocr_elapsed_ms = ocr_start.elapsed().as_millis() as u64;
    state.text.remember(session_id, revision, &engine_name, &blocks);
    let (resolved_lang_name, resolved_iso_code) = translate::resolve_target_lang(&req_lang, &blocks);
    let _ = on_event.send(TranslateEvent::OcrCompleted {
        blocks: blocks.clone(),
        elapsed_ms: ocr_elapsed_ms,
        engine_name,
        detected_target_lang: resolved_lang_name.clone(),
        provider_label: provider_label.clone(),
    });

    let (pending,source_ids,mut collected_translations)=retry_blocks(&blocks,completed.as_ref());
    if pending.is_empty() {
        return Err("没有需要重试的段落".into())
    }


    let stream_res = if let Some((base_url, model, api_key)) = llm_cfg {
        translate::stream_translate_blocks(
            &pending,
            &resolved_lang_name,
            &base_url,
            &model,
            &api_key,
            &settings.proxy_url,
            &prompt_id,
            &settings.custom_prompt,
            cancel.clone(),
            |index, delta| {
                let Some(&block_id)=source_ids.get(index.wrapping_sub(1)) else {return};
                collected_translations
                    .entry(block_id)
                    .or_default()
                    .push_str(&delta);
                let _ = on_event.send(TranslateEvent::BlockDelta { block_id, delta });
            },
            |index| {
                let Some(&block_id)=source_ids.get(index.wrapping_sub(1)) else {return};
                let _ = on_event.send(TranslateEvent::BlockDone { block_id });
            },
        )
        .await
    } else {
        translate::translate_blocks_free(
            &pending,
            resolved_iso_code,
            &settings.proxy_url,
            cancel.clone(),
            |index, delta| {
                let Some(&block_id)=source_ids.get(index.wrapping_sub(1)) else {return};
                collected_translations
                    .entry(block_id)
                    .or_default()
                    .push_str(&delta);
                let _ = on_event.send(TranslateEvent::BlockDelta { block_id, delta });
            },
            |index| {
                let Some(&block_id)=source_ids.get(index.wrapping_sub(1)) else {return};
                let _ = on_event.send(TranslateEvent::BlockDone { block_id });
            },
        )
        .await
    };

    if cancel.is_cancelled() {
        return Ok(());
    }

    match stream_res {
        Ok(()) => {
            if !blocks.iter().all(|b| collected_translations.get(&b.id).is_some_and(|txt| !txt.trim().is_empty())) {
                let _=on_event.send(TranslateEvent::Error{message:"部分内容未翻译，请重试".into()});
                return Ok(());
            }
            if let Some((cw, ch, cropped_rgba)) = history_crop {
                let src_full = blocks
                    .iter()
                    .map(|b| b.raw_text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let dst_full = blocks
                    .iter()
                    .map(|b| {
                        collected_translations
                            .get(&b.id)
                            .map(|s| s.trim())
                            .unwrap_or("")
                    })
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                state.history.add_translation(
                    src_full,
                    dst_full,
                    resolved_lang_name,
                    provider_label.clone(),
                    Some((&cropped_rgba, cw, ch)),
                    settings.history_max_mb,
                    settings.history_retention_days,
                );
            }

            if blocks.iter().all(|b| {
                collected_translations
                    .get(&b.id)
                    .is_some_and(|s| !s.trim().is_empty())
            }) {
                state.text.record_translation_done(
                    session_id,
                    revision,
                    blocks.clone(),
                    collected_translations.clone(),
                    false,
                );
            }

            let total_ms = total_start.elapsed().as_millis() as u64;
            diagnostics::append_log(
                "INFO",
                &format!(
                    "Translate finished (provider={}, blocks={}, ocr={}ms, total={}ms)",
                    provider_label,
                    blocks.len(),
                    ocr_elapsed_ms,
                    total_ms
                ),
            );
            let _ = on_event.send(TranslateEvent::Finished {
                total_ms,
                provider_label,
            });
        }
        Err(msg) => {
            if settings.incognito_mode {
                diagnostics::append_log("ERROR", "Translate failed (incognito mode; details omitted)");
            } else {
                diagnostics::append_log("ERROR", &format!("Translate failed: {msg}"));
            }
            let _ = on_event.send(TranslateEvent::Error { message: msg });
        }
    }

    Ok(())
}

/// V2.0 Multi-entry: reads current system clipboard (prefers image, then text).
#[tauri::command]
pub fn read_clipboard_content() -> Result<ClipboardSnapshotDto, String> {
    let mut clipboard =
        Clipboard::new().map_err(|e| format!("无法访问系统剪贴板: {e}"))?;

    if let Ok(img) = clipboard.get_image() {
        let w = img.width as u32;
        let h = img.height as u32;
        if w > 0 && h > 0 {
            let data_url =
                translate::encode_rgba_to_jpeg_data_url(&img.bytes, w, h, 1600)?;
            return Ok(ClipboardSnapshotDto {
                kind: "image".to_string(),
                text: String::new(),
                image_data_url: data_url,
                width: w,
                height: h,
            });
        }
    }

    if let Ok(txt) = clipboard.get_text() {
        let trimmed = txt.trim().to_string();
        if !trimmed.is_empty() {
            return Ok(ClipboardSnapshotDto {
                kind: "text".to_string(),
                text: trimmed,
                image_data_url: String::new(),
                width: 0,
                height: 0,
            });
        }
    }

    Ok(ClipboardSnapshotDto {
        kind: "empty".to_string(),
        text: String::new(),
        image_data_url: String::new(),
        width: 0,
        height: 0,
    })
}

/// V2.0 Multi-entry: translate pure text from Workbench or clipboard text.
#[tauri::command]
pub async fn translate_plain_text(
    state: State<'_, AppState>,
    text: String,
    target_lang: Option<String>,
    prompt_template_id: Option<String>,
    use_llm: Option<bool>,
) -> Result<WorkbenchTranslateResult, String> {
    let start = Instant::now();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("请输入或粘贴需要翻译的文本".to_string());
    }

    let settings = state.settings.read().clone();
    let req_lang = target_lang.unwrap_or_else(|| settings.target_lang.clone());
    let prompt_id = prompt_template_id.unwrap_or_else(|| settings.prompt_template_id.clone());

    let paragraphs: Vec<String> = trimmed
        .split("\n\n")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let blocks: Vec<ParagraphBlock> = paragraphs
        .into_iter()
        .enumerate()
        .map(|(idx, p)| ParagraphBlock {
            id: idx + 1,
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 40.0,
            avg_line_height_px: 16.0,
            font_size_px: 14.0,
            font_weight: 400,
            line_count: p.lines().count().max(1),
            raw_text: p,
            bg_color: "#0F172A".to_string(),
            text_color: "#F8FAFC".to_string(),
            is_complex_bg: false,
        })
        .collect();

    let (resolved_name, resolved_iso) = translate::resolve_target_lang(&req_lang, &blocks);
    let llm_cfg = resolve_llm_for_request(&settings, use_llm.unwrap_or(false))?;
    let engine_label = match &llm_cfg {
        Some((_, model, _)) => format!("AI 精翻 · {model}"),
        None => "内置极速翻译".to_string(),
    };

    let mut translations: HashMap<usize, String> = HashMap::new();
    let cancel = CancellationToken::new();

    if let Some((base_url, model, api_key)) = llm_cfg {
        translate::stream_translate_blocks(
            &blocks,
            &resolved_name,
            &base_url,
            &model,
            &api_key,
            &settings.proxy_url,
            &prompt_id,
            &settings.custom_prompt,
            cancel,
            |id, d| {
                translations.entry(id).or_default().push_str(&d);
            },
            |_| {},
        )
        .await?;
    } else {
        translate::translate_blocks_free(
            &blocks,
            resolved_iso,
            &settings.proxy_url,
            cancel,
            |id, d| {
                translations.entry(id).or_default().push_str(&d);
            },
            |_| {},
        )
        .await?;
    }

    let translated_text = blocks
        .iter()
        .map(|b| translations.get(&b.id).map(|s| s.trim()).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n\n");

    if !settings.incognito_mode {
        state.history.add_translation(
            trimmed.to_string(),
            translated_text.clone(),
            resolved_name.clone(),
            engine_label.clone(),
            None,
            settings.history_max_mb,
            settings.history_retention_days,
        );
    }

    Ok(WorkbenchTranslateResult {
        source_text: trimmed.to_string(),
        translated_text,
        target_lang: resolved_name,
        engine_label,
        elapsed_ms: start.elapsed().as_millis() as u64,
        blocks,
        translations,
    })
}

async fn run_rgba_workbench_translate(
    state: &State<'_, AppState>,
    cw: u32,
    ch: u32,
    rgba: Vec<u8>,
    target_lang: Option<String>,
    use_vlm: Option<bool>,
    use_llm: Option<bool>,
    prompt_template_id: Option<String>,
) -> Result<WorkbenchTranslateResult, String> {
    let start = Instant::now();
    let settings = state.settings.read().clone();
    let req_lang = target_lang.unwrap_or_else(|| settings.target_lang.clone());
    let prompt_id = prompt_template_id.unwrap_or_else(|| settings.prompt_template_id.clone());
    let force_vlm = use_vlm.unwrap_or(false);

    if force_vlm {
        let (vlm_base, vlm_model, vlm_key) = can_use_vlm(&settings)?;
        let target_hint = translate::resolve_target_lang_name(&req_lang);
        let mut translated = String::new();
        translate::stream_vlm_translate_image(
            &rgba,
            cw,
            ch,
            settings.vlm_max_edge_px,
            &target_hint,
            &vlm_base,
            &vlm_model,
            &vlm_key,
            &settings.proxy_url,
            &prompt_id,
            &settings.custom_prompt,
            CancellationToken::new(),
            |d| translated.push_str(&d),
        )
        .await?;

        let engine_label = format!("VLM · {vlm_model}");
        let translated_clean = translated.trim().to_string();
        let display_lang = if req_lang == "auto" {
            "智能双语".to_string()
        } else {
            req_lang
        };
        if !settings.incognito_mode {
            state.history.add_translation(
                "[图片 VLM 视觉直译]".to_string(),
                translated_clean.clone(),
                display_lang.clone(),
                engine_label.clone(),
                Some((&rgba, cw, ch)),
                settings.history_max_mb,
                settings.history_retention_days,
            );
        }
        let mut translations = HashMap::new();
        translations.insert(1, translated_clean.clone());
        return Ok(WorkbenchTranslateResult {
            source_text: "[图片 VLM 视觉直译]".to_string(),
            translated_text: translated_clean,
            target_lang: display_lang,
            engine_label,
            elapsed_ms: start.elapsed().as_millis() as u64,
            blocks: vec![ParagraphBlock {
                id: 1,
                x: 0.0,
                y: 0.0,
                width: cw as f32,
                height: ch as f32,
                avg_line_height_px: 18.0,
                font_size_px: 15.0,
                font_weight: 400,
                line_count: 1,
                raw_text: "[图片 VLM 视觉直译]".to_string(),
                bg_color: "#0F172A".to_string(),
                text_color: "#F8FAFC".to_string(),
                is_complex_bg: true,
            }],
            translations,
        });
    }

    let (rgba, blocks) = tokio::task::spawn_blocking(move || {
        let ocr_out = ocr::recognize_rgba(&rgba, cw, ch)?;
        let blocks = layout::build_paragraph_blocks(ocr_out.lines, &rgba, cw, ch);
        Ok::<_, String>((rgba, blocks))
    })
    .await
    .map_err(|e| format!("OCR 线程异常：{e}"))??;

    if blocks.is_empty() {
        return Err("图片中未识别到有效文字，可勾选「VLM 视觉模型」重试。".to_string());
    }

    let (resolved_name, resolved_iso) = translate::resolve_target_lang(&req_lang, &blocks);
    let llm_cfg = resolve_llm_for_request(&settings, use_llm.unwrap_or(false))?;
    let engine_label = match &llm_cfg {
        Some((_, model, _)) => format!("AI 精翻 · {model}"),
        None => "内置极速翻译".to_string(),
    };

    let mut translations: HashMap<usize, String> = HashMap::new();
    let cancel = CancellationToken::new();

    if let Some((base_url, model, api_key)) = llm_cfg {
        translate::stream_translate_blocks(
            &blocks,
            &resolved_name,
            &base_url,
            &model,
            &api_key,
            &settings.proxy_url,
            &prompt_id,
            &settings.custom_prompt,
            cancel,
            |id, d| {
                translations.entry(id).or_default().push_str(&d);
            },
            |_| {},
        )
        .await?;
    } else {
        translate::translate_blocks_free(
            &blocks,
            resolved_iso,
            &settings.proxy_url,
            cancel,
            |id, d| {
                translations.entry(id).or_default().push_str(&d);
            },
            |_| {},
        )
        .await?;
    }

    let source_text = blocks
        .iter()
        .map(|b| b.raw_text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let translated_text = blocks
        .iter()
        .map(|b| translations.get(&b.id).map(|s| s.trim()).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");

    if !settings.incognito_mode {
        state.history.add_translation(
            source_text.clone(),
            translated_text.clone(),
            resolved_name.clone(),
            engine_label.clone(),
            Some((&rgba, cw, ch)),
            settings.history_max_mb,
            settings.history_retention_days,
        );
    }

    Ok(WorkbenchTranslateResult {
        source_text,
        translated_text,
        target_lang: resolved_name,
        engine_label,
        elapsed_ms: start.elapsed().as_millis() as u64,
        blocks,
        translations,
    })
}

/// V2.0 Multi-entry: translate local image file selected via dialog or path.
#[tauri::command]
pub async fn translate_image_file(
    state: State<'_, AppState>,
    path: String,
    target_lang: Option<String>,
    use_vlm: Option<bool>,
    use_llm: Option<bool>,
    prompt_template_id: Option<String>,
) -> Result<WorkbenchTranslateResult, String> {
    let bytes = fs::read(&path).map_err(|e| format!("读取本地图片失败：{e}"))?;
    let dyn_img = image::load_from_memory(&bytes).map_err(|e| format!("解析图片格式失败：{e}"))?;
    let rgba = dyn_img.to_rgba8();
    let (cw, ch) = (rgba.width(), rgba.height());
    run_rgba_workbench_translate(
        &state,
        cw,
        ch,
        rgba.into_raw(),
        target_lang,
        use_vlm,
        use_llm,
        prompt_template_id,
    )
    .await
}

/// V2.0 Multi-entry: translate dragged/pasted image data URL.
#[tauri::command]
pub async fn translate_image_base64(
    state: State<'_, AppState>,
    data_url: String,
    target_lang: Option<String>,
    use_vlm: Option<bool>,
    use_llm: Option<bool>,
    prompt_template_id: Option<String>,
) -> Result<WorkbenchTranslateResult, String> {
    let (cw, ch, rgba) = decode_image_data_url_to_rgba(&data_url)?;
    run_rgba_workbench_translate(&state, cw, ch, rgba, target_lang, use_vlm, use_llm, prompt_template_id)
        .await
}

#[tauri::command]
pub async fn test_api_connection(
    state: State<'_, AppState>,
    base_url: String,
    model: String,
    api_key_override: Option<String>,
    proxy_url: String,
) -> Result<ApiTestResult, String> {
    let key = match api_key_override {
        Some(k) if !k.trim().is_empty() => k,
        _ => state
            .settings
            .read()
            .decrypted_api_key()
            .unwrap_or_default(),
    };
    Ok(translate::test_connection(&base_url, &model, &key, &proxy_url).await)
}

#[tauri::command]
pub async fn test_vlm_connection(
    state: State<'_, AppState>,
    base_url: String,
    model: String,
    api_key_override: Option<String>,
    proxy_url: String,
) -> Result<ApiTestResult, String> {
    let key = match api_key_override {
        Some(k) if !k.trim().is_empty() => k,
        _ => state
            .settings
            .read()
            .decrypted_vlm_api_key()
            .unwrap_or_default(),
    };
    Ok(translate::test_connection(&base_url, &model, &key, &proxy_url).await)
}

#[tauri::command]
pub fn copy_text(text: String) -> Result<(), String> {
    let mut clipboard =
        Clipboard::new().map_err(|e| format!("Failed to open system clipboard: {e}"))?;
    clipboard
        .set_text(text).inspect(|_|crate::clipboard::watcher::mark_own())
        .map_err(|e| format!("Failed to copy text to clipboard: {e}"))
}

#[tauri::command]
pub fn record_color_history(
    state: State<'_, AppState>,
    hex: String,
    rgb: String,
    hsl: String,
    oklch: String,
    contrast_white: String,
    contrast_black: String,
) {
    let s = state.settings.read();
    if !s.incognito_mode {
        state.history.add_color(
            hex,
            rgb,
            hsl,
            oklch,
            contrast_white,
            contrast_black,
            s.history_max_mb,
            s.history_retention_days,
        );
    }
}

#[tauri::command]
pub async fn query_history(
    state: State<'_, AppState>,
    kind: Option<HistoryKind>,
    search: Option<String>,
    favorites_only: Option<bool>,
    limit: Option<usize>,
    after: Option<String>,
) -> Result<HistoryQueryResult, String> {
    let history = state.history.clone();
    tokio::task::spawn_blocking(move || {
        let pending = history.pending();
        let (items, stats) = history.query_page(
            kind,
            search.as_deref().unwrap_or(""),
            favorites_only.unwrap_or(false),
            limit.unwrap_or(200),
            after.as_deref(),
        );
        HistoryQueryResult { items, stats, pending }
    }).await.map_err(|_| "读取历史失败".to_string())
}

#[tauri::command]
pub async fn toggle_history_favorite(state: State<'_, AppState>, id: String) -> Result<Option<bool>, String> {
    let history = state.history.clone();
    tokio::task::spawn_blocking(move || history.toggle_favorite(&id))
        .await.map_err(|_| "更新收藏失败".to_string())
}

#[tauri::command]
pub async fn delete_history_item(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    let history = state.history.clone();
    tokio::task::spawn_blocking(move || history.delete_item(&id))
        .await.map_err(|_| "删除记录失败".to_string())
}

#[tauri::command]
pub async fn clear_history(state: State<'_, AppState>, keep_favorites: bool) -> Result<bool, String> {
    let history = state.history.clone();
    tokio::task::spawn_blocking(move || history.clear(keep_favorites))
        .await.map_err(|_| "清空历史失败".to_string())
}

#[tauri::command]
pub async fn copy_history_thumbnail(state: State<'_, AppState>, id: String) -> Result<(), String> {
    // For animated GIF history items, copy via Windows CF_HDROP so WeChat/Feishu/QQ paste plays animation!
    if let Some(gif_path) = state.history.resolve_gif_path(&id) {
        return gif_rec::copy_file_to_clipboard(&gif_path);
    }
    let bytes = state
        .history
        .read_full_image_bytes(&id)
        .ok_or_else(|| "原图不可用，请检查文件是否已移动或删除".to_string())?;
    let dyn_img = image::load_from_memory(&bytes).map_err(|e| format!("解码图片失败: {e}"))?;
    let rgba = dyn_img.into_rgba8();
    let mut clipboard =
        Clipboard::new().map_err(|e| format!("Failed to open system clipboard: {e}"))?;
    clipboard
        .set_image(ImageData {
            width: rgba.width() as usize,
            height: rgba.height() as usize,
            bytes: Cow::Owned(rgba.into_raw()),
        }).inspect(|_|crate::clipboard::watcher::mark_own())
        .map_err(|e| format!("复制图片失败: {e}"))
}

#[tauri::command]
pub async fn save_history_original(
    state: State<'_, AppState>,
    id: String,
    custom_path: Option<String>,
) -> Result<String, String> {
    let bytes = state
        .history
        .read_full_image_bytes(&id)
        .ok_or_else(|| "未找到该记录的原图".to_string())?;

    let automatic = custom_path.as_deref().is_none_or(|p| std::path::Path::new(p).extension().is_none());
    let gif = bytes.starts_with(b"GIF8");
    let custom_path = custom_path.map(|name| {
        let mut path = PathBuf::from(name);
        if path.extension().is_none() {
            path.set_extension(if gif { "gif" } else { "png" });
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        if gif && ext != "gif" {
            return Err("请选择 GIF 格式");
        }
        if !gif && !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
            return Err("请选择 PNG、JPEG 或 WebP 格式");
        }
        Ok(path)
    }).transpose()?;

    // Preserve animated GIF verbatim instead of flattening to a single frame
    if gif {
        let dir_str = state.settings.read().screenshot_dir.clone();
        let target_path = if let Some(p) = custom_path {
            p
        } else {
            let dir = PathBuf::from(dir_str);
            fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {e}"))?;
            let ts = Local::now().format("%Y%m%d_%H%M%S");
            dir.join(format!("YeahShot_GIF_{ts}.gif"))
        };
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
        }
        let target_path = write_export_bytes(target_path, automatic, &bytes)?;
        return Ok(target_path.to_string_lossy().into_owned());
    }

    let dyn_img = image::load_from_memory(&bytes).map_err(|e| format!("解码图片失败: {e}"))?;
    let rgba = dyn_img.into_rgba8();
    drop(bytes);


    let (img_format, img_quality, dir_str) = {
        let s = state.settings.read();
        (
            s.image_format.clone(),
            s.image_quality,
            s.screenshot_dir.clone(),
        )
    };
    let target_path = if let Some(p) = custom_path {
        p
    } else {
        let dir = PathBuf::from(dir_str);
        fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {e}"))?;
        let ts = Local::now().format("%Y%m%d_%H%M%S");
        let ext = crate::board::board_image_ext(&img_format, rgba.as_raw());
        dir.join(format!("YeahShot_hist_{ts}.{ext}"))
    };
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    let target_path = write_rgba_by_settings(
        target_path,
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
        &img_format,
        img_quality,
        automatic,
    )?;
    Ok(target_path.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn save_model_profile(
    state: State<'_, AppState>,
    name: String,
    api_key_plain: Option<String>,
) -> Result<SettingsDto, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("预设名称不能为空".to_string());
    }
    let mut settings_lock = state.settings.write();
    let mut guard = settings_lock.clone();
    let encrypted_key = if let Some(k) = api_key_plain {
        if !k.trim().is_empty() {
            crate::security::encrypt_secret(k.trim())?
        } else {
            guard.api_key_encrypted.clone()
        }
    } else {
        guard.api_key_encrypted.clone()
    };

    let id = format!("prof-{}", Utc::now().timestamp_millis());
    let profile = ModelProfile {
        id: id.clone(),
        name: trimmed.to_string(),
        provider_id: guard.provider_id.clone(),
        api_base_url: guard.api_base_url.clone(),
        api_model: guard.api_model.clone(),
        api_key_encrypted: encrypted_key,
    };
    guard.model_profiles.push(profile);
    guard.active_profile_id = id;
    storage::save_settings(&guard)?;
    *settings_lock = guard;
    Ok(settings_lock.to_dto())
}

#[tauri::command]
pub fn activate_model_profile(
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<SettingsDto, String> {
    let mut settings_lock = state.settings.write();
    let mut guard = settings_lock.clone();
    let found = guard
        .model_profiles
        .iter()
        .find(|p| p.id == profile_id)
        .cloned()
        .ok_or_else(|| "未找到指定的模型预设".to_string())?;
    guard.active_profile_id = found.id;
    guard.provider_id = found.provider_id;
    guard.api_base_url = found.api_base_url;
    guard.api_model = found.api_model;
    guard.api_key_encrypted = found.api_key_encrypted;
    storage::save_settings(&guard)?;
    *settings_lock = guard;
    Ok(settings_lock.to_dto())
}

#[tauri::command]
pub fn delete_model_profile(
    state: State<'_, AppState>,
    profile_id: String,
) -> Result<SettingsDto, String> {
    let mut settings_lock = state.settings.write();
    let mut guard = settings_lock.clone();
    guard.model_profiles.retain(|p| p.id != profile_id);
    if guard.active_profile_id == profile_id {
        guard.active_profile_id.clear();
    }
    storage::save_settings(&guard)?;
    *settings_lock = guard;
    Ok(settings_lock.to_dto())
}

#[tauri::command]
pub fn report_runtime_glass(state: State<'_, AppState>, tier: String, fps: f32) {
    *state.runtime_glass_tier.write() = tier;
    *state.runtime_fps.write() = fps;
}

#[tauri::command]
pub fn get_runtime_glass_status(state: State<'_, AppState>) -> RuntimeGlassStatus {
    let s = state.settings.read();
    RuntimeGlassStatus {
        active_tier: state.runtime_glass_tier.read().clone(),
        configured_tier: s.glass_tier.clone(),
        adaptive_enabled: s.adaptive_glass,
        last_fps: *state.runtime_fps.read(),
    }
}

#[tauri::command]
pub fn export_diagnostics(state: State<'_, AppState>) -> Result<String, String> {
    let s = state.settings.read().clone();
    let warnings = state.hotkey_warnings.read().clone();
    diagnostics::export_diagnostic_report(&s, &warnings)
}

#[tauri::command]
pub fn open_logs_folder() -> Result<String, String> {
    let dir = diagnostics::logs_dir();
    let dir_str = dir.to_string_lossy().into_owned();
    #[cfg(windows)]
    {
        std::process::Command::new("explorer")
            .arg(&dir_str)
            .spawn()
            .map_err(|e| format!("打开日志目录失败: {e}"))?;
    }
    Ok(dir_str)
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> SettingsDto {
    state.settings.read().to_dto()
}

#[tauri::command]
pub fn get_hotkey_warnings(state: State<'_, AppState>) -> Vec<String> {
    state.hotkey_warnings.read().clone()
}

#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    payload: UpdateSettingsPayload,
) -> Result<(SettingsDto, Vec<String>), String> {
    let (previous, updated_settings) = {
        let mut settings_lock = state.settings.write();
        let mut updated = settings_lock.clone();
        updated.apply_update(payload)?;
        storage::save_settings(&updated)?;
        (std::mem::replace(&mut *settings_lock, updated.clone()), updated)
    };

    let current = &updated_settings;
    if previous.proxy_url != current.proxy_url {
        translate::clear_http_client();
    }
    if previous.ocr_tier != current.ocr_tier {
        ocr::set_active_tier(ocr::OcrTier::from_str_lossy(&current.ocr_tier));
    }
    if previous.glass_tier != current.glass_tier || previous.adaptive_glass != current.adaptive_glass {
        *state.runtime_glass_tier.write() = current.glass_tier.clone();
    }
    if previous.history_max_mb != current.history_max_mb
        || previous.history_retention_days != current.history_retention_days
    {
        state.history.prune(current.history_max_mb, current.history_retention_days);
    }
    if previous.autostart != current.autostart {
        let manager = app.autolaunch();
        let _ = if current.autostart { manager.enable() } else { manager.disable() };
    }
    if previous.clipboard_limit != current.clipboard_limit || previous.clipboard_mb != current.clipboard_mb {
        let _ = crate::clipboard::store::change("prune", "", current.clipboard_limit, current.clipboard_mb);
    }
    if previous.incognito_mode != current.incognito_mode {
        state.switch_board_mode(&app);
        if let Some(tray) = app.tray_by_id("main-tray") {
            let _ = tray.set_tooltip(Some(if current.incognito_mode {
                "YeahShot · 无痕模式"
            } else {
                "YeahShot · 截图与翻译助手"
            }));
        }
    }
    let _ = app.emit("settings-updated", ());
    let warnings = if previous.hotkeys != current.hotkeys || previous.strict_hotkey_hook != current.strict_hotkey_hook {
        register_all_hotkeys(&app, current)
    } else {
        state.hotkey_warnings.read().clone()
    };
    Ok((updated_settings.to_dto(), warnings))
}

#[tauri::command]
pub fn update_color_format(state: State<'_, AppState>, format: String) -> Result<(), String> {
    let mut settings_lock = state.settings.write();
    let mut guard = settings_lock.clone();
    guard.color_format = format;
    storage::save_settings(&guard)?;
    *settings_lock = guard;
    Ok(())
}

#[tauri::command]
pub fn get_monitors_info() -> Result<Vec<MonitorInfo>, String> {
    capture::list_monitors()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrModelsStatusDto {
    pub active_tier: String,
    pub engine_loaded: bool,
    pub models_dir: String,
    pub tiers: Vec<ocr::OcrTierStatusDto>,
}

fn build_ocr_models_status(state: &AppState) -> OcrModelsStatusDto {
    let configured = ocr::OcrTier::from_str_lossy(&state.settings.read().ocr_tier);
    OcrModelsStatusDto {
        active_tier: configured.as_str().to_string(),
        engine_loaded: ocr::is_engine_loaded(),
        models_dir: ocr::downloaded_models_dir().to_string_lossy().into_owned(),
        tiers: ocr::list_tier_statuses(configured),
    }
}

#[tauri::command]
pub fn get_ocr_models_status(state: State<'_, AppState>) -> OcrModelsStatusDto {
    build_ocr_models_status(&state)
}

#[tauri::command]
pub fn set_ocr_tier(
    app: AppHandle,
    state: State<'_, AppState>,
    tier: String,
) -> Result<OcrModelsStatusDto, String> {
    let parsed = ocr::OcrTier::from_str_lossy(&tier);
    if !ocr::is_tier_installed(parsed) {
        return Err(format!("{} 模型尚未下载完成，请先点击下载", parsed.title()));
    }
    {
        let mut guard = state.settings.write();
        let mut updated = guard.clone();
        updated.ocr_tier = parsed.as_str().to_string();
        storage::save_settings(&updated)?;
        *guard = updated;
    }
    ocr::set_active_tier(parsed);
    diagnostics::append_log(
        "INFO",
        &format!("OCR tier switched to {} ({})", parsed.as_str(), parsed.engine_label()),
    );
    let _ = app.emit("settings-updated", ());
    Ok(build_ocr_models_status(&state))
}

#[tauri::command]
pub async fn download_ocr_model(
    app: AppHandle,
    state: State<'_, AppState>,
    tier: String,
) -> Result<OcrModelsStatusDto, String> {
    let parsed = ocr::OcrTier::from_str_lossy(&tier);
    if parsed.is_bundled() {
        return set_ocr_tier(app, state, parsed.as_str().to_string());
    }
    let cancel = CancellationToken::new();
    {
        let mut slot = state.ocr_download_cancel.write();
        if let Some(prev) = slot.replace(cancel.clone()) {
            prev.cancel();
        }
    }
    let proxy_url = state.settings.read().proxy_url.clone();
    let emit_app = app.clone();
    let res = ocr::download_tier_models(parsed, &proxy_url, cancel.clone(), move |progress| {
        let _ = emit_app.emit("ocr-model-download-progress", &progress);
    })
    .await;

    {
        let mut slot = state.ocr_download_cancel.write();
        if slot.as_ref().is_some_and(|tok| tok.is_cancelled() == cancel.is_cancelled()) {
            *slot = None;
        }
    }

    match res {
        Ok(()) => {
            diagnostics::append_log(
                "INFO",
                &format!("Downloaded & verified OCR model tier: {}", parsed.as_str()),
            );
            set_ocr_tier(app, state, parsed.as_str().to_string())
        }
        Err(err) => {
            let phase = if cancel.is_cancelled() { "cancelled" } else { "error" };
            let _ = app.emit(
                "ocr-model-download-progress",
                &ocr::OcrModelDownloadProgress {
                    tier: parsed.as_str().to_string(),
                    file_name: String::new(),
                    file_index: 0,
                    file_count: parsed.downloadable_files().len(),
                    downloaded_bytes: 0,
                    total_bytes: parsed.total_bytes(),
                    percent: 0,
                    phase: phase.into(),
                    message: Some(err.clone()),
                },
            );
            diagnostics::append_log(
                "WARN",
                &format!("OCR model download ({}) ended ({phase}): {err}", parsed.as_str()),
            );
            Err(err)
        }
    }
}

#[tauri::command]
pub fn cancel_ocr_model_download(state: State<'_, AppState>) {
    if let Some(tok) = state.ocr_download_cancel.write().take() {
        tok.cancel();
    }
}

#[tauri::command]
pub fn delete_ocr_model(
    app: AppHandle,
    state: State<'_, AppState>,
    tier: String,
) -> Result<OcrModelsStatusDto, String> {
    let parsed = ocr::OcrTier::from_str_lossy(&tier);
    // Stop worker before deleting files on Windows so file handles are released.
    ocr::reset_engine();
    ocr::delete_downloaded_tier(parsed)?;
    let switched_to_fast = {
        let mut guard = state.settings.write();
        if ocr::OcrTier::from_str_lossy(&guard.ocr_tier) == parsed {
            let mut updated = guard.clone();
            updated.ocr_tier = ocr::OcrTier::Fast.as_str().to_string();
            storage::save_settings(&updated)?;
            *guard = updated;
            true
        } else {
            false
        }
    };
    if switched_to_fast {
        ocr::set_active_tier(ocr::OcrTier::Fast);
        let _ = app.emit("settings-updated", ());
    }
    diagnostics::append_log("INFO", &format!("Deleted OCR model tier: {}", parsed.as_str()));
    Ok(build_ocr_models_status(&state))
}

#[tauri::command]
pub fn unload_ocr_engine(state: State<'_, AppState>) -> OcrModelsStatusDto {
    ocr::reset_engine();
    build_ocr_models_status(&state)
}

#[tauri::command]
pub fn show_settings_window(app: AppHandle) -> Result<(), String> {
    present_settings(&app);
    Ok(())
}

/// L2 Async AI Semantic Phrase Alignment (only runs when enabled in settings & an LLM API is configured).
#[tauri::command]
pub async fn lookup_bilingual_selection(
    state: State<'_, AppState>,
    request: translate::lookup::Selection,
) -> Result<translate::lookup::Gloss, String> {
    let proxy = state.settings.read().proxy_url.clone();
    translate::lookup::lookup(request, &proxy).await
}

#[tauri::command]
pub async fn align_bilingual_phrases(
    state: State<'_, AppState>,
    pairs: Vec<PairInput>,
) -> Result<Vec<AlignedPairDto>, String> {
    let settings = state.settings.read().clone();
    if !settings.ai_phrase_align {
        return Ok(Vec::new());
    }
    let api_key = settings.decrypted_api_key().unwrap_or_default();
    let is_local_llm =
        settings.api_base_url.contains("127.0.0.1") || settings.api_base_url.contains("localhost");
    if settings.provider_id == "builtin_free" || (api_key.trim().is_empty() && !is_local_llm) {
        return Ok(Vec::new());
    }
    translate::align_bilingual_phrases(
        &pairs,
        &settings.api_base_url,
        &settings.api_model,
        &api_key,
        &settings.proxy_url,
    )
    .await
}

// Only the current pair owns its capture task. Destroyed events from an
// earlier pair can arrive after a replacement session has started.
fn belongs_to_pair(label: &str, hud: &str) -> bool {
    label == hud || label == hud.replace("-hud-", "-frame-")
}

#[test]
fn late_window_events_do_not_match_replacement_pairs() {
    assert!(belongs_to_pair("gif-frame-3", "gif-hud-3"));
    assert!(belongs_to_pair("stitch-hud-4", "stitch-hud-4"));
    assert!(!belongs_to_pair("gif-frame-3", "gif-hud-30"));
    assert!(!belongs_to_pair("gif-hud-3", "stitch-hud-3"));
}

pub fn window_destroyed(app: &AppHandle, label: &str) {
    window_destroyed_with_handle(app, label, None);
}

pub fn window_destroyed_with_handle(app: &AppHandle, label: &str, handle: Option<isize>) {
    idle::destroyed(app, label);
    let state = app.state::<AppState>();
    if label.starts_with("pin-") {
        state.pins.write().remove(label);
        return;
    }
    if label == "text-float" {
        state.text.destroyed_handle(handle);
        return;
    }
    let (active, token) = if label.starts_with("gif-") {
        (&state.active_gif_hud_label, &state.gif_cancel)
    } else if label.starts_with("stitch-") {
        (&state.active_stitch_hud_label, &state.stitch_cancel)
    } else {
        return;
    };
    let mut owner = active.write();
    if !owner.as_deref().is_some_and(|hud| belongs_to_pair(label, hud)) {
        return;
    }
    let hud = owner.take().unwrap();
    if let Some(cancel) = token.write().take() {
        cancel.cancel();
    }
    if label.starts_with("gif-") {
        controls::gif_keys(app,false);
        *state.gif_rec.write() = None;
        let _=app.emit("gif-inactive",());
    } else {
        *state.stitch.write() = None;
    }
    drop(owner);
    guides::remove(app, &hud);
    let sibling = if label == hud { hud.replace("-hud-", "-frame-") } else { hud };
    if let Some(win) = app.get_webview_window(&sibling) {
        let _ = win.close();
    }
}

mod hud;
pub mod assist;
pub(crate) mod controls;
mod reference;
mod guides;

fn close_stitch_windows(app: &AppHandle) {
    let state = app.state::<AppState>();
    let hud = state.active_stitch_hud_label.write().take();
    close_pair(app, hud);
}

fn close_pair(app: &AppHandle, hud: Option<String>) {
    if let Some(hud) = hud {
        guides::remove(app, &hud);
        for label in [hud.replace("-hud-", "-frame-"), hud] {
            if let Some(win) = app.get_webview_window(&label) {
                let _ = win.close();
            }
        }
    }
}

/// Both live stitching and manual refresh must use the same HUD policy.
/// A protected HUD leaves the actual desktop pixels available to the stitcher.
/// On legacy displays, mask its footprint and reject frames taken during a move.
fn capture_stitch_frame(
    source: &capture::Continuous,
    win: &tauri::WebviewWindow,
    area: (i32, i32, u32, u32),
) -> Result<(Vec<u8>, Option<(usize,usize,usize,usize)>), String> {
    let (x,y,w,h)=area;
    let protected=hud::excluded(win);
    let before=if protected {None} else {hud::bounds(win)};
    if !protected && before.is_none() {return Err("无法确认预览窗位置".into());}
    let rgba=source.sample((x,y,w,h),Vec::new(),false)?;
    if protected {
        if !hud::excluded(win) {return Err("预览窗状态已变化，请重试".into());}
    } else if hud::bounds(win)!=before {
        return Err("请停止移动预览窗后补拍".into());
    }
    Ok((rgba,before.and_then(|bounds| stitch_hud_mask(area,bounds))))
}

fn stitch_hud_mask(
    (rx,ry,rw,rh): (i32,i32,u32,u32),
    (left,top,right,bottom): (i32,i32,i32,i32),
) -> Option<(usize,usize,usize,usize)> {
    let pad = 6i32;
    let hx0 = left - pad;
    let hy0 = top - pad;
    let hx1 = right + pad;
    let hy1 = bottom + pad;

    let ix0 = hx0.max(rx);
    let iy0 = hy0.max(ry);
    let ix1 = hx1.min(rx + rw as i32);
    let iy1 = hy1.min(ry + rh as i32);

    if ix1 > ix0 && iy1 > iy0 {
        Some((
            (ix0 - rx) as usize,
            (iy0 - ry) as usize,
            (ix1 - ix0) as usize,
            (iy1 - iy0) as usize,
        ))
    } else {
        None
    }
}

#[test]
fn stitch_preview_fallback_clips_to_selected_monitor() {
    let area=(-1200,100,900,700);
    assert_eq!(stitch_hud_mask(area,(-400,50,-50,420)),Some((794,0,106,326)));
    assert_eq!(stitch_hud_mask(area,(20,10,360,570)),None);
}

/// Starts a live 1D Scroll Long-Screenshot or 2D Map Pan-and-Stitch session!
#[tauri::command]
pub async fn start_stitch_session(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: String,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<StitchStatusDto, String> {
    if let Some(tok) = state.stitch_cancel.write().take() {
        tok.cancel();
    }
    close_stitch_windows(&app);

    let frame = state
        .active_frame
        .read()
        .clone()
        .ok_or_else(|| "未找到当前屏幕帧，请重新框选".to_string())?;

    let parsed_mode = StitchMode::from_str(&mode);

    // Inset capture region by 6px on each side (when >= 140px) so DPI rounding, browser 1px borders,
    // and stitch-frame chrome remain outside the sampled content.
    let inset: u32 = if width >= 140 && height >= 140 { 6 } else { 0 };
    let cap_x = x + inset;
    let cap_y = y + inset;
    let cap_w = width - inset * 2;
    let cap_h = height - inset * 2;

    let (cw, ch, initial_rgba) = capture::crop_rgba(&frame, cap_x, cap_y, cap_w, cap_h)?;
    let abs_x = frame.origin_x + cap_x as i32;
    let abs_y = frame.origin_y + cap_y as i32;

    state.cancel_active_translation();
    hide_overlay(&app);
    *state.active_frame.write() = None;
    state.frame_stack.write().clear();
    *state.pending_payload.write() = None;
    state.session_staged_count.store(0, Ordering::Release);

    let mut session = StitchSession::new(parsed_mode, abs_x, abs_y, cw, ch, initial_rgba);
    session.hd=parsed_mode==StitchMode::Pan2d;
    let initial_status = session.status();
    *state.stitch.write() = Some(session);

    let seq = NEXT_STITCH_ID.fetch_add(1, Ordering::Relaxed);
    let hud_label = format!("stitch-hud-{seq}");
    *state.active_stitch_hud_label.write() = Some(hud_label.clone());

    if let Err(err) = guides::open(&app, &hud_label, (abs_x, abs_y, cw, ch), parsed_mode == StitchMode::Pan2d).await {
        window_destroyed(&app, &hud_label);
        return Err(err);
    }

    // Panorama may overlap on the host display. Preserve scroll capture placement.
    let monitors = capture::list_monitors().unwrap_or_default();
    let area = (abs_x, abs_y, cw, ch);
    let (hud_x, hud_y, hud_w, hud_h) = if parsed_mode == StitchMode::Pan2d {
        hud::same_screen_placement(&monitors, area, hud::STITCH)
    } else {
        hud::placement(&monitors, area, hud::STITCH)
    };

    let hud_win = WebviewWindowBuilder::new(
        &app,
        &hud_label,
        WebviewUrl::App("stitch_hud.html".into()),
    )
    .title("YeahShot 全景拼接控制台")
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .shadow(false)
    .resizable(false)
    .visible(false)
    .inner_size(hud::STITCH.0 as f64, hud::STITCH.1 as f64)
    .build()
    .map_err(|e| {
        window_destroyed(&app, &hud_label);
        format!("Failed to create stitch HUD: {e}")
    })?;

    disable_dwm_window_chrome(&hud_win);
    let _ = hud_win.set_position(PhysicalPosition::new(hud_x, hud_y));
    let _ = hud_win.set_size(PhysicalSize::new(hud_w, hud_h));
    // 3. Background mouse-drag soft-prior tracker (~60Hz, lock-free, zero global hook risk)
    //    + live capture & registration loop (~8.3fps, Stop-and-Shoot stability gated)
    let cancel = CancellationToken::new();
    *state.stitch_cancel.write() = Some(cancel.clone());
    crate::glass::prepare(&hud_win);
    // Opt in only: system-wide capture exclusion can interrupt external recorders.
    if parsed_mode == StitchMode::Pan2d && std::env::var("YEAHSHOT_STITCH_AFFINITY").as_deref()==Ok("1") && !hud::exclude(&hud_win, true) {
        tracing::warn!("Panorama HUD exclusion unavailable; using geometric mask");
    }
    let _ = hud_win.show();
    let bg_app = app.clone();
    let bg_hud_label = hud_label;

    // Unconsumed pointer motion and its matching preview version move together.
    let motion = Arc::new(parking_lot::Mutex::new((0i32,0i32,initial_status.preview_version)));
    let drag_active = Arc::new(AtomicBool::new(false));

    if parsed_mode == StitchMode::Pan2d {
        let m_cancel = cancel.clone();
        let m_app = app.clone();
        let m_hud_label = bg_hud_label.clone();
        let tracker = motion.clone();
        let m_active = drag_active.clone();

        tauri::async_runtime::spawn(async move {
            let mut prev_down = false;
            let mut tracking_stroke = false;
            let mut last_cx = 0i32;
            let mut last_cy = 0i32;

            while !m_cancel.is_cancelled() {
                tokio::time::sleep(std::time::Duration::from_millis(16)).await;
                let (cx, cy, down) = capture::get_cursor_and_lbutton();
                if down && !prev_down {
                    let in_region = cx >= abs_x
                        && cx < abs_x + cw as i32
                        && cy >= abs_y
                        && cy < abs_y + ch as i32;
                    let over_hud = m_app
                        .get_webview_window(&m_hud_label)
                        .and_then(|w| Some((w.outer_position().ok()?, w.outer_size().ok()?)))
                        .map_or(false, |(p, sz)| {
                            cx >= p.x
                                && cx < p.x + sz.width as i32
                                && cy >= p.y
                                && cy < p.y + sz.height as i32
                        });
                    if in_region && !over_hud {
                        tracking_stroke = true;
                        last_cx = cx;
                        last_cy = cy;
                        m_active.store(true, Ordering::Relaxed);
                    }
                } else if down && tracking_stroke {
                    let dx = cx - last_cx;
                    let dy = cy - last_cy;
                    if dx != 0 || dy != 0 {
                        let (x,y,version) = {
                            let mut d=tracker.lock();
                            d.0+=dx;
                            d.1+=dy;
                            *d
                        };
                        let _=m_app.emit_to(&m_hud_label,"stitch-motion",(version,-x,-y));
                        let overlap=(1.-(x as f32 / cw as f32).abs()).max(0.)*(1.-(y as f32 / ch as f32).abs()).max(0.);
                        let _=m_app.emit_to(&m_hud_label,"stitch-overlap",(overlap*100.) as u32);
                        last_cx = cx;
                        last_cy = cy;
                    }
                } else if !down {
                    if tracking_stroke {
                        tracking_stroke = false;
                        m_active.store(false, Ordering::Relaxed);
                        let _=m_app.emit_to(&m_hud_label,"stitch-overlap",101u32);
                    }
                }
                prev_down = down;
            }
            m_active.store(false, Ordering::Relaxed);
        });
    }

    let sample_interval_ms: u64 = if parsed_mode == StitchMode::Scroll1d { 70 } else { 95 };
    tauri::async_runtime::spawn(async move {
        if parsed_mode == StitchMode::Scroll1d { tokio::time::sleep(std::time::Duration::from_millis(220)).await; }
        let mut last_emitted_hint = String::new();
        let mut stale_drag_ticks: u8 = 0;
        let mut masked = false;
        let source = capture::Continuous::default();

        loop {
            if cancel.is_cancelled() {
                break;
            }
            let interval=if drag_active.load(Ordering::Relaxed){38}else{sample_interval_ms};
            tokio::time::sleep(std::time::Duration::from_millis(interval)).await;
            if cancel.is_cancelled() {
                break;
            }

            let params = {
                let st = bg_app.state::<AppState>();
                let guard = st.stitch.read();
                match guard.as_ref() {
                    Some(s) if !s.paused => Some((s.region_x, s.region_y, s.region_w, s.region_h, s.preview_version)),
                    Some(_) => None,
                    None => break,
                }
            };

            let Some((rx, ry, rw, rh, version)) = params else {
                let mut d=motion.lock();
                d.0=0;
                d.1=0;
                continue;
            };

            let win = hud_win.clone();
            let (adx,ady,_) = {
                let mut d=motion.lock();
                if d.2 != version { *d=(0,0,version); }
                *d
            };
            let is_dragging = drag_active.load(Ordering::Relaxed);
            let mouse_prior = if adx.abs() >= 6 || ady.abs() >= 6 {
                // Dragging map right (+adx) shifts viewport left (-adx) in world coordinates
                Some((-adx, -ady))
            } else {
                None
            };

            let sampler = source.clone();
            let cap_res = tokio::task::spawn_blocking(move || {
                capture_stitch_frame(&sampler, &win, (rx, ry, rw, rh))
            })
            .await;

            let Ok(Ok((rgba, exclude_rect))) = cap_res else {
                continue;
            };

            if masked != exclude_rect.is_some() {
                masked = exclude_rect.is_some();
                let _ = hud_win.emit("stitch-masked", masked);
            }
            let (accepted, status_update) = {
                let st = bg_app.state::<AppState>();
                let mut guard = st.stitch.write();
                if cancel.is_cancelled() { break; }
                if let Some(sess) = guard.as_mut() {
                    if sess.paused || sess.preview_version != version {
                        continue;
                    } else {
                        let meta = StitchFrameMeta {
                            force_refresh_sharpness: false,
                            exclude_rect,
                            mouse_prior,
                            is_dragging,
                            live_stability_gate: true,
                        };
                        match sess.process_frame(rgba, meta) {
                            Ok(true) => (true, Some(sess.status())),
                            Ok(false) => {
                                if sess.last_hint != last_emitted_hint {
                                    (false, Some(sess.status()))
                                } else {
                                    (false, None)
                                }
                            }
                            Err(msg) => {
                                sess.last_hint = msg;
                                (false, Some(sess.status()))
                            }
                        }
                    }
                } else {
                    (false, None)
                }
            };

            // Only consume the sampled displacement. Motion during matching
            // belongs to the next image, including when a new drag has begun.
            if !is_dragging && !accepted && (adx!=0 || ady!=0) {
                stale_drag_ticks=stale_drag_ticks.saturating_add(1);
            } else {stale_drag_ticks=0;}
            if parsed_mode==StitchMode::Pan2d && (accepted || stale_drag_ticks>=5) {
                let (x,y,ver) = {
                    let mut d=motion.lock();
                    d.0-=adx;
                    d.1-=ady;
                    if let Some(s)=&status_update {d.2=s.preview_version;}
                    *d
                };
                stale_drag_ticks=0;
                let _=bg_app.emit_to(&bg_hud_label,"stitch-motion",(ver,-x,-y));
            }

            if let Some(status) = status_update {
                if parsed_mode==StitchMode::Pan2d && !accepted && (adx.abs()+ady.abs()>8) {
                    let _=bg_app.emit_to(&bg_hud_label,"stitch-return",(-adx,-ady));
                }
                last_emitted_hint = status.hint.clone();
                let _ = bg_app.emit_to(&bg_hud_label, "stitch-update", &status);
            }
        }
    });

    Ok(initial_status)
}

#[tauri::command]
pub fn get_stitch_status(state: State<'_, AppState>) -> Option<StitchStatusDto> {
    state.stitch.read().as_ref().map(|s| s.status())
}

#[tauri::command]
pub fn toggle_stitch_pause(app: AppHandle, state: State<'_, AppState>) -> Option<StitchStatusDto> {
    let status = {
        let mut guard = state.stitch.write();
        if let Some(s) = guard.as_mut() {
            s.paused = !s.paused;
            s.last_hint = if s.paused {
                "已暂停自动采样，可调整页面后继续".to_string()
            } else {
                "已恢复实时拼接".to_string()
            };
            Some(s.status())
        } else {
            None
        }
    };
    if let Some(st) = &status {
        if let Some(lbl) = state.active_stitch_hud_label.read().as_deref() {
            let _ = app.emit_to(lbl, "stitch-update", st);
        }
    }
    status
}

#[tauri::command]
pub async fn stitch_manual_capture(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<StitchStatusDto, String> {
    let (rx, ry, rw, rh) = {
        let guard = state.stitch.read();
        let s = guard.as_ref().ok_or_else(|| "当前没有活跃的拼接任务".to_string())?;
        (s.region_x, s.region_y, s.region_w, s.region_h)
    };
    let hud_lbl = state.active_stitch_hud_label.read().clone();
    let token = state.stitch_cancel.read().clone();
    let win = hud_lbl.as_deref().and_then(|label| app.get_webview_window(label))
        .ok_or("拼接预览窗已关闭")?;
    let (rgba, exclude_rect) = tokio::task::spawn_blocking(move || capture_stitch_frame(&capture::Continuous::default(), &win, (rx, ry, rw, rh)))
        .await
        .map_err(|e| format!("手动补拍线程异常: {e}"))??;

    let status = {
        let mut guard = state.stitch.write();
        let s = guard.as_mut().ok_or_else(|| "当前没有活跃的拼接任务".to_string())?;
        if token.as_ref().is_none_or(CancellationToken::is_cancelled) {
            return Err("拼接会话已结束".into());
        }
        let _ = s.process_frame(
            rgba,
            StitchFrameMeta {
                force_refresh_sharpness: true,
                exclude_rect,
                ..Default::default()
            },
        )?;
        s.status()
    };

    if let Some(lbl) = hud_lbl.as_deref() {
        let _ = app.emit_to(lbl, "stitch-update", &status);
    }
    Ok(status)
}

#[tauri::command]
pub fn stitch_undo(app: AppHandle, state: State<'_, AppState>) -> Option<StitchStatusDto> {
    let status = {
        let mut guard = state.stitch.write();
        guard.as_mut().map(|s| {
            s.undo_last_frame();
            s.status()
        })
    };
    if let Some(st) = &status {
        if let Some(lbl) = state.active_stitch_hud_label.read().as_deref() {
            let _ = app.emit_to(lbl, "stitch-update", st);
        }
    }
    status
}

#[tauri::command]
pub fn cancel_stitch(app: AppHandle, state: State<'_, AppState>) {
    if let Some(tok) = state.stitch_cancel.write().take() {
        tok.cancel();
    }
    *state.stitch.write() = None;
    close_stitch_windows(&app);
}

/// Saves the active Pan2d/Scroll1d raw frame sequence to disk (`stitch_recordings/rec_...`)
/// AND exports side-by-side `out_legacy.png`, `out_experimental_seam.png`, and `ab_report.txt`!
#[tauri::command]
pub async fn save_stitch_recording(
    state: State<'_, AppState>,
    auto_crop: Option<bool>,
) -> Result<String, String> {
    let ts = Local::now().format("%Y%m%d_%H%M%S");
    let out_dir = storage::app_data_root()
        .join("stitch_recordings")
        .join(format!("rec_{ts}"));
    let use_crop = auto_crop.unwrap_or(true);

    let saved_path = {
        let guard = state.stitch.read();
        let sess = guard
            .as_ref()
            .ok_or_else(|| "当前没有活跃的拼接会话".to_string())?;
        sess.save_recording_and_ab_compare(&out_dir, use_crop)?
    };

    diagnostics::append_log("INFO", &format!("Saved stitch A/B recording bundle: {saved_path}"));
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(&saved_path).spawn();
    }
    Ok(saved_path)
}

#[tauri::command]
pub async fn finish_stitch(
    app: AppHandle, window:tauri::WebviewWindow, state:State<'_,AppState>,
    action:String,custom_path:Option<String>,auto_crop:Option<bool>,hd:Option<bool>
)->Result<String,String>{
    static EXPORT:tokio::sync::Mutex<()>=tokio::sync::Mutex::const_new(());
    let _guard=EXPORT.try_lock().map_err(|_|"正在导出")?;
    let label=window.label().to_owned();
    if state.active_stitch_hud_label.read().as_deref()!=Some(&label){return Err("拼接已结束".into());}
    // Keep the original session available through encoding, clipboard and disk errors.
    let mode={
        let mut lock=state.stitch.write();
        let session=lock.as_mut().ok_or("拼接已结束")?;
        session.paused=true;
        session.mode
    };
    let (private,max_mb,days,dir)={
        let s=state.settings.read();
        (s.incognito_mode,s.history_max_mb,s.history_retention_days,s.screenshot_dir.clone())
    };
    let use_auto_crop=auto_crop.unwrap_or(mode==StitchMode::Pan2d);
    let compositor = if mode == StitchMode::Pan2d && hd.unwrap_or(true) {
        StitchCompositor::HighDetail
    } else {
        StitchCompositor::LegacyPerPixel
    };
    let transparent_exterior=!use_auto_crop && mode==StitchMode::Pan2d && action!="copy" && action!="pin";
    let task=app.clone();
    let owner=label.clone();
    let started=Instant::now();
    let (cw,ch,rgba,_metrics)=tokio::task::spawn_blocking(move ||{
        let state=task.state::<AppState>();
        if state.active_stitch_hud_label.read().as_deref()!=Some(&owner){return Err("拼接已结束");}
        let lock=state.stitch.read();
        let sess=lock.as_ref().ok_or("拼接已结束")?;
        Ok(sess.export_preview(use_auto_crop,transparent_exterior,compositor))
    }).await.map_err(|_|"合成失败，请重试")??;
    let composed=started.elapsed();
    if state.active_stitch_hud_label.read().as_deref()!=Some(&label){return Err("拼接已结束".into());}
    if state.settings.read().incognito_mode!=private {return Err("模式已切换，请重新选择输出方式".into());}
    let _=window.emit("stitch-exporting",());
    let history=state.history.clone();
    let task=app.clone();
    let enqueue=move |rgba:Vec<u8>,path:String|{
        if !private && !task.state::<AppState>().settings.read().incognito_mode{
            history.enqueue_screenshot(rgba,(cw,ch),path,None,max_mb,days,None);
        }
    };
    let mode_tag = match mode {
        StitchMode::Scroll1d => "Scroll",
        StitchMode::Pan2d => "Panorama",
    };

    let result = match action.as_str() {
        "copy"=>tokio::task::spawn_blocking(move||{
            let mut clipboard=Clipboard::new().map_err(|_|"无法打开剪贴板，请重试")?;
            clipboard.set_image(ImageData{width:cw as usize,height:ch as usize,bytes:Cow::Borrowed(&rgba)})
                .map_err(|_|"复制失败，请重试或另存为")?;
            crate::clipboard::watcher::mark_own();
            enqueue(rgba,String::new());
            Ok::<_,String>("已复制".into())
        }).await.map_err(|_|"复制失败，请重试")?,
        "board"=>{
            let task=app.clone();
            let item=tokio::task::spawn_blocking(move ||{
                let png=encode_rgba_to_png_bytes(&rgba,cw,ch).ok_or("无法生成图片")?;
                let state=task.state::<AppState>();
                if state.settings.read().incognito_mode!=private{return Err("画板已切换，请重试");}
                Ok(state.board_for(private).push_image(cw,ch,png,1,false,None,private))
            }).await.map_err(|_|"加入画板失败")??;
            controls::view_item(&app,&state,item.id);
            Ok("已加入画板".to_string())
        }
        "pin" => {
            let pin_num = NEXT_PIN_ID.fetch_add(1, Ordering::Relaxed);
            let label = format!("pin-{pin_num}");
            let preview_w = cw.min(960);
            let preview_h = ((ch as f64) * (preview_w as f64 / cw.max(1) as f64))
                .round()
                .clamp(120.0, 720.0) as u32;
            const PIN_VERTICAL_MARGIN: u32 = 120;
            let data = PinData {
                id: label.clone(),
                kind: PinKind::Image, corner_radius:0, tack:crate::pin::tack::reserve(state.settings.read().paper_pins),
                width: cw,
                height: ch,
                rgba,
                blocks: Vec::new(),
                translations: HashMap::new(),
                color_info: None,
            };
            let data = Arc::new(data);
            if try_native_picture(&app, &data, None).await {
                Ok(label)
            } else {
                state.pins.write().insert(label.clone(), data);
                let pin_win = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("pin.html".into()))
                    .title(format!("YeahShot {mode_tag} Pin"))
                    .decorations(false)
                    .transparent(true)
                    .always_on_top(true)
                    .skip_taskbar(true)
                    .shadow(false)
                    .resizable(true)
                    .center()
                    .inner_size((preview_w+48).max(260) as f64, (preview_h + PIN_VERTICAL_MARGIN) as f64)
                    .build()
                    .inspect_err(|_| { state.pins.write().remove(&label); })
                    .map_err(|e| format!("创建贴图窗失败: {e}"))?;
                disable_dwm_window_chrome(&pin_win);
                let _ = pin_win.show();
                let _ = pin_win.set_focus();
                Ok(label)
            }
        }
        "save"=>tokio::task::spawn_blocking(move||{
            let automatic=custom_path.is_none();
            let path=custom_path.map(PathBuf::from).unwrap_or_else(||{
                let ts=Local::now().format("%Y%m%d_%H%M%S");
                PathBuf::from(dir).join(format!("YeahShot_{mode_tag}_{ts}.png"))
            });
            if let Some(parent)=path.parent(){fs::create_dir_all(parent).map_err(|_|"无法创建目录，请另存为")?;}
            let target=write_rgba_by_settings(path,&rgba,cw,ch,"png",95,automatic)
                .map_err(|_|"保存失败，请检查磁盘空间或另存为")?;
            let path=target.to_string_lossy().into_owned();
            enqueue(rgba,path.clone());
            Ok::<String,String>(path)
        }).await.map_err(|_|"保存失败，请重试")?,
        _=>Err("不支持此操作".into()),
    };
    diagnostics::append_log("INFO",&format!("Stitch {mode_tag} {cw}x{ch} compose={composed:?} total={:?}",started.elapsed()));
    if result.is_ok() {
        // Close guide frame right away, keep HUD visible for 850ms so user sees explicit saved filename/success!
        let mut active=state.active_stitch_hud_label.write();
        if active.as_deref()!=Some(&label){return result;}
        if let Some(tok)=state.stitch_cancel.write().take(){tok.cancel();}
        *state.stitch.write()=None;
        let hud=active.take();
        drop(active);
        if let Some(hud_lbl) = hud {
            guides::remove(&app, &hud_lbl);
            let frame_lbl = hud_lbl.replace("-hud-", "-frame-");
            if let Some(fwin) = app.get_webview_window(&frame_lbl) {
                let _ = fwin.close();
            }
            let bg_app = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(850)).await;
                if let Some(hwin) = bg_app.get_webview_window(&hud_lbl) {
                    let _ = hwin.close();
                }
            });
        }
    }
    result
}

// ============================================================================
// V2.8.0 Pure-Rust Zero-Dependency Animated GIF Recorder
// ============================================================================

static GIF_STARTING:AtomicBool=AtomicBool::new(false);
struct GifStarting;
impl Drop for GifStarting{fn drop(&mut self){GIF_STARTING.store(false,Ordering::Release);}}
pub(crate) fn gif_active(state:&AppState)->bool{recording_flag(&state.gif_rec)}
fn recording_flag(session:&RwLock<Option<GifRecSession>>)->bool{
 matches!(session.read().as_ref().map(|s|s.phase),Some(GifRecPhase::Recording|GifRecPhase::Paused))
}
fn allow_new_gif(phase:Option<GifRecPhase>)->Result<(),String>{
 match phase{
 None=>Ok(()),
 Some(GifRecPhase::Recording|GifRecPhase::Paused)=>Err("当前正在录制 GIF，请先停止当前录制".into()),
 _=>Err("请先完成或关闭已有的 GIF 窗口".into())
 }
}
impl GifStarting{
 fn reserve(state:&AppState)->Result<Self,String>{
 if GIF_STARTING.swap(true,Ordering::AcqRel){return Err("正在准备录制".into())}
 let guard=Self;
 allow_new_gif(state.gif_rec.read().as_ref().map(|s|s.phase))?;
 Ok(guard)
 }
}
#[test]
fn gif_session_survives_overlay_capture_and_blocks_nested_gif(){
 assert!(allow_new_gif(None).is_ok());
 let session=RwLock::new(Some(GifRecSession::new(0,0,120,90,GifRecConfig::default())));
 let original=session.read().as_ref().unwrap().encode_progress.clone();
 for phase in [GifRecPhase::Recording,GifRecPhase::Paused]{
 session.write().as_mut().unwrap().phase=phase;
 assert!(recording_flag(&session));
 assert!(allow_new_gif(session.read().as_ref().map(|s|s.phase)).is_err());
 let guard=session.read();let current=guard.as_ref().unwrap();
 assert_eq!(current.phase,phase);assert!(Arc::ptr_eq(&current.encode_progress,&original));
 }
 for phase in [GifRecPhase::Recording,GifRecPhase::Paused,GifRecPhase::Encoding,GifRecPhase::Done]{
 assert!(allow_new_gif(Some(phase)).is_err())
 }
}
fn close_gif_windows(app: &AppHandle) {
    let hud = app.state::<AppState>().active_gif_hud_label.write().take();
    close_pair(app, hud);
}

fn gif_hud(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    let label=app.state::<AppState>().active_gif_hud_label.read().clone()?;
    app.get_webview_window(&label)
}

fn resize_gif_hud(app:&AppHandle, size:(u32,u32)) {
    let Some(win)=gif_hud(app) else {return};
    let state=app.state::<AppState>();
    let Some(area)=state.gif_rec.read().as_ref().map(|s|(s.abs_x,s.abs_y,s.raw_w,s.raw_h)) else {return};
    let monitors=capture::list_monitors().unwrap_or_default();
    let (x,y,w,h)=hud::same_screen_placement(&monitors,area,size);
    let _=win.set_position(PhysicalPosition::new(x,y));
    let _=win.set_size(PhysicalSize::new(w,h));
}

fn emit_gif_status(app: &AppHandle) {
    let state = app.state::<AppState>();
    let status = state.gif_rec.read().as_ref().map(|s| s.status());
    if let Some(st) = status {
        if !matches!(st.phase, GifRecPhase::Recording | GifRecPhase::Paused) {
            guides::refresh_gif(app);
        }
        let _ = app.emit("gif-update", st);
    }
}

/// Spawns blocking pure-Rust GIF89a encoding and streams progress updates to `gif-hud`
fn trigger_gif_encoding(app: AppHandle, recording: &std::sync::Weak<std::sync::atomic::AtomicU8>) {
    let state = app.state::<AppState>();
    let encode_job = {
        let mut guard = state.gif_rec.write();
        let Some(sess) = guard.as_mut() else {
            return;
        };
        if !recording.ptr_eq(&Arc::downgrade(&sess.encode_progress))
            || !matches!(sess.phase, GifRecPhase::Recording | GifRecPhase::Paused)
        {
            return;
        }
        if sess.frames.is_empty() {
            sess.live = None;
            sess.phase = GifRecPhase::Ready;
            sess.error = Some("未录到画面，请点击开始录制后再停止".to_string());
            None
        } else {
            sess.phase = GifRecPhase::Encoding;
            sess.error = None;
            sess.encode_progress.store(1, Ordering::Relaxed);
            let (ow, oh) = sess.output_dims();
            let live = sess.live.take();
            let first = if live.is_some() {
                sess.first_frame_rgba.take().or_else(||sess.frames.first().and_then(|f|f.raw()).map(|f|Arc::new(f.rgba.clone())))
            } else { None };
            let frames = sess.take_frames();
            let prog = Arc::downgrade(&sess.encode_progress);
            Some((ow, oh, frames, prog, live, first, sess.frame_count()))
        }
    };
    controls::gif_keys(&app,false);
    resize_gif_hud(&app,hud::READY);
    if let Some(win)=gif_hud(&app){hud::exclude(&win,false);if !win.is_visible().unwrap_or(false){let _=win.show();}}
    emit_gif_status(&app);

    let Some((ow, oh, frames, prog, live, first, count)) = encode_job else {
        return;
    };

    // Progress heartbeat task while blocking encoder runs
    let progress_done = Arc::new(AtomicBool::new(false));
    let p_done = progress_done.clone();
    let p_app = app.clone();
    tauri::async_runtime::spawn(async move {
        while !p_done.load(Ordering::Relaxed) {
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            emit_gif_status(&p_app);
        }
    });

    tauri::async_runtime::spawn(async move {
        let encode_start = Instant::now();
        let job = prog.clone();
        let res = if let Some(worker) = live {
            worker.finish(frames, count).await
                .map(|bytes| (bytes, first))
                .map_err(|err| (err, Vec::new()))
        } else {
            tokio::task::spawn_blocking(move || {
                let mut frames = frames;
                match gif_rec::encode_buffered(ow, oh, &mut frames, 10, Some(job)) {
                    Ok(bytes) => {
                        let first = frames.into_iter().next().and_then(|f| f.into_raw()).map(|f| Arc::new(f.rgba));
                        Ok((bytes, first))
                    }
                    Err(err) => Err((err, frames)),
                }
            })
            .await.unwrap_or_else(|e| Err((format!("编码任务异常: {e}"), Vec::new())))
        };

        let res=match res{
            Ok((bytes,first))=>tokio::task::spawn_blocking(move||{
                let data=Arc::new(bytes);
                gif_rec::editor::Timeline::build(data.clone(),count).map(|timeline|(data,first,Arc::new(timeline))).map_err(|e|(e,Vec::new()))
            }).await.unwrap_or_else(|e|Err((e.to_string(),Vec::new()))),
            Err(e)=>Err(e)
        };
        progress_done.store(true, Ordering::Relaxed);

        let state = app.state::<AppState>();
        {
            let mut guard = state.gif_rec.write();
            if let Some(sess) = guard.as_mut() {
                if !prog.ptr_eq(&Arc::downgrade(&sess.encode_progress)) || sess.phase != GifRecPhase::Encoding {
                    return;
                }
                match res {
                    Ok((bytes, first,timeline)) => {
                        diagnostics::append_log(
                            "INFO",
                            &format!(
                                "GIF encoded: {}x{}, {} frames, {:.1}s recorded, {} ms stop-to-ready, {} KB",
                                ow,
                                oh,
                                sess.frame_count(),
                                sess.elapsed_ms as f64 / 1000.0,
                                encode_start.elapsed().as_millis(),
                                (bytes.len() + 512) / 1024
                            ),
                        );
                        sess.encoded_gif=Some(bytes);sess.timeline=Some(timeline);
                        sess.first_frame_rgba = first;
                        sess.encode_progress.store(100, Ordering::Relaxed);
                        sess.phase = GifRecPhase::Done;
                        sess.preview_version += 1;
                    }
                    Err((e, frames)) => {
                        sess.restore_frames(frames);
                        sess.error = Some(e);
                        sess.phase = GifRecPhase::Ready;
                    }
                }
            }
        }
        if state.gif_rec.read().as_ref().is_some_and(|s|s.phase==GifRecPhase::Done) {
            resize_gif_hud(&app,hud::EDIT);
        }
        emit_gif_status(&app);
    });
}

#[tauri::command]
pub async fn start_gif_session(
    app: AppHandle,
    state: State<'_, AppState>,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<GifRecStatusDto, String> {
    let _starting = GifStarting::reserve(&state)?;
    if let Some(tok) = state.gif_cancel.write().take() {
        tok.cancel();
    }
    close_gif_windows(&app);
    if let Some(tok) = state.stitch_cancel.write().take() {
        tok.cancel();
    }
    close_stitch_windows(&app);
    *state.stitch.write() = None;

    let frame = state
        .active_frame
        .read()
        .clone()
        .ok_or_else(|| "未找到当前屏幕帧，请重新框选".to_string())?;

    let cw = width.max(40).min(frame.width.saturating_sub(x));
    let ch = height.max(40).min(frame.height.saturating_sub(y));
    let abs_x = frame.origin_x + x as i32;
    let abs_y = frame.origin_y + y as i32;

    state.cancel_active_translation();
    hide_overlay(&app);
    *state.active_frame.write() = None;
    state.frame_stack.write().clear();
    *state.pending_payload.write() = None;
    state.session_staged_count.store(0, Ordering::Release);

    let mut session = GifRecSession::new(abs_x, abs_y, cw, ch, GifRecConfig::default());
    session.preview_version=NEXT_GIF_ID.load(Ordering::Relaxed)<<24;
    let initial_status = session.status();
    *state.gif_rec.write() = Some(session);

    let seq = NEXT_GIF_ID.fetch_add(1, Ordering::Relaxed);
    let hud_label = format!("gif-hud-{seq}");
    *state.active_gif_hud_label.write() = Some(hud_label.clone());

    if let Err(err) = guides::open(&app, &hud_label, (abs_x, abs_y, cw, ch), false).await {
        window_destroyed(&app, &hud_label);
        return Err(err);
    }

    // 2. Floating liquid-glass GIF Recorder HUD docked outside the recording region
    let monitors = capture::list_monitors().unwrap_or_default();
    let (hud_x, hud_y, hud_w, hud_h) =
        hud::same_screen_placement(&monitors, (abs_x, abs_y, cw, ch), hud::READY);

    let hud_win = WebviewWindowBuilder::new(
        &app,
        &hud_label,
        WebviewUrl::App("gif_hud.html".into()),
    )
    .title("YeahShot GIF 录屏控制台")
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .shadow(false)
    .resizable(false)
    .visible(false)
    .inner_size(hud::READY.0 as f64, hud::READY.1 as f64)
    .build()
    .map_err(|e| {
        window_destroyed(&app, &hud_label);
        format!("创建 GIF 录屏控制台失败: {e}")
    })?;

    disable_dwm_window_chrome(&hud_win);
    let _ = hud_win.set_position(PhysicalPosition::new(hud_x, hud_y));
    let _ = hud_win.set_size(PhysicalSize::new(hud_w, hud_h));
    crate::glass::prepare(&hud_win);let _ = hud_win.show();
    let _ = hud_win.set_focus();

    Ok(initial_status)
}

#[tauri::command]
pub fn get_gif_status(state: State<'_, AppState>) -> Option<GifRecStatusDto> {
    state.gif_rec.read().as_ref().map(|s| s.status())
}

#[tauri::command]
pub fn update_gif_config(
    app: AppHandle,
    state: State<'_, AppState>,
    fps: u8,
    scale_preset: String,
    show_cursor: bool,
    stream_requested: Option<bool>,
) -> Option<GifRecStatusDto> {
    let status = {
        let mut guard = state.gif_rec.write();
        if let Some(sess) = guard.as_mut() {
            if sess.phase == GifRecPhase::Ready {
                if let Some(requested) = stream_requested {
                    sess.stream_requested = requested;
                }
                sess.config = GifRecConfig {
                    fps: fps.clamp(5, 24),
                    scale_preset,
                    show_cursor,
                };
            }
            Some(sess.status())
        } else {
            None
        }
    };
    if let Some(st) = &status {
        guides::refresh_gif(&app);
        let _ = app.emit("gif-update", st.clone());
    }
    status
}

#[tauri::command]
pub fn begin_gif_recording(app: AppHandle, state: State<'_, AppState>) -> Result<GifRecStatusDto, String> {
    let control = gif_hud(&app).ok_or("录制控制窗已关闭")?;

    let cancel = CancellationToken::new();
    let (abs_x, abs_y, raw_w, raw_h, fps, status, recording) = {
        let mut token = state.gif_cancel.write();
        let mut guard = state.gif_rec.write();
        let sess = guard
            .as_mut()
            .ok_or_else(|| "当前没有活动 GIF 录屏会话".to_string())?;
        if sess.phase != GifRecPhase::Ready {
            return Ok(sess.status());
        }
        if let Some(old) = token.replace(cancel.clone()) {
            old.cancel();
        }
        sess.reset_for_rerecord();
        sess.phase = GifRecPhase::Recording;
        if sess.stream_requested {
            sess.start_incremental();
        }
        (
            sess.abs_x,
            sess.abs_y,
            sess.raw_w,
            sess.raw_h,
            sess.config.clamped_fps(),
            sess.status(),
            Arc::downgrade(&sess.encode_progress),
        )
    };
    controls::gif_keys(&app,true);
    resize_gif_hud(&app,(270,50));
    let area=(abs_x,abs_y,raw_w,raw_h);
    let overlapped=hud::overlaps(area,hud::bounds(&control));
    let protected=overlapped && hud::exclude(&control,true);
    if overlapped && !protected {
        let monitors=capture::list_monitors().unwrap_or_default();
        let (x,y,w,h)=hud::placement(&monitors,area,(270,50));
        let _=control.set_position(PhysicalPosition::new(x,y));
        let _=control.set_size(PhysicalSize::new(w,h));
    }
    guides::refresh_gif(&app);
    let _ = app.emit("gif-update", status.clone());

    let bg_app = app.clone();
    let target_interval_ms = (1000u64 / (fps as u64).max(1)).max(40);

    tauri::async_runtime::spawn(async move {
        let mut last_tick = Instant::now();
        let mut last_emit = Instant::now();
        let mut spare = Vec::new();

        #[cfg(windows)]
        unsafe { let _=windows::Win32::Graphics::Dwm::DwmFlush(); }
        let area=(abs_x,abs_y,raw_w,raw_h);
        let source = capture::Continuous::default();
        while !cancel.is_cancelled() {
            let phase = {
                let st = bg_app.state::<AppState>();
                let p = st.gif_rec.read().as_ref().map(|s| s.phase);
                p
            };

            match phase {
                Some(GifRecPhase::Recording) => {
                    let loop_start = Instant::now();
                    let buffer = std::mem::take(&mut spare);
                    let before = hud::bounds(&control);
                    let visible = control.is_visible().unwrap_or(true);
                    let sampler = source.clone();
                    let raw = tokio::task::spawn_blocking(move || {
                        let (x,y,pressed) = capture::get_cursor_and_lbutton();
                        let cursor = (!visible || !hud::overlaps((x,y,1,1),before)).then_some((x,y,pressed));
                        let rgba = sampler.sample(area, buffer, true)?;
                        Ok::<(Vec<u8>, Option<(i32, i32, bool)>), String>((rgba, cursor))
                    })
                    .await;

                    if cancel.is_cancelled() {
                        break;
                    }

                    // Unsupported affinity: discard a frame if the HUD intersects
                    // either side of capture and pause until the user moves it.
                    if (visible && hud::overlaps(area, before)
                        || control.is_visible().unwrap_or(true) && hud::overlaps(area, hud::bounds(&control)))
                        && !hud::excluded(&control) {
                        let st=bg_app.state::<AppState>();
                        {
                            let mut guard=st.gif_rec.write();
                            let Some(sess)=guard.as_mut() else {break};
                            if !recording.ptr_eq(&Arc::downgrade(&sess.encode_progress)) {break;}
                            sess.phase=GifRecPhase::Paused;
                            sess.error=Some("请移出选区，或收至托盘继续".into());
                        }
                        emit_gif_status(&bg_app);
                        continue;
                    }
                    let now = Instant::now();
                    let dt_ms = now.duration_since(last_tick).as_millis().max(target_interval_ms as u128) as u32;
                    last_tick = now;

                    if let Ok(Ok((rgba, cursor))) = raw {
                        let hit_cap = {
                            let st = bg_app.state::<AppState>();
                            let mut guard = st.gif_rec.write();
                            if let Some(sess) = guard.as_mut() {
                                if cancel.is_cancelled() || !recording.ptr_eq(&Arc::downgrade(&sess.encode_progress)) {
                                    break;
                                }
                                sess.push_recycling(rgba, dt_ms, cursor, &mut spare)
                            } else {
                                true
                            }
                        };

                        if hit_cap {
                            drop(spare);
                            cancel.cancel();
                            trigger_gif_encoding(bg_app.clone(), &recording);
                            break;
                        }
                    } else {
                        let state = bg_app.state::<AppState>();
                        let paused = {
                            let mut guard = state.gif_rec.write();
                            let Some(sess) = guard.as_mut() else { break };
                            if !recording.ptr_eq(&Arc::downgrade(&sess.encode_progress)) { break; }
                            sess.note_capture_failure()
                        };
                        if paused {
                            resize_gif_hud(&bg_app, (270,50));
                            let _ = control.show();
                            guides::refresh_gif(&bg_app);
                            emit_gif_status(&bg_app);
                        }
                    }

                    if last_emit.elapsed().as_millis() >= 140 {
                        emit_gif_status(&bg_app);
                        last_emit = Instant::now();
                    }

                    let spent = loop_start.elapsed().as_millis() as u64;
                    let sleep_ms = target_interval_ms.saturating_sub(spent).max(8);
                    tokio::time::sleep(std::time::Duration::from_millis(sleep_ms)).await;
                }
                Some(GifRecPhase::Paused) => {
                    spare = Vec::new();
                    last_tick = Instant::now();
                    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
                }
                _ => break,
            }
        }
    });

    Ok(status)
}

// Only the user can opt into recording with the control strip hidden.
#[tauri::command]
pub fn gif_continue_in_tray(window: tauri::WebviewWindow, state: State<'_, AppState>) -> Result<(), String> {
    if state.active_gif_hud_label.read().as_deref() != Some(window.label()) {
        return Err("录制已结束".into());
    }
    let owner = state.gif_rec.read().as_ref()
        .filter(|s| s.phase == GifRecPhase::Paused && s.error.is_some() && !s.capture_failed())
        .map(|s| Arc::downgrade(&s.encode_progress)).ok_or("请重试")?;
    window.hide().map_err(|_| "无法收起控制条")?;
    #[cfg(windows)]
    unsafe { let _ = windows::Win32::Graphics::Dwm::DwmFlush(); }
    let resumed = {
        let mut guard = state.gif_rec.write();
        if let Some(s) = guard.as_mut().filter(|s| s.phase == GifRecPhase::Paused
            && owner.ptr_eq(&Arc::downgrade(&s.encode_progress))) {
            s.error = None;
            s.phase = GifRecPhase::Recording;
            true
        } else { false }
    };
    if !resumed { let _ = window.show(); }
    guides::refresh_gif(window.app_handle());
    emit_gif_status(window.app_handle());
    Ok(())
}

pub(crate) fn reveal_gif_controls(app: &AppHandle) {
    let Some(win) = gif_hud(app) else {return};
    let state = app.state::<AppState>();
    if !gif_active(&state) {return;}
    // Pause before repositioning. Even an unsupported display cannot capture
    // the control strip while it is moving or returning from the tray.
    {
        let mut lock = state.gif_rec.write();
        let Some(s) = lock.as_mut() else {return};
        if s.phase == GifRecPhase::Recording {s.phase = GifRecPhase::Paused;}
        if s.phase != GifRecPhase::Paused {return;}
    }
    resize_gif_hud(app, (270,50));
    let area = state.gif_rec.read().as_ref().map(|s| (s.abs_x,s.abs_y,s.raw_w,s.raw_h));
    if let Some(area) = area {
        let overlap = hud::overlaps(area,hud::bounds(&win)) && !hud::exclude(&win,true);
        if let Some(s) = state.gif_rec.write().as_mut().filter(|s| s.phase == GifRecPhase::Paused) {
            if !s.capture_failed() { s.error = overlap.then(|| "请移出选区，或收至托盘继续".into()); }
        }
    }
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_always_on_top(true);
    guides::refresh_gif(app);
    emit_gif_status(app);
}

#[tauri::command]
pub fn toggle_gif_pause(app: AppHandle, state: State<'_, AppState>) -> Option<GifRecStatusDto> {
    let status = {
        let mut guard = state.gif_rec.write();
        if let Some(sess) = guard.as_mut() {
            match sess.phase {
                GifRecPhase::Recording => sess.phase = GifRecPhase::Paused,
                GifRecPhase::Paused => {sess.clear_capture_error(); sess.phase = GifRecPhase::Recording;},
                _ => {}
            }
            Some(sess.status())
        } else {
            None
        }
    };
    if let Some(st) = &status {
        guides::refresh_gif(&app);
        let _ = app.emit("gif-update", st.clone());
    }
    status
}

#[tauri::command]
pub fn stop_gif_recording(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if let Some(tok) = state.gif_cancel.write().take() {
        tok.cancel();
    }
    let recording = state.gif_rec.read().as_ref().map(|s| Arc::downgrade(&s.encode_progress));
    if let Some(job) = recording {
        trigger_gif_encoding(app, &job);
    }
    Ok(())
}

#[tauri::command]
pub fn rerecord_gif_session(app: AppHandle, state: State<'_, AppState>) -> Option<GifRecStatusDto> {
    if let Some(tok) = state.gif_cancel.write().take() {
        tok.cancel();
    }
    let status = {
        let mut guard = state.gif_rec.write();
        if let Some(sess) = guard.as_mut() {
            sess.reset_for_rerecord();
            Some(sess.status())
        } else {
            None
        }
    };
    if let Some(st) = &status {
        resize_gif_hud(&app,hud::READY);
        guides::refresh_gif(&app);
        let _ = app.emit("gif-update", st.clone());
    }
    status
}

#[tauri::command]
pub fn cancel_gif_session(app: AppHandle, state: State<'_, AppState>) {
    if let Some(tok) = state.gif_cancel.write().take() {
        tok.cancel();
    }
    controls::gif_keys(&app,false);
    *state.gif_rec.write() = None;
    close_gif_windows(&app);
}

#[derive(serde::Deserialize)]
#[serde(rename_all="camelCase")]
pub struct GifExportOptions{start_frame:usize,end_frame:usize,speed:f32,target_max_bytes:Option<usize>,size_preset:Option<String>,version:u64}
#[tauri::command]
pub async fn finish_gif_session(app:AppHandle,state:State<'_,AppState>,action:String,custom_path:Option<String>,options:Option<GifExportOptions>)->Result<usize,String>{
    let (data,first,dims,timeline,job,ver)={
        let guard=state.gif_rec.read();
        let s=guard.as_ref().filter(|s|s.phase==GifRecPhase::Done).ok_or("录制已更新")?;
        (s.encoded_gif.clone().ok_or("未完成编码")?,s.first_frame_rgba.clone(),s.output_dims(),s.timeline.clone().ok_or("缺少时间轴")?,Arc::downgrade(&s.encode_progress),s.preview_version)
    };
    use yeahshot_gif_codec::postprocess::{Edit,export};
    let edit=if let Some(o)=options{
        if o.version!=ver{return Err("录制已更新".into())}
        Edit{start:o.start_frame,end:o.end_frame,speed:o.speed,limit:o.target_max_bytes.unwrap_or(0),emoji:o.size_preset.as_deref()==Some("wechat_emoji_1m")}
    }else{Edit{start:0,end:timeline.delays.len()-1,speed:1.,limit:0,emoji:false}};
    let handle=app.clone();let check=job.clone();
    let output=tokio::task::spawn_blocking(move||{
        let mut last=255;
        export(data,dims,&timeline.delays,edit,gif_rec::editor::scale,|p|{
            if last!=p{last=p;let _=handle.emit("gif-export-progress",(ver,p));}
            check.upgrade().is_some()
        })
    }).await.map_err(|e|e.to_string())??;
    if !state.gif_rec.read().as_ref().is_some_and(|s|s.preview_version==ver&&job.ptr_eq(&Arc::downgrade(&s.encode_progress))){return Err("录制已更新".into())}
    if !output.hit{return Err(format!("已压至 {:.2} MB，仍超出上限。请缩短片段或调高上限",output.bytes.len()as f64/1048576.))}
    let gif_bytes=output.bytes;
    let first_rgba=output.first.map(Arc::new).or(first);
    let (ow,oh,duration_ms,frame_count)=(output.w,output.h,output.duration,output.count);
    let (incognito, max_mb, retention_days, screenshot_dir) = {
        let s = state.settings.read();
        (
            s.incognito_mode,
            s.history_max_mb,
            s.history_retention_days,
            s.screenshot_dir.clone(),
        )
    };

    let size = gif_bytes.len();
    let task = app.clone();
    let board_id = tokio::task::spawn_blocking(move || -> Result<Option<String>, String> {
        let state = task.state::<AppState>();
        if state.settings.read().incognito_mode != incognito {
            return Err("模式已切换，请重试".into());
        }
        if action == "board" {
            let item = state.board_for(incognito).push_gif(
                ow, oh, gif_bytes.to_vec(), None, Some("录制 GIF".to_string()), incognito,
            );
            return Ok(Some(item.id));
        }
        let record = |path: String| state.history.enqueue_gif(
            &gif_bytes, first_rgba, ow, oh, duration_ms, frame_count, path, max_mb, retention_days,
        );
        let name = || format!("YeahShot_GIF_{}.gif", Local::now().format("%Y%m%d_%H%M%S_%3f"));
        match action.as_str() {
            "copy" => {
                let path = if incognito {
                    let tmp = std::env::temp_dir().join(name());
                    fs::write(&tmp, gif_bytes.as_slice()).map_err(|e| format!("无法复制动图（{e}）"))?;
                    tmp
                } else {
                    record(String::new())?
                };
                gif_rec::copy_file_to_clipboard(&path)?;
            }
            "save" => {
                let path = custom_path.map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(screenshot_dir).join(name()));
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|e| format!("无法创建文件夹（{e}）"))?;
                }
                fs::write(&path, gif_bytes.as_slice()).map_err(|e| format!("无法保存动图（{e}）"))?;
                if !incognito {
                    record(path.to_string_lossy().into_owned())?;
                }
            }
            _ => return Err("请选择导出方式".into()),
        }
        Ok(None)
    }).await.map_err(|_| "导出失败，请重试")??;
    if let Some(id) = board_id {
        controls::view_item(&app, &state, id);
    }
    Ok(size)
}
#[tauri::command]
pub fn dismiss_gif(app:AppHandle,state:State<'_,AppState>,version:u64){
    let hud = {
        let mut label = state.active_gif_hud_label.write();
        let mut session = state.gif_rec.write();
        if session.as_ref().is_some_and(|s| s.preview_version==version) {
            *session = None;
            label.take()
        } else {
            None
        }
    };
    close_pair(&app, hud);

}

// ============================================================================
// V2.9.0 Offline Auto-Redaction (PP-OCRv4 + Regex) & Seamless Push-Pull Eraser
// ============================================================================

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SensitiveDetectResultDto {
    pub boxes: Vec<crate::redact::SensitiveBoxDto>,
    pub elapsed_ms: u64,
    pub engine_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InpaintPatchDto {
    /// Physical coordinates in active_frame
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub png_data_url: String,
}

#[tauri::command]
pub async fn detect_sensitive_regions(
    state: State<'_, AppState>,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    categories: Option<Vec<String>>,
) -> Result<SensitiveDetectResultDto, String> {
    let frame = state
        .active_frame
        .read()
        .clone()
        .ok_or_else(|| "未找到当前屏幕帧，请重新截屏".to_string())?;

    let cats = categories.unwrap_or_default();
    let started = Instant::now();
    let (boxes, engine_name) = tokio::task::spawn_blocking(move || {
        let (cw, ch, rgba) = capture::crop_rgba(&frame, x, y, width, height)?;
        let ocr_out = ocr::recognize_rgba(&rgba, cw, ch)?;
        let detected = crate::redact::detect_sensitive_boxes(&ocr_out.lines, &cats);
        Ok::<(Vec<crate::redact::SensitiveBoxDto>, String), String>((detected, ocr_out.engine_name))
    })
    .await
    .map_err(|e| format!("脱敏识别线程异常：{e}"))??;

    Ok(SensitiveDetectResultDto {
        boxes,
        elapsed_ms: started.elapsed().as_millis() as u64,
        engine_name,
    })
}

#[tauri::command]
pub async fn inpaint_eraser_stroke(
    state: State<'_, AppState>,
    points: Vec<(f32, f32)>,
    radius: f32,
) -> Result<InpaintPatchDto, String> {
    if points.is_empty() {
        return Err("消除笔迹为空".to_string());
    }
    let frame = state
        .active_frame
        .read()
        .clone()
        .ok_or_else(|| "未找到当前屏幕帧，请重新截屏".to_string())?;

    tokio::task::spawn_blocking(move || {
        let r = radius.clamp(2.0, 96.0);
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &(px, py) in &points {
            min_x = min_x.min(px);
            min_y = min_y.min(py);
            max_x = max_x.max(px);
            max_y = max_y.max(py);
        }

        // Generous surrounding context ring so Push-Pull pyramid samples clean neighbor texture
        let ctx_pad = (r * 2.2).max(28.0).min(80.0);
        let x0 = (min_x - r - ctx_pad).floor().max(0.0) as u32;
        let y0 = (min_y - r - ctx_pad).floor().max(0.0) as u32;
        let x1 = ((max_x + r + ctx_pad).ceil().max(0.0) as u32).min(frame.width);
        let y1 = ((max_y + r + ctx_pad).ceil().max(0.0) as u32).min(frame.height);

        let pw = x1.saturating_sub(x0);
        let ph = y1.saturating_sub(y0);
        if pw < 4 || ph < 4 {
            return Err("消除区域过小".to_string());
        }

        let (cw, ch, mut rgba) = capture::crop_rgba(&frame, x0, y0, pw, ph)?;
        let local_pts: Vec<(f32, f32)> = points
            .iter()
            .map(|&(px, py)| (px - x0 as f32, py - y0 as f32))
            .collect();
        crate::redact::inpaint_brush_patch(&mut rgba, cw as usize, ch as usize, &local_pts, r);

        let mut png_bytes = Vec::new();
        {
            use image::ImageEncoder;
            let enc = image::codecs::png::PngEncoder::new(&mut png_bytes);
            enc.write_image(&rgba, cw, ch, image::ExtendedColorType::Rgba8)
                .map_err(|e| format!("编码消除补丁 PNG 失败：{e}"))?;
        }
        let png_data_url = format!("data:image/png;base64,{}", BASE64.encode(&png_bytes));
        Ok(InpaintPatchDto {
            x: x0,
            y: y0,
            width: cw,
            height: ch,
            png_data_url,
        })
    })
    .await
    .map_err(|e| format!("无痕消除计算异常：{e}"))?
}

#[cfg(test)]
mod image_export_tests {
    use super::*;

    #[test]
    fn jpeg_matches_rgb_reference_and_rejects_oversize_before_open() {
        let path = std::env::temp_dir().join(format!("ys-{}-{}.JPEG", std::process::id(), Utc::now().timestamp_micros()));
        for (w, h) in [(1, 1), (7, 9), (16, 16), (257, 143)] {
            let bytes: Vec<u8> = (0..w*h*4).map(|i| (i * 73 + i / 11) as u8).collect();
            let img = ImageBuffer::<Rgba<u8>, _>::from_raw(w, h, bytes.as_slice()).unwrap();
            let rgb: image::RgbImage = image::buffer::ConvertBuffer::convert(&img);
            for q in [0u8, 60, 87, 100, 255] {
                let mut reference = Vec::new();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut reference, q.clamp(60, 100))
                    .encode_image(&rgb).unwrap();
                write_rgba_by_settings(path.clone(), &bytes, w, h, "png", q, false).unwrap();
                assert!(fs::read(&path).unwrap() == reference);
            }
        }
        let before = fs::read(&path).unwrap();
        assert!(write_rgba_by_settings(path.clone(), &vec![0; 65536*4], 65536, 1, "jpg", 80, false).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn automatic_saves_keep_same_second_captures_and_alpha() {
        let dir = std::env::temp_dir().join(format!("ys-save-{}-{}", std::process::id(), Utc::now().timestamp_micros()));
        fs::create_dir(&dir).unwrap();
        for ext in ["png", "webp"] {
            let path = dir.join(format!("YeahShot_20261214_010203.{ext}"));
            let save = |v| write_rgba_by_settings(path.clone(), &[v, 7, 123, 97], 1, 1, "jpg", 90, true).unwrap();
            let paths = [save(1), save(2), save(3)];
            assert_eq!(paths[0], path);
            for (i, file) in paths.into_iter().enumerate() {
                let img = image::open(&file).unwrap().into_rgba8();
                assert_eq!(img.into_raw(), [i as u8 + 1, 7, 123, 97]);
                fs::remove_file(file).unwrap();
            }
        }
        fs::remove_dir(dir).unwrap();
    }
}

#[cfg(test)]
mod v29_collage_tests {
    #[test]
    fn batch_png_preserves_order_history_and_privacy() {
        let dir = std::env::temp_dir().join(format!(
            "ys-tray-{}-{}",
            std::process::id(),
            Utc::now().timestamp_micros()
        ));
        let photos = dir.join("photos");
        let root = dir.join("history");
        let store = HistoryStore::open_at(root.clone());
        let clips: Vec<_> = (0..3u8)
            .map(|n| {
                let rgba = vec![n, 60, 120, 255];
                Arc::new(StagedClipEntry {
                    id: n.to_string(),
                    depth: 1,
                    width: 1,
                    height: 1,
                    is_collage: n == 0,
                    created_label: String::new(),
                    png_bytes: encode_rgba_to_png_bytes(&rgba, 1, 1).unwrap(),
                    rgba,
                })
            })
            .collect();
        let out = save_staged_batch(&clips, &photos.to_string_lossy(), Some(&store), 200, 30);
        assert_eq!((out.saved, out.indexed, out.failed.len()), (3, 3, 0));
        let (items, _) = store.query(None, "", false, 10);
        assert_eq!(items.len(), 3);
        for (i, item) in items.iter().enumerate() {
            assert_eq!(fs::read(&item.saved_path).unwrap(), clips[i].png_bytes);
        }
        let private = save_staged_batch(&clips, &photos.to_string_lossy(), None, 200, 30);
        assert_eq!((private.saved, private.indexed), (3, 0));
        assert_eq!(fs::read_dir(&photos).unwrap().count(), 6);
        let failed = save_staged_batch(&clips, &items[0].saved_path, Some(&store), 200, 30);
        assert_eq!((failed.saved, failed.failed.len()), (0, 3));
        assert_eq!(
            HistoryStore::open_at(root)
                .query(None, "", false, 10)
                .0
                .len(),
            3
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn results_never_evict_sources() {
        let mut clips = vec![];
        for i in 0..11 {
            insert_staged(&mut clips, Arc::new(StagedClipEntry{
                id:i.to_string(),is_collage:i>=8,depth:1,width:1,height:1,
                created_label:String::new(),rgba:vec![0;4],png_bytes:vec![],
            }));
        }
        assert_eq!(clips.len(),10);
        assert_eq!(clips[0].id,"10");
        assert!(clips[0].to_dto().is_collage);
        assert_eq!(clips.iter().filter(|c| !c.is_collage).count(),8);
    }
    use super::*;

    fn solid_clip(w: u32, h: u32, r: u8, g: u8, b: u8) -> (u32, u32, Vec<u8>) {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for px in buf.chunks_exact_mut(4) {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = 255;
        }
        (w, h, buf)
    }

    #[test]
    fn collage_preserves_alpha_and_centers_odd_gaps_in_both_directions() {
        let a = [1, 2, 3, 0];
        let b = [4, 5, 6, 200];
        let bg = [11, 18, 32, 255];
        for horizontal in [true, false] {
            let clips = [(1, 1, a.to_vec()), (4, 4, b.repeat(16))];
            let (w, h, data) = compose_collage_rgba(&clips, horizontal, false, 2, 1).unwrap();
            assert_eq!((w, h), if horizontal { (9, 6) } else { (6, 9) });
            for (i, pixel) in data.chunks_exact(4).enumerate() {
                let x = i as u32 % w;
                let y = i as u32 / w;
                let (u, v) = if horizontal { (x, y) } else { (y, x) };
                let expected = match (u, v) {
                    (1, 2) => a,
                    (4..=7, 1..=4) => b,
                    _ => bg,
                };
                assert_eq!(pixel, expected);
            }
        }
    }

    #[test]
    fn collage_rejects_bad_dimensions_and_overflow_before_allocation() {
        let clips = [solid_clip(2, 2, 1, 2, 3), solid_clip(2, 2, 4, 5, 6)];
        assert!(compose_collage_rgba(&clips, true, true, u32::MAX, 0).is_err());
        assert!(compose_collage_rgba(&clips, false, false, 1, u32::MAX).is_err());
        assert!(compose_collage_rgba(&[(2, 2, vec![0; 10])], false, false, 0, 0).is_err());
    }

    #[test]
    fn test_collage_aligns_to_max_width_vertical_and_max_height_horizontal() {
        let clips = vec![solid_clip(200, 100, 255, 0, 0), solid_clip(400, 120, 0, 255, 0)];

        // Vertical align_max: 200x100 scales proportionally to 400x200; total h = 200 + 120 + 16 + 32 = 368
        let (vw, vh, _) = compose_collage_rgba(&clips, false, true, 16, 16).expect("vertical ok");
        assert_eq!(vw, 400 + 32);
        assert_eq!(vh, 200 + 120 + 16 + 32);

        // Horizontal align_max: 200x100 scales proportionally to 240x120; total w = 240 + 400 + 16 + 32 = 688
        let (hw, hh, _) = compose_collage_rgba(&clips, true, true, 16, 16).expect("horizontal ok");
        assert_eq!(hw, 240 + 400 + 16 + 32);
        assert_eq!(hh, 120 + 32);
    }
}

// ============================================================================
pub mod text_task;

pub(crate) static LIGHT_UI: AtomicBool = AtomicBool::new(false);

#[tauri::command]
pub fn sync_appearance(window:tauri::WebviewWindow,light:bool,mode:Option<String>){
    if !matches!(window.label(), "settings" | "overlay" | "tray-menu" | "clipboard-popup" | "text-float" | "staged-tray")
        && !["pin-", "overlay-", "gif-hud-", "stitch-hud-"].iter().any(|prefix| window.label().starts_with(*prefix))
    {
        return;
    }
    // The tray can open before the first WebView, without access to localStorage.
    if window.label()=="settings" {
        if let Some(mode @ ("light" | "dark" | "auto")) = mode.as_deref() {
            let path = crate::storage::app_data_root().join("tray-theme");
            if std::fs::read_to_string(&path).ok().as_deref() != Some(mode) {
                let _ = std::fs::write(path,mode);
            }
        }
    }
    let changed=LIGHT_UI.swap(light,Ordering::Relaxed)!=light;
    for label in ["settings","search-popup"] {
        if let Some(w)=window.app_handle().get_webview_window(label){sync_titlebar(&w);}
    }
    #[cfg(windows)]
    if changed {let _=window.run_on_main_thread(crate::pin::paper::update_theme);}
}

pub(crate) fn sync_titlebar(win:&tauri::WebviewWindow) {
    #[cfg(windows)]
    if let Ok(raw)=win.hwnd(){
        use windows::Win32::{Foundation::HWND,Graphics::Dwm::{DwmSetWindowAttribute,DWMWINDOWATTRIBUTE}};
        let light=LIGHT_UI.load(Ordering::Relaxed);
        let (base,ink)=if light{(0x00faf9f8,0x001f1c19)}else{(0x00232322,0x00f6f5f4)};
        for (id,value) in [(20,(!light) as u32),(34,base),(35,base),(36,ink)]{
            unsafe { let _=DwmSetWindowAttribute(HWND(raw.0),DWMWINDOWATTRIBUTE(id),(&value as *const u32).cast(),4); }
        }
    }
}

pub(crate) fn show_clipboard_pin(app:&AppHandle,data:Arc<PinData>)->Result<(),String>{
    let id=NEXT_PIN_ID.fetch_add(1,Ordering::Relaxed);
    let label=format!("pin-{id}");
    let ratio=(960./data.width as f64).min(680./data.height as f64).min(1.);
    let size=((data.width as f64*ratio+48.).max(260.),data.height as f64*ratio+120.);
    let state=app.state::<AppState>();
    let mut pin=Arc::unwrap_or_clone(data);
    pin.id=label.clone();
    state.pins.write().insert(label.clone(),Arc::new(pin));
    let win=WebviewWindowBuilder::new(app,&label,WebviewUrl::App("pin.html".into()))
        .title("YeahShot Pin").decorations(false).transparent(true).always_on_top(true)
        .skip_taskbar(true).shadow(false).visible(false).center().inner_size(size.0,size.1)
        .build().inspect_err(|_|{state.pins.write().remove(&label);}).map_err(|e|e.to_string())?;
    disable_dwm_window_chrome(&win);
    win.show().map_err(|e|e.to_string())
}
