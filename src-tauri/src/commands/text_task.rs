use super::*;
use std::sync::atomic::{AtomicBool, AtomicIsize};

fn window_handle(w: &tauri::WebviewWindow) -> isize {
    #[cfg(windows)]
    {
        w.hwnd().map(|h| h.0 as isize).unwrap_or(0)
    }
    #[cfg(not(windows))]
    {
        let _ = w;
        0
    }
}

fn clamp_logical_size(w: u32, h: u32) -> (u32, u32) {
    (w.clamp(360, 1100), h.clamp(320, 920))
}

pub(super) fn resolve_physical_rect(
    req_w: u32,
    req_h: u32,
    anchor_x: Option<i32>,
    anchor_y: Option<i32>,
    mon: Option<(i32, i32, u32, u32, f32)>,
) -> (i32, i32, u32, u32) {
    let (rw, rh) = clamp_logical_size(req_w, req_h);
    if let Some((mx, my, mw, mh, scale_factor)) = mon {
        let sf = scale_factor.max(1.0);
        let pw = ((rw as f32) * sf).round() as u32;
        let ph = ((rh as f32) * sf).round() as u32;
        let max_w = ((mw as f32) * 0.85) as u32;
        let max_h = ((mh as f32) * 0.85) as u32;
        let min_w = (360.0 * sf).round() as u32;
        let min_h = (320.0 * sf).round() as u32;
        let clamped_w = pw.min(max_w).max(min_w.min(max_w).max(360.min(mw)));
        let clamped_h = ph.min(max_h).max(min_h.min(max_h).max(280.min(mh)));
        let px = anchor_x
            .unwrap_or(mx + (mw as i32 - clamped_w as i32) / 2)
            .clamp(
                mx + 12,
                (mx + mw as i32 - clamped_w as i32 - 12).max(mx + 12),
            );
        let py = anchor_y
            .unwrap_or(my + (mh as i32 - clamped_h as i32) / 2)
            .clamp(
                my + 12,
                (my + mh as i32 - clamped_h as i32 - 12).max(my + 12),
            );
        (px, py, clamped_w, clamped_h)
    } else {
        (anchor_x.unwrap_or(160), anchor_y.unwrap_or(120), rw, rh)
    }
}

fn preferred_logical_size(state: &AppState) -> (u32, u32) {
    if let Some((w, h)) = *state.text.saved_size.read() {
        return clamp_logical_size(w, h);
    }
    if let Some((w, h)) = state.settings.read().text_window_size {
        return clamp_logical_size(w, h);
    }
    (480, 400)
}

pub fn remember_window_size(app: &AppHandle, logical_w: u32, logical_h: u32) {
    if logical_w < 360 || logical_h < 320 {
        return;
    }
    let clamped = clamp_logical_size(logical_w, logical_h);
    let state = app.state::<AppState>();
    let mut slot = state.text.saved_size.write();
    if *slot != Some(clamped) {
        *slot = Some(clamped);
        state.text.size_dirty.store(true, Ordering::Release);
    }
}

fn flush_saved_size(state: &AppState) {
    if !state.text.size_dirty.swap(false, Ordering::AcqRel) {
        return;
    }
    let Some(sz) = *state.text.saved_size.read() else {
        return;
    };
    let snapshot = {
        let mut s = state.settings.write();
        if s.incognito_mode {
            return;
        }
        s.text_window_size = Some(sz);
        s.clone()
    };
    let _ = crate::storage::save_settings(&snapshot);
}

fn build_window(
    app: &AppHandle,
    x: Option<i32>,
    y: Option<i32>,
) -> Result<tauri::WebviewWindow, String> {
    let state = app.state::<AppState>();
    let (req_w, req_h) = preferred_logical_size(&state);
    let monitors = capture::list_monitors().unwrap_or_default();
    let (cx, cy) = capture::get_cursor_physical_pos();
    let host_mon = monitors
        .iter()
        .find(|m| {
            let rx = x.unwrap_or(cx);
            let ry = y.unwrap_or(cy);
            rx >= m.x && rx < m.x + m.width as i32 && ry >= m.y && ry < m.y + m.height as i32
        })
        .or_else(|| monitors.first());

    let (win_x, win_y, win_w, win_h) = resolve_physical_rect(
        req_w,
        req_h,
        x,
        y,
        host_mon.map(|m| (m.x, m.y, m.width, m.height, m.scale_factor)),
    );

    let win =
        WebviewWindowBuilder::new(app, "text-float", WebviewUrl::App("text_float.html".into()))
            .title("YeahShot · 文字识别")
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(false)
            .shadow(false)
            .resizable(true)
            .visible(false)
            .focused(false)
            .min_inner_size(360., 320.)
            .inner_size(req_w as f64, req_h as f64)
            .build()
            .map_err(|e| format!("创建文本悬浮窗失败：{e}"))?;

    // Always disable DWM square chrome/border and avoid Win32 SetWindowCompositionAttribute Acrylic,
    // which paints a sharp 90-degree backdrop outside our 16px CSS rounded Liquid Glass shell.
    disable_dwm_window_chrome(&win);
    let _ = win.set_position(PhysicalPosition::new(win_x, win_y));
    let _ = win.set_size(PhysicalSize::new(win_w, win_h));
    Ok(win)
}

