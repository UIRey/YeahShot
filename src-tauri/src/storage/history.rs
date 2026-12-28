use crate::storage::app_data_root;
use chrono::{Local, Utc};
use image::imageops::FilterType;
use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

static HISTORY_SEQ: AtomicU64 = AtomicU64::new(1);

/// Maximum in-flight queued screenshot history tasks before bounded backpressure engages.
const MAX_QUEUED_TASKS: usize = 6;
/// Maximum queued pixel/PNG byte budget (~160 MiB) to bound peak RAM under rapid 4K bursts.
const MAX_QUEUED_BYTES: usize = 160 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryKind {
    Translate,
    Screenshot,
    Gif,
    Color,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryItem {
    pub id: String,
    pub kind: HistoryKind,
    pub created_at: i64,
    pub created_label: String,
    pub favorite: bool,
    /// Translation fields
    #[serde(default)]
    pub source_text: String,
    #[serde(default)]
    pub translated_text: String,
    #[serde(default)]
    pub target_lang: String,
    #[serde(default)]
    pub engine_label: String,
    /// Screenshot / image fields
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub saved_path: String,
    #[serde(default)]
    pub thumb_file: String,
    /// Color picker fields
    #[serde(default)]
    pub color_hex: String,
    #[serde(default)]
    pub color_rgb: String,
    #[serde(default)]
    pub color_hsl: String,
    #[serde(default)]
    pub color_oklch: String,
    #[serde(default)]
    pub contrast_white: String,
    #[serde(default)]
    pub contrast_black: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryStats {
    pub total_count: usize,
    pub translate_count: usize,
    pub screenshot_count: usize,
    pub gif_count: usize,
    pub color_count: usize,
    pub favorite_count: usize,
    pub storage_bytes: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct HistoryIndex {
    items: Vec<HistoryItem>,
}

enum HistoryJob {
    Screenshot(QueuedScreenshotTask),
    Gif(Box<QueuedGif>),
    Clear(bool, std::sync::mpsc::Sender<bool>),
}

struct QueuedGif {
    item: HistoryItem,
    first: Option<Arc<Vec<u8>>>,
    max_mb: u32,
    retention_days: u32,
}

impl QueuedGif {
    fn byte_cost(&self) -> usize {
        self.first.as_ref().map_or(0, |pixels| pixels.len())
    }
    fn persist(mut self, core: &HistoryCore) {
        if let Some(pixels) = self.first.take() {
            self.item.thumb_file = core.save_thumbnail_jpeg(
                &self.item.id, &pixels, self.item.width, self.item.height,
            );
        }
        core.insert_and_prune(self.item, self.max_mb, self.retention_days);
    }
}

struct QueuedScreenshotTask {
    id: String,
    created_at: i64,
    created_label: String,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    saved_path: String,
    encoded_png: Option<Vec<u8>>,
    max_mb: u32,
    retention_days: u32,
    perf_session_id: Option<u64>,
    byte_cost: usize,
}

#[derive(Default)]
struct AsyncQueueState {
    tasks: VecDeque<HistoryJob>,
    queued_bytes: usize,
    worker_started: bool,
    worker_busy: bool,
    shutdown: bool,
}

struct AsyncHistoryQueue {
    state: Mutex<AsyncQueueState>,
    work_cv: Condvar,
    space_cv: Condvar,
    done_cv: Condvar,
}

impl Default for AsyncHistoryQueue {
    fn default() -> Self {
        Self {
            state: Mutex::new(AsyncQueueState::default()),
            work_cv: Condvar::new(),
            space_cv: Condvar::new(),
            done_cv: Condvar::new(),
        }
    }
}

struct HistoryCore {
    usage: Mutex<Option<u64>>,
    mu: Mutex<HistoryIndex>,
    thumbs_dir: PathBuf,
    originals_dir: PathBuf,
    index_path: PathBuf,
}

pub struct HistoryStore {
    core: Arc<HistoryCore>,
    queue: Arc<AsyncHistoryQueue>,
}

impl Drop for HistoryStore {
    fn drop(&mut self) {
        let should_flush = {
            let mut g = self.queue.state.lock();
            g.shutdown = true;
            self.queue.work_cv.notify_all();
            g.worker_started && (!g.tasks.is_empty() || g.worker_busy)
        };
        if should_flush {
            let _ = self.flush_pending(Duration::from_secs(3));
        }
    }
}

impl HistoryStore {
    pub fn open() -> Self {
        Self::open_at(app_data_root().join("history"))
    }

    pub(crate) fn open_at(root_dir: PathBuf) -> Self {
        let thumbs_dir = root_dir.join("thumbs");
        let originals_dir = root_dir.join("originals");
        let _ = fs::create_dir_all(&thumbs_dir);
        let _ = fs::create_dir_all(&originals_dir);
        let index_path = root_dir.join("index.json");

        let index = super::load_json(&index_path);

        Self {
            core: Arc::new(HistoryCore {
                usage: Mutex::new(None),
                mu: Mutex::new(index),
                thumbs_dir,
                originals_dir,
                index_path,
            }),
            queue: Arc::new(AsyncHistoryQueue::default()),
        }
    }

    fn next_id() -> String {
        let seq = HISTORY_SEQ.fetch_add(1, Ordering::Relaxed);
        format!("h-{}-{}", Utc::now().timestamp_millis(), seq)
    }

    /// Blocks until all currently queued background history persistence tasks finish (or `timeout` elapses).
    pub fn flush_pending(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = self.queue.state.lock();
        while !guard.tasks.is_empty() || guard.worker_busy {
            if !guard.worker_started {
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let _ = self.queue.done_cv.wait_for(&mut guard, deadline - now);
        }
        guard.tasks.is_empty() && !guard.worker_busy
    }

    fn ensure_worker_started_locked(&self, guard: &mut AsyncQueueState) -> bool {
        if guard.worker_started {
            return true;
        }
        let core = Arc::clone(&self.core);
        let queue = Arc::clone(&self.queue);
        let spawned = std::thread::Builder::new()
            .name("yeahshot-history-worker".to_string())
            .spawn(move || {
                loop {
                    let task = {
                        let mut g = queue.state.lock();
                        while g.tasks.is_empty() && !g.shutdown {
                            queue.work_cv.wait(&mut g);
                        }
                        if let Some(t) = g.tasks.pop_front() {
                            let cost = match &t {
                                HistoryJob::Screenshot(shot) => shot.byte_cost,
                                HistoryJob::Gif(gif) => gif.byte_cost(),
                                HistoryJob::Clear(..) => 0,
                            };
                            g.queued_bytes = g.queued_bytes.saturating_sub(cost);
                            g.worker_busy = true;
                            queue.space_cv.notify_all();
                            t
                        } else {
                            // g.shutdown && g.tasks.is_empty()
                            g.worker_started = false;
                            g.worker_busy = false;
                            queue.done_cv.notify_all();
                            break;
                        }
                    };

                    match task {
                        HistoryJob::Clear(keep, result) => {
                            let _ = result.send(core.clear_now(keep));
                        }
                        HistoryJob::Gif(gif) => gif.persist(&core),
                        HistoryJob::Screenshot(task) => {
                            let QueuedScreenshotTask {
                                id,
                                created_at,
                                created_label,
                                rgba,
                                width,
                                height,
                                saved_path,
                                encoded_png,
                                max_mb,
                                retention_days,
                                perf_session_id,
                                ..
                            } = task;

                            let (eff_w, eff_h, decoded_storage);
                            let eff_rgba: &[u8] = if rgba.is_empty() {
                                if let Some(png_bytes) = encoded_png.as_deref() {
                                    if let Ok(img) = image::load_from_memory(png_bytes) {
                                        let rgba8 = img.to_rgba8();
                                        eff_w = rgba8.width();
                                        eff_h = rgba8.height();
                                        decoded_storage = rgba8.into_raw();
                                        &decoded_storage
                                    } else {
                                        eff_w = width;
                                        eff_h = height;
                                        &[]
                                    }
                                } else {
                                    eff_w = width;
                                    eff_h = height;
                                    &[]
                                }
                            } else {
                                eff_w = width;
                                eff_h = height;
                                &rgba
                            };

                            core.persist_screenshot_task(
                                id,
                                created_at,
                                created_label,
                                eff_rgba,
                                (eff_w, eff_h),
                                saved_path,
                                encoded_png.as_deref(),
                                max_mb,
                                retention_days,
                            );
                            if let Some(sid) = perf_session_id {
                                crate::capture::perf::mark_history_persisted(sid);
                            }
                        }
                    }

                    let mut g = queue.state.lock();
                    g.worker_busy = false;
                    if g.tasks.is_empty() {
                        queue.done_cv.notify_all();
                    }
                }
            });
        if spawned.is_ok() {
            guard.worker_started = true;
            true
        } else {
            false
        }
    }

    /// Enqueues screenshot history persistence onto the bounded single-worker FIFO queue so
    /// copy/save overlay teardown completes immediately without waiting on thumbnail/PNG encoding.
    ///
    /// - Reserves monotonic `id` and timestamp at enqueue time so consecutive bursts preserve exact order.
    /// - Never hard-links user-saved external files into history (`saved_path` only records the path & generates a thumbnail).
    /// - Applies bounded backpressure (`MAX_QUEUED_TASKS` / `MAX_QUEUED_BYTES`) and falls back synchronously if thread spawn fails.
    pub(crate) fn enqueue_screenshot(
        &self,
        rgba: Vec<u8>,
        (width, height): (u32, u32),
        saved_path: String,
        encoded_png: Option<Vec<u8>>,
        max_mb: u32,
        retention_days: u32,
        perf_session_id: Option<u64>,
    ) {
        let id = Self::next_id();
        let created_at = Utc::now().timestamp();
        let created_label = Local::now().format("%m-%d %H:%M").to_string();
        let byte_cost = rgba
            .len()
            .saturating_add(encoded_png.as_ref().map_or(0, |p| p.len()));

        let mut guard = self.queue.state.lock();
        if !guard.shutdown && self.ensure_worker_started_locked(&mut guard) {
            // Bounded memory & queue-depth backpressure (allow at least 1 oversized item when queue is empty)
            while !guard.tasks.is_empty()
                && (guard.tasks.len() >= MAX_QUEUED_TASKS
                    || guard.queued_bytes.saturating_add(byte_cost) > MAX_QUEUED_BYTES)
            {
                self.queue.space_cv.wait(&mut guard);
            }
            guard.queued_bytes = guard.queued_bytes.saturating_add(byte_cost);
            guard.tasks.push_back(HistoryJob::Screenshot(QueuedScreenshotTask {
                id,
                created_at,
                created_label,
                rgba,
                width,
                height,
                saved_path,
                encoded_png,
                max_mb,
                retention_days,
                perf_session_id,
                byte_cost,
            }));
            self.queue.work_cv.notify_one();
            return;
        }
        drop(guard);

        // Synchronous fallback if shutdown is active or OS thread creation failed
        self.core.persist_screenshot_task(
            id,
            created_at,
            created_label,
            &rgba,
            (width, height),
            saved_path,
            encoded_png.as_deref(),
            max_mb,
            retention_days,
        );
        if let Some(sid) = perf_session_id {
            crate::capture::perf::mark_history_persisted(sid);
        }
    }

    pub fn get_item(&self, id: &str) -> Option<HistoryItem> {
        let _ = self.flush_pending(Duration::from_millis(500));
        let guard = self.core.mu.lock();
        guard.items.iter().find(|it| it.id == id).cloned()
    }

    pub fn read_thumbnail_bytes(&self, id: &str) -> Option<Vec<u8>> {
        let safe_id = HistoryCore::sanitize_id(id);
        if safe_id.is_empty() {
            return None;
        }
        let path = self.core.thumbs_dir.join(format!("{safe_id}.jpg"));
        if let Ok(bytes) = fs::read(&path) {
            return Some(bytes);
        }
        let _ = self.flush_pending(Duration::from_millis(500));
        fs::read(path).ok()
    }

    /// Reads the FULL-RESOLUTION lossless image for a history item:
    /// 1) Saved file on disk (`saved_path`) if it still exists;
    /// 2) Cached lossless original PNG in `history/originals/{id}.png`;
    /// 3) Fallback to `thumbs/{id}.jpg` only for legacy records without an original.
    pub fn read_full_image_bytes(&self, id: &str) -> Option<Vec<u8>> {
        let _ = self.flush_pending(Duration::from_millis(800));
        let saved_path = {
            let guard = self.core.mu.lock();
            guard
                .items
                .iter()
                .find(|it| it.id == id)
                .map(|it| it.saved_path.clone())
        };
        if let Some(p) = saved_path {
            if !p.is_empty() {
                if let Ok(bytes) = fs::read(&p) {
                    return Some(bytes);
                }
            }
        }
        let safe_id = HistoryCore::sanitize_id(id);
        if !safe_id.is_empty() {
            let orig_gif = self.core.originals_dir.join(format!("{safe_id}.gif"));
            if let Ok(bytes) = fs::read(orig_gif) {
                return Some(bytes);
            }
            let orig = self.core.originals_dir.join(format!("{safe_id}.png"));
            if let Ok(bytes) = fs::read(orig) {
                return Some(bytes);
            }
        }
        self.read_thumbnail_bytes(id)
    }

    /// Resolves an existing on-disk lossless `.png` file path for a history item,
    /// enabling zero-copy hard-linking into the infinite board without re-encoding.
    pub fn resolve_png_path(&self, id: &str) -> Option<PathBuf> {
        let _ = self.flush_pending(Duration::from_millis(800));
        let saved_path = {
            let guard = self.core.mu.lock();
            guard
                .items
                .iter()
                .find(|it| it.id == id)
                .map(|it| it.saved_path.clone())
        }?;
        if !saved_path.is_empty() && saved_path.to_ascii_lowercase().ends_with(".png") {
            let p = PathBuf::from(&saved_path);
            if p.is_file() {
                return Some(p);
            }
        }
        let safe_id = HistoryCore::sanitize_id(id);
        if !safe_id.is_empty() {
            let orig_png = self.core.originals_dir.join(format!("{safe_id}.png"));
            if orig_png.is_file() {
                return Some(orig_png);
            }
        }
        None
    }

    /// Resolves an existing on-disk `.gif` file path for a GIF history item (for CF_HDROP clipboard paste)
    pub fn resolve_gif_path(&self, id: &str) -> Option<PathBuf> {
        let saved_path = {
            let guard = self.core.mu.lock();
            guard
                .items
                .iter()
                .find(|it| it.id == id && it.kind == HistoryKind::Gif)
                .map(|it| it.saved_path.clone())
        }?;
        if !saved_path.is_empty() {
            let p = PathBuf::from(&saved_path);
            if p.exists() {
                return Some(p);
            }
        }
        let safe_id = HistoryCore::sanitize_id(id);
        if !safe_id.is_empty() {
            let orig_gif = self.core.originals_dir.join(format!("{safe_id}.gif"));
            if orig_gif.exists() {
                return Some(orig_gif);
            }
        }
        None
    }

    pub fn add_translation(
        &self,
        source_text: String,
        translated_text: String,
        target_lang: String,
        engine_label: String,
        thumb: Option<(&[u8], u32, u32)>,
        max_mb: u32,
        retention_days: u32,
    ) {
        if source_text.trim().is_empty() && translated_text.trim().is_empty() {
            return;
        }
        let _ = self.flush_pending(Duration::from_millis(800));
        let id = Self::next_id();
        let thumb_file = match thumb {
            Some((rgba, w, h)) => {
                self.core.save_original_png(&id, rgba, w, h);
                self.core.save_thumbnail_jpeg(&id, rgba, w, h)
            }
            None => String::new(),
        };
        let (width, height) = thumb.map(|(_, w, h)| (w, h)).unwrap_or((0, 0));

        let item = HistoryItem {
            id,
            kind: HistoryKind::Translate,
            created_at: Utc::now().timestamp(),
            created_label: Local::now().format("%m-%d %H:%M").to_string(),
            favorite: false,
            source_text,
            translated_text,
            target_lang,
            engine_label,
            width,
            height,
            saved_path: String::new(),
            thumb_file,
            color_hex: String::new(),
            color_rgb: String::new(),
            color_hsl: String::new(),
            color_oklch: String::new(),
            contrast_white: String::new(),
            contrast_black: String::new(),
        };

        self.core.insert_and_prune(item, max_mb, retention_days);
    }

    pub fn add_screenshot(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        saved_path: String,
        max_mb: u32,
        retention_days: u32,
    ) {
        self.record_screenshot(rgba, (width, height), saved_path, None, max_mb, retention_days);
    }

    // Only reuse PNGs encoded locally from this same RGBA frame. Incoming
    // data URLs can have metadata, other image formats or different pixels.
    pub(crate) fn record_screenshot(
        &self,
        rgba: &[u8],
        (width, height): (u32, u32),
        saved_path: String,
        encoded_png: Option<&[u8]>,
        max_mb: u32,
        retention_days: u32,
    ) {
        let _ = self.flush_pending(Duration::from_millis(800));
        let id = Self::next_id();
        let created_at = Utc::now().timestamp();
        let created_label = Local::now().format("%m-%d %H:%M").to_string();
        self.core.persist_screenshot_task(
            id,
            created_at,
            created_label,
            rgba,
            (width, height),
            saved_path,
            encoded_png,
            max_mb,
            retention_days,
        );
    }

    /// Saves a recorded animated GIF into history and returns the on-disk `.gif` path
    /// (either `saved_path` if provided or `originals/{id}.gif` so `CF_HDROP` clipboard stays valid!)
    pub(crate) fn enqueue_gif(
        &self,
        gif_bytes: &[u8],
        first_frame_rgba: Option<Arc<Vec<u8>>>,
        width: u32,
        height: u32,
        duration_ms: u64,
        frame_count: usize,
        saved_path: String,
        max_mb: u32,
        retention_days: u32,
    ) -> Result<PathBuf, String> {
        let id = Self::next_id();
        // File-drop clipboard data must already exist at the time of copying.
        // Saved GIFs are referenced in place, never written twice.
        let disk_path = if saved_path.is_empty() {
            let path = self.core.originals_dir.join(format!("{id}.gif"));
            fs::create_dir_all(&self.core.originals_dir)
                .and_then(|_| fs::write(&path, gif_bytes))
                .map_err(|e| format!("无法写入动图，请重试或另存为（{e}）"))?;
            path
        } else {
            PathBuf::from(&saved_path)
        };

        let secs = (duration_ms as f64) / 1000.0;
        let kb = (gif_bytes.len() as u64 + 512) / 1024;
        let engine_label = format!("GIF 动图 · {secs:.1}s · {frame_count} 帧 · {kb} KB");

        let item = HistoryItem {
            id,
            kind: HistoryKind::Gif,
            created_at: Utc::now().timestamp(),
            created_label: Local::now().format("%m-%d %H:%M").to_string(),
            favorite: false,
            source_text: String::new(),
            translated_text: String::new(),
            target_lang: String::new(),
            engine_label,
            width,
            height,
            saved_path,
            thumb_file: String::new(),
            color_hex: String::new(),
            color_rgb: String::new(),
            color_hsl: String::new(),
            color_oklch: String::new(),
            contrast_white: String::new(),
            contrast_black: String::new(),
        };
        let job = Box::new(QueuedGif { item, first: first_frame_rgba, max_mb, retention_days });
        let cost = job.byte_cost();
        let mut guard = self.queue.state.lock();
        if !guard.shutdown && self.ensure_worker_started_locked(&mut guard) {
            while !guard.tasks.is_empty()
                && (guard.tasks.len() >= MAX_QUEUED_TASKS
                    || guard.queued_bytes.saturating_add(cost) > MAX_QUEUED_BYTES)
            {
                self.queue.space_cv.wait(&mut guard);
            }
            guard.queued_bytes = guard.queued_bytes.saturating_add(cost);
            guard.tasks.push_back(HistoryJob::Gif(job));
            self.queue.work_cv.notify_one();
        } else {
            drop(guard);
            job.persist(&self.core);
        }
        Ok(disk_path)
    }

    pub fn add_color(
        &self,
        hex: String,
        rgb: String,
        hsl: String,
        oklch: String,
        contrast_white: String,
        contrast_black: String,
        max_mb: u32,
        retention_days: u32,
    ) {
        let _ = self.flush_pending(Duration::from_millis(800));
        let id = Self::next_id();
        let item = HistoryItem {
            id,
            kind: HistoryKind::Color,
            created_at: Utc::now().timestamp(),
            created_label: Local::now().format("%m-%d %H:%M").to_string(),
            favorite: false,
            source_text: String::new(),
            translated_text: String::new(),
            target_lang: String::new(),
            engine_label: "像素取色".to_string(),
            width: 0,
            height: 0,
            saved_path: String::new(),
            thumb_file: String::new(),
            color_hex: hex,
            color_rgb: rgb,
            color_hsl: hsl,
            color_oklch: oklch,
            contrast_white,
            contrast_black,
        };
        self.core.insert_and_prune(item, max_mb, retention_days);
    }

    pub fn prune(&self, max_mb: u32, retention_days: u32) {
        let _ = self.flush_pending(Duration::from_millis(800));
        let mut guard = self.core.mu.lock();
        self.core
            .prune_locked(&mut guard, max_mb, retention_days, false);
    }

    pub(crate) fn count_saved_paths(&self, paths: &[String]) -> usize {
        let _ = self.flush_pending(Duration::from_millis(1500));
        let index = self.core.mu.lock();
        paths
            .iter()
            .filter(|path| index.items.iter().any(|item| &item.saved_path == *path))
            .count()
    }

    #[cfg(test)]
    pub fn query(
        &self,
        kind: Option<HistoryKind>,
        search: &str,
        favorites_only: bool,
        limit: usize,
    ) -> (Vec<HistoryItem>, HistoryStats) {

        self.query_page(kind, search, favorites_only, limit, None)
    }

    pub fn query_page(&self, kind: Option<HistoryKind>, search: &str, favorites_only: bool,
                      limit: usize, after: Option<&str>) -> (Vec<HistoryItem>, HistoryStats) {
        let guard = self.core.mu.lock();
        let start = after.and_then(|id| guard.items.iter().position(|i| i.id == id))
            .map_or(0, |i| i + 1);
        let needle = search.trim().to_lowercase();

        let mut translate_count = 0;
        let mut screenshot_count = 0;
        let mut gif_count = 0;
        let mut color_count = 0;
        let mut favorite_count = 0;

        for it in &guard.items {
            match it.kind {
                HistoryKind::Translate => translate_count += 1,
                HistoryKind::Screenshot => screenshot_count += 1,
                HistoryKind::Gif => gif_count += 1,
                HistoryKind::Color => color_count += 1,
            }
            if it.favorite {
                favorite_count += 1;
            }
        }

        let stats = HistoryStats {
            total_count: guard.items.len(),
            translate_count,
            screenshot_count,
            gif_count,
            color_count,
            favorite_count,
            storage_bytes: *self.core.usage.lock().get_or_insert_with(|| self.core.calc_storage_bytes_locked()),
        };

        let filtered: Vec<HistoryItem> = guard.items[start..]
            .iter()
            .filter(|it| {
                if let Some(k) = kind {
                    if it.kind != k {
                        return false;
                    }
                }
                if favorites_only && !it.favorite {
                    return false;
                }
                if needle.is_empty() {
                    return true;
                }
                it.source_text.to_lowercase().contains(&needle)
                    || it.translated_text.to_lowercase().contains(&needle)
                    || it.color_hex.to_lowercase().contains(&needle)
                    || it.color_rgb.to_lowercase().contains(&needle)
                    || it.engine_label.to_lowercase().contains(&needle)
                    || it.saved_path.to_lowercase().contains(&needle)
            })
            .take(limit.clamp(1, 500))
            .cloned()
            .collect();

        (filtered, stats)
    }

    pub fn toggle_favorite(&self, id: &str) -> Option<bool> {
        let mut guard = self.core.mu.lock();
        let mut new_val = None;
        for it in &mut guard.items {
            if it.id == id {
                it.favorite = !it.favorite;
                new_val = Some(it.favorite);
                break;
            }
        }
        if new_val.is_some() && !self.core.commit(&mut guard, Vec::new()) {
            return None;
        }
        new_val
    }

    pub fn delete_item(&self, id: &str) -> bool {
        let mut guard = self.core.mu.lock();
        let Some(pos) = guard.items.iter().position(|it| it.id == id) else {
            return false;
        };
        let item = guard.items.remove(pos);
        self.core.commit(&mut guard, vec![item])
    }

    pub fn pending(&self) -> bool {
        let guard = self.queue.state.lock();
        guard.worker_busy || !guard.tasks.is_empty()
    }

    // Insert a barrier in the same FIFO as screenshots. A slow encode before
    // the barrier cannot publish after clear, and later captures survive.
    pub fn clear(&self, keep_favorites: bool) -> bool {
        let mut guard = self.queue.state.lock();
        if !guard.worker_started {
            return self.core.clear_now(keep_favorites);
        }
        if guard.shutdown { return false; }
        let (tx, rx) = std::sync::mpsc::channel();
        guard.tasks.push_back(HistoryJob::Clear(keep_favorites, tx));
        self.queue.work_cv.notify_one();
        drop(guard);
        rx.recv().unwrap_or(false)
    }
}

impl HistoryCore {
    fn clear_now(&self, keep_favorites: bool) -> bool {
        let mut guard = self.mu.lock();
        let (kept, removed) = std::mem::take(&mut guard.items)
            .into_iter()
            .partition(|it| keep_favorites && it.favorite);
        guard.items = kept;
        self.commit(&mut guard, removed)
    }

    fn sanitize_id(id: &str) -> String {
        id.chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect()
    }

    fn save_thumbnail_jpeg(&self, id: &str, rgba: &[u8], width: u32, height: u32) -> String {
        if width == 0 || height == 0 || rgba.len() < (width as usize * height as usize * 4) {
            return String::new();
        }
        let Some(rgb) = crate::image_util::fit_rgb(rgba, width, height, 480, FilterType::Triangle)
        else {
            return String::new();
        };

        let filename = format!("{id}.jpg");
        let path = self.thumbs_dir.join(&filename);
        let _ = fs::create_dir_all(&self.thumbs_dir);
        if rgb.save_with_format(&path, image::ImageFormat::Jpeg).is_ok() {
            filename
        } else {
            String::new()
        }
    }

    fn save_original_png(&self, id: &str, rgba: &[u8], width: u32, height: u32) {
        use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
        use image::ImageEncoder;
        use std::io::{BufWriter, Write};
        if width == 0 || height == 0 || rgba.len() < (width as usize * height as usize * 4) {
            return;
        }
        let _ = fs::create_dir_all(&self.originals_dir);
        let path = self.originals_dir.join(format!("{id}.png"));
        if let Ok(file) = fs::File::create(&path) {
            let mut writer = BufWriter::with_capacity(64 * 1024, file);
            if PngEncoder::new_with_quality(&mut writer, CompressionType::Fast, PngFilter::Sub)
                .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
                .is_ok()
            {
                let _ = writer.flush();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn persist_screenshot_task(
        &self,
        id: String,
        created_at: i64,
        created_label: String,
        rgba: &[u8],
        (width, height): (u32, u32),
        saved_path: String,
        encoded_png: Option<&[u8]>,
        max_mb: u32,
        retention_days: u32,
    ) {
        let thumb_file = self.save_thumbnail_jpeg(&id, rgba, width, height);
        // Preserve full-resolution lossless PNG ONLY for clipboard-only screenshots (saved_path is empty).
        // When saved_path is non-empty, record saved_path without duplicating originals/{id}.png
        // and without hard-linking external files (preserving history snapshot independence).
        if let Some(png) = encoded_png.filter(|_| saved_path.is_empty()) {
            let _ = fs::create_dir_all(&self.originals_dir);
            let path = self.originals_dir.join(format!("{id}.png"));
            if fs::write(path, png).is_err() {
                self.save_original_png(&id, rgba, width, height);
            }
        } else if saved_path.is_empty() {
            self.save_original_png(&id, rgba, width, height);
        }
        let item = HistoryItem {
            id,
            kind: HistoryKind::Screenshot,
            created_at,
            created_label,
            favorite: false,
            source_text: String::new(),
            translated_text: String::new(),
            target_lang: String::new(),
            engine_label: if saved_path.is_empty() {
                "剪贴板截图".to_string()
            } else {
                "本地保存".to_string()
            },
            width,
            height,
            saved_path,
            thumb_file,
            color_hex: String::new(),
            color_rgb: String::new(),
            color_hsl: String::new(),
            color_oklch: String::new(),
            contrast_white: String::new(),
            contrast_black: String::new(),
        };
        self.insert_and_prune(item, max_mb, retention_days);
    }

    fn asset_paths(&self, id: &str, thumb_file: &str) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        if !thumb_file.is_empty()
            && std::path::Path::new(thumb_file).file_name() == Some(thumb_file.as_ref())
        {
            paths.push(self.thumbs_dir.join(thumb_file));
        }
        let safe_id = Self::sanitize_id(id);
        if !safe_id.is_empty() {
            for ext in ["png", "gif"] {
                paths.push(self.originals_dir.join(format!("{safe_id}.{ext}")));
            }
        }
        paths
    }

    fn remove_item_assets(&self, id: &str, thumb_file: &str) {
        for path in self.asset_paths(id, thumb_file) {
            let _ = fs::remove_file(path);
        }
    }

    fn insert_and_prune(&self, item: HistoryItem, max_mb: u32, retention_days: u32) {
        let mut guard = self.mu.lock();
        guard.items.insert(0, item);
        self.prune_locked(&mut guard, max_mb, retention_days, true);
    }

    // Retire files only after a successful index replacement. On failure the
    // last committed index remains authoritative, including its favorites.
    fn commit(&self, index: &mut HistoryIndex, removed: Vec<HistoryItem>) -> bool {
        self.usage.lock().take();
        if let Err(err) = super::save_json(&self.index_path, index) {
            crate::diagnostics::append_log("ERROR", &format!("保存历史索引失败: {err}"));
            *index = super::load_json(&self.index_path);
            return false;
        }
        if !removed.is_empty() {
            // A previous snapshot must not resurrect cleared records.
            let backup = super::backup_path(&self.index_path);
            if let Err(err) = fs::remove_file(backup) {
                if err.kind() != std::io::ErrorKind::NotFound {
                    crate::diagnostics::append_log("ERROR", &format!("清理旧索引失败: {err}"));
                }
            }
            for item in removed {
                self.remove_item_assets(&item.id, &item.thumb_file);
            }
        }
        true
    }

    fn prune_locked(
        &self,
        index: &mut HistoryIndex,
        max_mb: u32,
        retention_days: u32,
        inserted: bool,
    ) {
        let cutoff = Utc::now().timestamp() - i64::from(retention_days) * 86400;
        let budget = u64::from(max_mb.max(10)) * 1024 * 1024;
        let mut bytes = self.calc_storage_bytes_locked();
        let mut removed = Vec::new();
        // Oldest first. Expiration must run before capacity eviction.
        for expire in [true, false] {
            for i in (0..index.items.len()).rev() {
                let item = &index.items[i];
                if item.favorite {
                    continue;
                }
                if expire {
                    if retention_days == 0 || item.created_at >= cutoff {
                        continue;
                    }
                } else if index.items.len() <= 800 && bytes <= budget {
                    break;
                }
                let item = index.items.remove(i);
                for path in self.asset_paths(&item.id, &item.thumb_file) {
                    if let Ok(meta) = path.metadata() {
                        bytes = bytes.saturating_sub(meta.len());
                    }
                }
                removed.push(item);
            }
        }
        if inserted || !removed.is_empty() {
            self.commit(index, removed);
        }
    }

    fn calc_storage_bytes_locked(&self) -> u64 {
        let mut total = fs::metadata(&self.index_path).map(|m| m.len()).unwrap_or(0);
        total += fs::metadata(super::backup_path(&self.index_path))
            .map(|m| m.len())
            .unwrap_or(0);
        for dir in [&self.thumbs_dir, &self.originals_dir] {
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    if let Ok(meta) = entry.metadata() {
                        total += meta.len();
                    }
                }
            }
        }
        total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_history_recovers_original_pixels_after_tray_release() {
        let root = std::env::temp_dir().join(format!(
            "ys-history-{}-{}",
            std::process::id(),
            Utc::now().timestamp_micros()
        ));
        let store = HistoryStore::open_at(root.clone());
        let pixels = [11, 33, 55, 0, 9, 7, 5, 231].repeat(510);
        let png = crate::commands::encode_rgba_to_png_bytes(&pixels, 510, 2).unwrap();
        store.record_screenshot(&pixels, (510, 2), String::new(), Some(&png), 200, 30);
        let id = store.core.mu.lock().items[0].id.clone();
        assert_eq!(store.read_full_image_bytes(&id).unwrap(), png);
        drop(png);
        let bytes = store.read_full_image_bytes(&id).unwrap();
        assert_eq!(
            image::load_from_memory(&bytes)
                .unwrap()
                .into_rgba8()
                .into_raw(),
            pixels
        );
        assert!(store.clear(false));
        assert!(store.read_full_image_bytes(&id).is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn failed_index_commit_preserves_favorites_and_assets() {
        let root = std::env::temp_dir().join(format!(
            "prism-history-{}-{}",
            std::process::id(),
            Utc::now().timestamp_micros()
        ));
        let store = HistoryStore::open_at(root.clone());
        store.add_screenshot(&[255; 16], 2, 2, String::new(), 200, 30);
        let id = store.core.mu.lock().items[0].id.clone();
        assert_eq!(store.toggle_favorite(&id), Some(true));
        let blocked = store.core.index_path.with_added_extension("tmp");
        fs::create_dir(&blocked).unwrap();
        assert!(!store.delete_item(&id));
        assert!(store.core.mu.lock().items[0].favorite);
        assert!(store
            .read_full_image_bytes(&id)
            .unwrap()
            .starts_with(b"\x89PNG"));
        fs::remove_dir(&blocked).unwrap();
        assert!(store.clear(true));
        assert_eq!(store.core.mu.lock().items.len(), 1);
        assert!(store.clear(false));
        assert!(store.read_full_image_bytes(&id).is_none());
        assert!(!super::super::backup_path(&store.core.index_path).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn gif_history_queues_without_waiting_for_index_and_respects_clear() {
        let root = std::env::temp_dir().join(format!("ys-gif-history-{}", std::process::id()));
        let store = HistoryStore::open_at(root.clone());
        let pixels = Arc::new(vec![255; 16]);
        let index = store.core.mu.lock();
        let path = store.enqueue_gif(b"GIF89a", Some(pixels.clone()), 2, 2, 300, 2,
            String::new(), 200, 30).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"GIF89a");
        assert!(!store.flush_pending(Duration::from_millis(10)));
        drop(index);
        assert!(store.clear(false));
        assert!(!path.exists());
        let saved = root.join("saved.gif");
        fs::write(&saved, b"user file").unwrap();
        store.enqueue_gif(b"GIF89a", Some(pixels), 2, 2, 300, 2,
            saved.to_string_lossy().into_owned(), 200, 30).unwrap();
        assert!(store.flush_pending(Duration::from_secs(5)));
        let (items, _) = store.query(None, "", false, 10);
        assert_eq!(items.len(), 1);
        assert!(store.core.thumbs_dir.join(&items[0].thumb_file).is_file());
        assert!(store.clear(false));
        assert_eq!(fs::read(&saved).unwrap(), b"user file");
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clear_orders_pending_and_future_screenshots() {
        let root = std::env::temp_dir().join(format!("ys-clear-{}", std::process::id()));
        let store = HistoryStore::open_at(root.clone());
        for _ in 0..4 {
            store.enqueue_screenshot(vec![255; 256*256*4], (256,256), String::new(), None, 200, 30, None);
        }
        assert!(store.clear(false));
        store.enqueue_screenshot(vec![255; 16], (2,2), String::new(), None, 200, 30, None);
        assert!(store.flush_pending(Duration::from_secs(5)));
        let (items, _) = store.query(None, "", false, 20);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].width, 2);
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn async_queue_preserves_strict_fifo_order_and_backpressure_without_duplicate_saved_png() {
        let root = std::env::temp_dir().join(format!(
            "ys-async-history-{}-{}",
            std::process::id(),
            Utc::now().timestamp_micros()
        ));
        let store = HistoryStore::open_at(root.clone());

        // Enqueue 10 consecutive screenshots (> MAX_QUEUED_TASKS = 6) with distinct widths 10..=19
        for i in 0..10u32 {
            let w = 10 + i;
            let h = 4u32;
            let rgba = vec![(i * 20) as u8; (w * h * 4) as usize];
            let saved = if i == 5 {
                root.join("external_saved.png")
                    .to_string_lossy()
                    .into_owned()
            } else {
                String::new()
            };
            store.enqueue_screenshot(rgba, (w, h), saved, None, 200, 30, None);
        }

        assert!(store.flush_pending(Duration::from_secs(5)));
        let (items, stats) = store.query(Some(HistoryKind::Screenshot), "", false, 50);
        assert_eq!(stats.screenshot_count, 10);
        let (next, _) = store.query_page(None, "", false, 3, Some(&items[4].id));
        assert_eq!(next.len(), 3);
        assert_eq!(next[0].id, items[5].id);
        assert_eq!(items.len(), 10);

        // Newest (i=9 -> width 19) must be at index 0, oldest (i=0 -> width 10) at index 9!
        let widths: Vec<u32> = items.iter().map(|it| it.width).collect();
        assert_eq!(widths, vec![19, 18, 17, 16, 15, 14, 13, 12, 11, 10]);

        // Verify saved_path item (i=5 -> width 15) did NOT write a duplicate originals/{id}.png
        let saved_item = items.iter().find(|it| it.width == 15).unwrap();
        assert!(!saved_item.saved_path.is_empty());
        assert!(!store
            .core
            .originals_dir
            .join(format!("{}.png", saved_item.id))
            .exists());
        assert!(store
            .core
            .thumbs_dir
            .join(&saved_item.thumb_file)
            .exists());

        // Verify clipboard-only item (i=9 -> width 19) DID write lossless originals/{id}.png
        let clip_item = items.iter().find(|it| it.width == 19).unwrap();
        assert!(store
            .core
            .originals_dir
            .join(format!("{}.png", clip_item.id))
            .exists());

        drop(store);
        let _ = fs::remove_dir_all(root);
    }
}