// Separate id namespace from capture sessions, exactly representable in JS.
static NEXT: AtomicU64 = AtomicU64::new(1 << 42);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    id: u64,
    width: u32,
    height: u32,
    translate: bool,
    repeat: bool,
    parent: Option<u64>,
    parent_has_work: bool,
    target_lang: String,
    prompt: String,
    glass_tier: String,
    align: bool,
    ai: bool,
    committed: bool,
    revision: u64,
    blocks: Vec<ParagraphBlock>,
    translations: HashMap<usize, String>,
    done: bool,
    visual: bool,
}

type Layout = Vec<(i32, i32, u32, u32)>;
fn layout() -> Layout {
    let mut l: Layout = capture::list_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| (m.x, m.y, m.width, m.height))
        .collect();
    l.sort();
    l
}

#[derive(Clone)]
struct Area(i32, i32, u32, u32, Layout);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QueuedAction {
    Capture(CaptureMode),
    Repeat,
}

struct Task {
    meta: Meta,
    frame: Arc<CapturedFrame>,
    area: Area,
    cancel: CancellationToken,
    revision: u64,
    recognized: Option<(String, Vec<ParagraphBlock>)>,
    translations: HashMap<usize, String>,
    done: bool,
    visual: bool,
}

impl Task {
    fn snapshot_meta(&self) -> Meta {
        let mut m = self.meta.clone();
        m.committed = true;
        m.revision = self.revision;
        m.blocks = self
            .recognized
            .as_ref()
            .map(|(_, b)| b.clone())
            .unwrap_or_default();
        m.translations = self.translations.clone();
        m.done = self.done;
        m.visual = self.visual;
        m
    }
}

#[derive(Default)]
pub struct Tasks {
    active: RwLock<Option<Task>>,
    pending: RwLock<Option<Meta>>,
    ack: AtomicU64,
    owner_hwnd: AtomicIsize,
    pending_dead: AtomicBool,
    saved_size: RwLock<Option<(u32, u32)>>,
    size_dirty: AtomicBool,
    last: RwLock<Option<Area>>,
    queued: RwLock<Option<QueuedAction>>,
    latest: AtomicU64,
    gate: tokio::sync::Mutex<()>,
}

impl Tasks {
    pub(super) fn frame(&self, id: u64) -> Option<Arc<CapturedFrame>> {
        self.active
            .read()
            .as_ref()
            .filter(|t| t.meta.id == id)
            .map(|t| t.frame.clone())
    }

    pub(super) fn begin_ocr(
        &self,
        id: u64,
        revision: Option<u64>,
    ) -> Result<(Arc<CapturedFrame>, u64, CancellationToken), String> {
        let mut active = self.active.write();
        let t = active
            .as_mut()
            .filter(|t| t.meta.id == id)
            .ok_or("任务已更新")?;
        let next_rev = match revision {
            Some(r) if r > t.revision => r,
            Some(_) => return Err("任务已更新".into()),
            None if t.revision == 0 => 1,
            None => return Err("任务已更新".into()),
        };
        t.cancel.cancel();
        t.cancel = CancellationToken::new();
        t.revision = next_rev;
        Ok((t.frame.clone(), next_rev, t.cancel.clone()))
    }

    pub(super) fn translate(
        &self,
        id: u64,
        revision: u64,
    ) -> Result<(Arc<CapturedFrame>, CancellationToken), String> {
        let mut active = self.active.write();
        let t = active
            .as_mut()
            .filter(|t| t.meta.id == id && t.revision < revision)
            .ok_or("任务已更新")?;
        t.cancel.cancel();
        t.cancel = CancellationToken::new();
        t.revision = revision;
        t.done = false;
        *self.last.write() = Some(t.area.clone());
        Ok((t.frame.clone(), t.cancel.clone()))
    }

    pub(super) fn remember(&self, id: u64, revision: u64, engine: &str, blocks: &[ParagraphBlock]) {
        if blocks.is_empty() {
            return;
        }
        if let Some(t) = self
            .active
            .write()
            .as_mut()
            .filter(|t| t.meta.id == id && t.revision == revision && !t.cancel.is_cancelled())
        {
            t.recognized = Some((engine.to_owned(), blocks.to_vec()));
        }
    }

    pub(super) fn record_translation_done(
        &self,
        id: u64,
        revision: u64,
        blocks: Vec<ParagraphBlock>,
        translations: HashMap<usize, String>,
        visual: bool,
    ) {
        if let Some(t) = self
            .active
            .write()
            .as_mut()
            .filter(|t| t.meta.id == id && t.revision == revision && !t.cancel.is_cancelled())
        {
            if visual && !blocks.is_empty() {
                // Keep VLM block for snapshot hydration without overwriting OCR cache for non-VLM reuse.
                t.meta.blocks = blocks;
            }
            t.translations = translations;
            t.done = true;
            t.visual = visual;
        }
    }

    pub(super) fn recognized(&self, id: u64) -> Option<(String, Vec<ParagraphBlock>)> {
        self.active
            .read()
            .as_ref()
            .filter(|t| t.meta.id == id)?
            .recognized
            .clone()
    }

    pub(super) fn remember_area(&self, x: i32, y: i32, width: u32, height: u32) {
        *self.last.write() = Some(Area(x, y, width, height, layout()));
    }

    pub(super) fn destroyed(&self) {
        self.destroyed_handle(None);
    }

    pub(super) fn destroyed_handle(&self, handle: Option<isize>) {
        if let Some(h) = handle {
            if h != 0 {
                let owner = self.owner_hwnd.load(Ordering::Acquire);
                if owner != 0 && owner != h {
                    // Late Destroyed event from a replaced window instance: ignore.
                    return;
                }
            }
        }
        self.owner_hwnd.store(0, Ordering::Release);
        self.pending_dead.store(true, Ordering::Release);
        self.pending.write().take();
        *self.queued.write() = None;
        if let Some(t) = self.active.write().take() {
            t.cancel.cancel()
        }
    }
}

#[tauri::command]
pub async fn recheck_text(
    state: State<'_, AppState>,
    id: u64,
    revision: u64,
) -> Result<super::OcrSelectionResultDto, String> {
    let (frame, cancel) = {
        let mut current = state.text.active.write();
        let t = current
            .as_mut()
            .filter(|t| t.meta.id == id && t.revision < revision)
            .ok_or("任务已更新")?;
        t.cancel.cancel();
        t.cancel = CancellationToken::new();
        t.revision = revision;
        // Clear previous cache before fresh OCR so empty/failed re-OCR never resurrects stale text.
        t.recognized = None;
        t.translations.clear();
        t.done = false;
        t.visual = false;
        (t.frame.clone(), t.cancel.clone())
    };
    let (width, height) = (frame.width, frame.height);
    let start = Instant::now();
    let (engine_name, blocks) = tokio::task::spawn_blocking(move || {
        ocr::SelectionCache::default().recognize([0, 0, width, height], &frame.rgba, width, height)
    })
    .await
    .map_err(|e| e.to_string())??;
    if cancel.is_cancelled() {
        return Err("任务已切换".into());
    }
    let mut active = state.text.active.write();
    let t = active
        .as_mut()
        .filter(|t| t.meta.id == id && t.revision == revision)
        .ok_or("任务已切换")?;
    if !blocks.is_empty() {
        t.recognized = Some((engine_name.clone(), blocks.clone()));
    } else {
        t.recognized = None;
    }
    Ok(super::OcrSelectionResultDto {
        blocks,
        engine_name,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

#[tauri::command]
pub fn update_text_blocks(
    state: State<'_, AppState>,
    id: u64,
    blocks: Vec<ParagraphBlock>,
) -> Result<(), String> {
    let mut active = state.text.active.write();
    let t = active
        .as_mut()
        .filter(|t| t.meta.id == id)
        .ok_or("任务已切换")?;
    let engine = t
        .recognized
        .as_ref()
        .map(|(e, _)| e.clone())
        .unwrap_or_else(|| "Edited".to_string());
    t.recognized = Some((engine, blocks));
    t.translations.clear();
    t.done = false;
    Ok(())
}

#[tauri::command]
pub fn spans(text: String) -> Vec<segment::TokenSpan> {
    segment::spans(&text)
}

#[tauri::command]
pub fn pending_text(state: State<'_, AppState>) -> Option<Meta> {
    state
        .text
        .pending
        .read()
        .clone()
        .or_else(|| state.text.active.read().as_ref().map(Task::snapshot_meta))
}

#[tauri::command]
pub fn ack_text(state: State<'_, AppState>, id: u64) -> bool {
    if state
        .text
        .pending
        .read()
        .as_ref()
        .is_some_and(|m| m.id == id)
    {
        state.text.ack.store(id, Ordering::Release)
    }
    state.text.frame(id).is_some()
}

#[tauri::command]
pub async fn text_image(
    state: State<'_, AppState>,
    id: u64,
) -> Result<tauri::ipc::Response, String> {
    let frame = state.text.frame(id).ok_or("任务已更新")?;
    let bytes = tokio::task::spawn_blocking(move || {
        encode_rgba_to_png_bytes(&frame.rgba, frame.width, frame.height)
    })
    .await
    .map_err(|e| e.to_string())?
    .ok_or("图片编码失败")?;
    Ok(tauri::ipc::Response::new(bytes))
}

fn notify(app: &AppHandle, msg: &str) {
    if let Some(w) = app.get_webview_window("text-float") {
        let _ = w.emit("text-notice", msg);
    }
}

fn discard_suspended_parent(app: &AppHandle, state: &AppState, pid: u64) {
    let _ = close_layer(state, pid, None);
    conceal_overlay_session(app, Some(pid));
    idle::hidden(app, idle::Surface::Overlay);
    if let Some(t) = state.text.active.write().as_mut() {
        t.meta.parent = None;
        t.meta.parent_has_work = false;
    }
}

pub(super) fn defer_capture(app: &AppHandle, mode: CaptureMode) -> bool {
    let state = app.state::<AppState>();
    let suspended = state
        .text
        .active
        .read()
        .as_ref()
        .and_then(|t| t.meta.parent.map(|pid| (pid, t.meta.parent_has_work)));
    let Some((pid, has_work)) = suspended else {
        return false;
    };
    if !has_work
        || export_frame(&state, pid).is_err()
        || app.get_webview_window("text-float").is_none()
    {
        discard_suspended_parent(app, &state, pid);
        return false;
    }
    *state.text.queued.write() = Some(QueuedAction::Capture(mode));
    if let Some(w) = app.get_webview_window("text-float") {
        let _ = w.unminimize();
        let _ = w.emit("text-confirm", true);
    }
    true
}

#[tauri::command]
pub async fn finish_text(
    app: AppHandle,
    state: State<'_, AppState>,
    id: u64,
    action: String,
) -> Result<(), String> {
    let next_action = {
        let _lock = state.text.gate.lock().await;
        let (parent, has_work) = {
            let active = state.text.active.read();
            let t = active
                .as_ref()
                .filter(|t| t.meta.id == id)
                .ok_or("任务已切换")?;
            (t.meta.parent, t.meta.parent_has_work)
        };
        let queued = state.text.queued.write().take();
        if action == "cancel" {
            return Ok(());
        }
        if let Some(pid) = parent {
            if action == "resume" {
                let frame = export_frame(&state, pid)?;
                let w = app.get_webview_window("overlay").ok_or("无法恢复截图")?;
                show_spanning_overlay(
                    &w,
                    frame.origin_x,
                    frame.origin_y,
                    frame.width,
                    frame.height,
                )?;
            } else if action == "discard"
                || action == "discard_and_continue"
                || (action == "close" && !has_work)
            {
                cancel_capture(app.clone(), state.clone(), pid);
            } else {
                return Err("请先确认是否结束上层截图".into());
            }
        }
        flush_saved_size(&state);
        state.text.destroyed();
        if let Some(w) = app.get_webview_window("text-float") {
            let _ = w.destroy();
        }
        if action == "resume" {
            if let Some(overlay) = app.get_webview_window("overlay") {
                let _ = overlay.set_focus();
            }
        }
        // Only "discard_and_continue" runs a queued capture/repeat; explicit close ("discard") never does.
        if action == "discard_and_continue" {
            queued
        } else {
            None
        }
    };
    // Gate lock is released before triggering follow-up capture/repeat to prevent reentrancy deadlock.
    match next_action {
        Some(QueuedAction::Capture(mode)) => trigger_capture(&app, mode)?,
        Some(QueuedAction::Repeat) => repeat(&app)?,
        None => {}
    }
    Ok(())
}

#[tauri::command]
pub async fn start_text_task(
    app: AppHandle,
    session_id: u64,
    parent: Option<u64>,
    parent_has_work: Option<bool>,
    rect: PhysicalRect,
    translate: bool,
    initial_blocks: Option<Vec<ParagraphBlock>>,
    initial_translations: Option<HashMap<usize, String>>,
    initial_visual: Option<bool>,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let f = export_frame(&state, session_id)?;
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    state.text.latest.store(id, Ordering::Release);
    let PhysicalRect {
        x,
        y,
        width,
        height,
    } = rect;
    let area = Area(
        f.origin_x + x as i32,
        f.origin_y + y as i32,
        width,
        height,
        layout(),
    );
    let (cw, ch, pixels) = capture::crop_rgba(&f, x, y, width, height)?;
    if (cw, ch) != (width, height) {
        return Err("选区越界，请重新框选".into());
    }
    drop(f);
    let preloaded = initial_blocks
        .filter(|b| !b.is_empty())
        .map(|b| (b, initial_translations.unwrap_or_default(), initial_visual.unwrap_or(false)));
    handoff(
        &app,
        id,
        Some(session_id),
        parent,
        parent.is_some() && parent_has_work.unwrap_or(true),
        translate,
        area,
        pixels,
        preloaded,
    )
    .await
}

pub async fn start_from_rgba(
    app: &AppHandle,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    translate: bool,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    state.text.latest.store(id, Ordering::Release);
    let (cx, cy) = crate::capture::get_cursor_physical_pos();
    let area = Area(cx, cy, width, height, layout());
    handoff(app, id, None, None, false, translate, area, rgba, None).await
}

async fn handoff(
    app: &AppHandle,
    id: u64,
    source: Option<u64>,
    parent: Option<u64>,
    parent_has_work: bool,
    translate: bool,
    area: Area,
    rgba: Vec<u8>,
    preloaded: Option<(Vec<ParagraphBlock>, HashMap<usize, String>, bool)>,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let tasks = &state.text;
    let _lock = tasks.gate.lock().await;
    let Area(x, y, width, height, _) = area;
    let (init_blocks, init_tr, init_done, init_visual, init_rev) = match preloaded {
        Some((blocks, tr, visual)) => {
            let done = !tr.is_empty();
            (blocks, tr, done, visual, 1u64)
        }
        None => (Vec::new(), HashMap::new(), false, false, 0u64),
    };
    let meta = {
        let s = state.settings.read();
        Meta {
            id,
            width,
            height,
            translate,
            repeat: source.is_none(),
            parent,
            parent_has_work,
            target_lang: s.target_lang.clone(),
            prompt: s.prompt_template_id.clone(),
            glass_tier: s.glass_tier.clone(),
            align: s.ai_phrase_align,
            ai: s.provider_id != "builtin_free",
            committed: false,
            revision: init_rev,
            blocks: init_blocks.clone(),
            translations: init_tr.clone(),
            done: init_done,
            visual: init_visual,
        }
    };
    let frame = Arc::new(CapturedFrame {
        id,
        origin_x: x,
        origin_y: y,
        width,
        height,
        primary_scale: 1.,
        rgba,
        scan: Default::default(),
        selection_cache: Default::default(),
    });
    if tasks.latest.load(Ordering::Acquire) != id {
        return Err("任务已切换".into());
    }
    let old = app.get_webview_window("text-float");
    let (pref_w, pref_h) = preferred_logical_size(&state);
    let mut anchor = (x, y + height as i32 + 12);
    if let Ok(monitors) = capture::list_monitors() {
        if let Some(m) = monitors
            .iter()
            .find(|m| x >= m.x && x < m.x + m.width as i32 && y >= m.y && y < m.y + m.height as i32)
        {
            let h = ((pref_h as f32) * m.scale_factor).min(m.height as f32 * 0.85) as i32;
            let w = ((pref_w as f32) * m.scale_factor).min(m.width as f32 * 0.85) as i32;
            if anchor.1 + h > m.y + m.height as i32 {
                anchor = if y - h - 12 >= m.y {
                    (x, y - h - 12)
                } else if x + width as i32 + w + 12 < m.x + m.width as i32 {
                    (x + width as i32 + 12, y)
                } else {
                    ((x - w - 12).max(m.x), y)
                };
            }
        }
    }
    tasks.pending_dead.store(false, Ordering::Release);
    *tasks.pending.write() = Some(meta.clone());
    let window = match old
        .clone()
        .map(Ok)
        .unwrap_or_else(|| build_window(app, Some(anchor.0), Some(anchor.1)))
    {
        Ok(w) => w,
        Err(e) => {
            tasks.pending.write().take();
            return Err(e);
        }
    };
    let hwnd = window_handle(&window);
    if hwnd != 0 {
        tasks.owner_hwnd.store(hwnd, Ordering::Release);
    }
    let _ = window.emit("text-prepare", &meta);
    let until = Instant::now() + std::time::Duration::from_secs(3);
    while tasks.ack.load(Ordering::Acquire) != id
        && !tasks.pending_dead.load(Ordering::Acquire)
        && Instant::now() < until
        && tasks.latest.load(Ordering::Acquire) == id
    {
        #[cfg(windows)]
        if window.hwnd().is_err() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(8)).await;
    }
    let still_alive = !tasks.pending_dead.load(Ordering::Acquire) && {
        #[cfg(windows)]
        {
            window.hwnd().is_ok()
        }
        #[cfg(not(windows))]
        {
            true
        }
    };
    let valid = still_alive
        && tasks.latest.load(Ordering::Acquire) == id
        && tasks.ack.load(Ordering::Acquire) == id
        && source.map_or_else(
            || state.active_frame.read().is_none(),
            |sid| {
                state
                    .active_frame
                    .read()
                    .as_ref()
                    .is_some_and(|f| f.id == sid)
            },
        );
    if !valid
        || (if source.is_some() {
            let _ = window.unminimize();
            crate::glass::prepare(&window);window.show().map_err(|e| e.to_string())
        } else {
            crate::glass::prepare(&window);show_without_activation(&window)
        })
        .is_err()
    {
        tasks.pending.write().take();
        if old.is_none() {
            let _ = window.destroy();
        }
        return Err("结果窗口未就绪，请重试".into());
    }
    if let Some(sid) = source {
        if !close_layer(&state, sid, parent) {
            tasks.pending.write().take();
            return Err("截图已切换".into());
        }
        if parent.is_some() {
            if let Some(w) = app.get_webview_window("overlay") {
                let _ = {crate::glass::release(w.label());let _=w.emit_to(w.label(), "glass-reset",());w.hide()};
            }
        } else {
            conceal_overlay_session(app, Some(sid));
            idle::hidden(app, idle::Surface::Overlay);
            show_staged_tray_if_non_empty(app);
        }
    }
    if translate {
        *tasks.last.write() = Some(area.clone());
    }
    let mut committed_meta = meta;
    committed_meta.committed = true;
    let task = Task {
        frame,
        area,
        meta: committed_meta.clone(),
        recognized: if init_blocks.is_empty() || init_visual {
            None
        } else {
            Some(("PP-OCR".to_string(), init_blocks))
        },
        translations: init_tr,
        done: init_done,
        visual: init_visual,
        revision: init_rev,
        cancel: CancellationToken::new(),
    };
    if let Some(old_task) = tasks.active.write().replace(task) {
        old_task.cancel.cancel()
    }
    tasks.pending.write().take();
    let _ = window.set_title(if translate {
        "YeahShot · 翻译"
    } else {
        "YeahShot · 文字识别"
    });
    if source.is_some() {
        let _ = window.set_focus();
    }
    if let Err(e) = window.emit("text-commit", &committed_meta) {
        // Task is already committed in `tasks.active`; retry emit once, else let frontend fallback poll recover.
        if window.emit("text-commit", &committed_meta).is_err() {
            return Err(format!("结果窗口通信中断：{e}"));
        }
    }
    Ok(())
}

struct Restore(Option<tauri::WebviewWindow>);
impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(w) = self.0.take() {
            let _ = show_without_activation(&w);
        }
    }
}

fn show_without_activation(w: &tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE},
        };
        let h = w.hwnd().map_err(|e| e.to_string())?;
        unsafe {
            let _ = ShowWindow(HWND(h.0 as _), SW_SHOWNOACTIVATE);
        }
        Ok(())
    }
    #[cfg(not(windows))]
    w.show().map_err(|e| e.to_string())
}

fn grab(app: &AppHandle, a: &Area) -> Result<Vec<u8>, String> {
    let Area(x, y, width, height, _) = *a;
    let mut restore = Restore(None);
    if let Some(w) = app.get_webview_window("text-float") {
        let visible = w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false);
        if visible {
            let p = w.outer_position().map_err(|e| e.to_string())?;
            let s = w.outer_size().map_err(|e| e.to_string())?;
            if p.x < x + width as i32
                && p.y < y + height as i32
                && x < p.x + s.width as i32
                && y < p.y + s.height as i32
            {
                {crate::glass::release(w.label());w.hide()}.map_err(|e| e.to_string())?;
                restore.0 = Some(w.clone());
                #[cfg(windows)]
                unsafe {
                    windows::Win32::Graphics::Dwm::DwmFlush()
                        .map_err(|_| "请移开结果窗口后重试")?;
                }
                if w.is_visible().unwrap_or(true) {
                    return Err("请移开结果窗口后重试".into());
                }
            }
        }
    }
    capture::capture_region_rgba(x, y, width, height)
}

pub(super) fn repeat(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    if state.active_frame.read().is_some() {
        let suspended = state
            .text
            .active
            .read()
            .as_ref()
            .and_then(|t| t.meta.parent.map(|pid| (pid, t.meta.parent_has_work)));
        if let Some((pid, has_work)) = suspended {
            if !has_work {
                discard_suspended_parent(app, &state, pid);
            } else {
                *state.text.queued.write() = Some(QueuedAction::Repeat);
                if let Some(w) = app.get_webview_window("text-float") {
                    let _ = w.unminimize();
                    let _ = w.emit("text-confirm", true);
                }
                return Ok(());
            }
        } else {
            notify(app, "请先结束当前截图");
            return Ok(());
        }
    }
    let area = state.text.last.read().clone();
    let Some(a) = area else {
        return trigger_capture_with_rect(app, CaptureMode::Translate, None);
    };
    if a.4.is_empty() || a.4 != layout() {
        notify(app, "显示器布局已变化，请重新框选");
        return trigger_capture_with_rect(app, CaptureMode::Translate, None);
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    state.text.latest.store(id, Ordering::Release);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = async {
            let state = app.state::<AppState>();
            let lock = state.text.gate.lock().await;
            if state.text.latest.load(Ordering::Acquire) != id {
                return Ok(());
            }
            let pixels = grab(&app, &a)?;
            drop(lock);
            handoff(&app, id, None, None, false, true, a, pixels, None).await
        }
        .await;
        if let Err(e) = result {
            notify(&app, &e)
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_meta(id: u64) -> Meta {
        Meta {
            id,
            width: 1,
            height: 1,
            translate: false,
            repeat: false,
            parent: None,
            parent_has_work: false,
            target_lang: "auto".into(),
            prompt: "general".into(),
            glass_tier: "L2".into(),
            align: false,
            ai: false,
            committed: true,
            revision: 0,
            blocks: Vec::new(),
            translations: HashMap::new(),
            done: false,
            visual: false,
        }
    }

    fn sample_frame(id: u64) -> Arc<CapturedFrame> {
        Arc::new(CapturedFrame {
            id,
            origin_x: -1200,
            origin_y: 80,
            width: 1,
            height: 1,
            primary_scale: 1.,
            rgba: vec![0; 4],
            scan: Default::default(),
            selection_cache: Default::default(),
        })
    }

    fn sample_block(id: usize, raw: &str) -> ParagraphBlock {
        ParagraphBlock {
            id,
            x: 0.0,
            y: 0.0,
            width: 20.0,
            height: 14.0,
            font_size_px: 12.0,
            font_weight: 400,
            avg_line_height_px: 14.0,
            line_count: 1,
            raw_text: raw.to_string(),
            bg_color: "#000000".into(),
            text_color: "#FFFFFF".into(),
            is_complex_bg: false,
        }
    }

    #[test]
    fn late_request_cannot_cancel_new_translation_or_change_repeat_region() {
        let tasks = Tasks::default();
        let id = 1 << 42;
        let frame = sample_frame(id);
        let weak = Arc::downgrade(&frame);
        *tasks.active.write() = Some(Task {
            meta: sample_meta(id),
            frame,
            area: Area(-1200, 80, 1, 1, vec![(-1920, 0, 1920, 1080)]),
            cancel: CancellationToken::new(),
            revision: 0,
            recognized: None,
            translations: HashMap::new(),
            done: false,
            visual: false,
        });
        let (_, first) = tasks.translate(id, 1).unwrap();
        let (_, next) = tasks.translate(id, 2).unwrap();
        assert!(first.is_cancelled());
        assert!(tasks.translate(id, 1).is_err());
        assert!(tasks.translate(id + 1, 3).is_err());
        assert!(!next.is_cancelled());
        assert_eq!(tasks.last.read().as_ref().unwrap().0, -1200);
        tasks.destroyed();
        assert!(next.is_cancelled());
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn stale_window_destroyed_does_not_clear_replacement_task() {
        let tasks = Tasks::default();
        let id = (1 << 42) + 7;
        tasks.owner_hwnd.store(2002, Ordering::Release);
        *tasks.active.write() = Some(Task {
            meta: sample_meta(id),
            frame: sample_frame(id),
            area: Area(0, 0, 1, 1, vec![]),
            cancel: CancellationToken::new(),
            revision: 1,
            recognized: None,
            translations: HashMap::new(),
            done: false,
            visual: false,
        });
        // Old window instance (1001) destroyed late must NOT wipe active task owned by 2002.
        tasks.destroyed_handle(Some(1001));
        assert!(tasks.frame(id).is_some());
        assert_eq!(tasks.owner_hwnd.load(Ordering::Acquire), 2002);
        // Matching window instance (2002) properly cleans up.
        tasks.destroyed_handle(Some(2002));
        assert!(tasks.frame(id).is_none());
        assert_eq!(tasks.owner_hwnd.load(Ordering::Acquire), 0);
    }

    #[test]
    fn stale_ocr_callback_cannot_overwrite_newer_revision_and_snapshot_hydrates() {
        let tasks = Tasks::default();
        let id = (1 << 42) + 9;
        *tasks.active.write() = Some(Task {
            meta: sample_meta(id),
            frame: sample_frame(id),
            area: Area(0, 0, 1, 1, vec![]),
            cancel: CancellationToken::new(),
            revision: 0,
            recognized: None,
            translations: HashMap::new(),
            done: false,
            visual: false,
        });
        let (_, rev1, c1) = tasks.begin_ocr(id, Some(1)).unwrap();
        let (_, c2) = tasks.translate(id, 2).unwrap();
        assert!(c1.is_cancelled());
        assert!(!c2.is_cancelled());

        // Late OCR from rev1 must be ignored.
        tasks.remember(id, rev1, "old", &[sample_block(1, "stale")]);
        assert!(tasks.recognized(id).is_none());

        // Current rev2 writes cache and completed translation snapshot for reload hydration.
        let b2 = vec![sample_block(1, "fresh")];
        tasks.remember(id, 2, "new", &b2);
        let mut tr = HashMap::new();
        tr.insert(1usize, "新译文".to_string());
        tasks.record_translation_done(id, 2, b2, tr, false);

        let snap = tasks.active.read().as_ref().unwrap().snapshot_meta();
        assert!(snap.committed);
        assert_eq!(snap.revision, 2);
        assert!(snap.done);
        assert_eq!(snap.blocks[0].raw_text, "fresh");
        assert_eq!(snap.translations.get(&1).map(String::as_str), Some("新译文"));
    }

    #[test]
    fn remembered_window_size_clamps_to_monitor_work_area_and_dpi() {
        // 720x540 logical on 150% DPI 1920x1080 monitor -> 1080x810 physical, stays inside bounds
        let (x, y, w, h) = resolve_physical_rect(720, 540, Some(100), Some(100), Some((0, 0, 1920, 1080, 1.5)));
        assert_eq!((w, h), (1080, 810));
        assert!(x >= 12 && x + w as i32 <= 1920 - 12);
        assert!(y >= 12 && y + h as i32 <= 1080 - 12);

        // Oversized saved 1000x800 on small 1280x720 125% screen -> safely clamped to 85% work area
        let (x2, y2, w2, h2) = resolve_physical_rect(1000, 800, Some(-1200), Some(600), Some((-1280, 0, 1280, 720, 1.25)));
        assert!(w2 <= (1280.0 * 0.85) as u32);
        assert!(h2 <= (720.0 * 0.85) as u32);
        assert!(x2 >= -1280 + 12 && x2 + w2 as i32 <= -12);
        assert!(y2 >= 12 && y2 + h2 as i32 <= 720 - 12);
    }
}
