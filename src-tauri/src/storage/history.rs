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

/// Cheap change detector for externally saved originals. Old records have no stamp.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

impl FileStamp {
    fn from_meta(meta: &fs::Metadata) -> Self {
        Self {
            len: meta.len(),
            modified: meta.modified().ok().filter(|t| *t >= std::time::UNIX_EPOCH),
        }
    }

    fn capture(path: &str) -> Option<Self> {
        if path.is_empty() { return None; }
        fs::metadata(path).ok().map(|meta| Self::from_meta(&meta))
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file_stamp: Option<FileStamp>,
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
    file_stamp: Option<FileStamp>,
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
    clear_epoch: AtomicU64,
    usage: Mutex<Option<u64>>,
    mu: Mutex<HistoryIndex>,
    thumbs_dir: PathBuf,
    originals_dir: PathBuf,
    index_path: PathBuf,
}

// Stage only metadata and small on-disk thumbnails. A board export owns
// neither the user's output files nor a second copy of their pixel buffers.
pub(crate) struct BoardHistoryBatch {
    core: Arc<HistoryCore>,
    epoch: u64,
    pending: Vec<HistoryItem>,
}

impl HistoryStore {
    pub(crate) fn board_batch(&self) -> BoardHistoryBatch {
        BoardHistoryBatch {
            core: self.core.clone(),
            epoch: self.core.clear_epoch.load(Ordering::Acquire),
            pending: Vec::new(),
        }
    }
}

impl BoardHistoryBatch {
    pub(crate) fn stage(&mut self, rgba: &[u8], w: u32, h: u32, path: String) {
        if self.core.clear_epoch.load(Ordering::Acquire) != self.epoch {
            return;
        }
        let id = HistoryStore::next_id();
        let file_stamp = FileStamp::capture(&path);
        let thumb = self.core.save_thumbnail_jpeg(&id, rgba, w, h);
        self.pending.push(HistoryCore::screenshot_item(
            id, Utc::now().timestamp(), Local::now().format("%m-%d %H:%M").to_string(),
            w, h, path, file_stamp, thumb,
        ));
    }

    pub(crate) fn finish(&mut self, max_mb: u32, days: u32) -> usize {
        if self.pending.is_empty() {
            return 0;
        }
        let mut index = self.core.mu.lock();
        // Check under the same lock as clear_now so stale exports cannot
        // repopulate a history that was cleared during encoding.
        if self.core.clear_epoch.load(Ordering::Acquire) != self.epoch {
            return 0;
        }
        index.items.splice(0..0, self.pending.iter().rev().cloned());
        self.core.prune_locked(&mut index, max_mb, days, true);
        // commit reloads the previous index on failure. Count by fresh ID,
        // since an older entry may already refer to the same Save As path.
        let retained: std::collections::HashSet<_> =
            index.items.iter().map(|item| item.id.as_str()).collect();
        let total = self.pending.len();
        self.pending.retain(|item| !retained.contains(item.id.as_str()));
        total - self.pending.len()
    }
}

impl Drop for BoardHistoryBatch {
    fn drop(&mut self) {
        for item in &self.pending {
            if !item.thumb_file.is_empty() {
                let _ = fs::remove_file(self.core.thumbs_dir.join(&item.thumb_file));
            }
        }
    }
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
                clear_epoch: AtomicU64::new(0),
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
                                file_stamp,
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
                                file_stamp,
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
        let file_stamp = FileStamp::capture(&saved_path);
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
                file_stamp,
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
            file_stamp,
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

    // Never substitute a preview for an original: callers export, copy or
    // import these bytes, and JPEG thumbnails lose alpha and animation.
    fn original_file(&self, id: &str) -> Option<(PathBuf, fs::File, bool)> {
        let lookup = || {
            let index = self.core.mu.lock();
            let item = index.items.iter().find(|item| item.id == id)?;
            Some((item.saved_path.clone(), item.kind == HistoryKind::Gif, item.file_stamp))
        };
        let (saved, gif, stamp) = lookup().or_else(|| {
            let _ = self.flush_pending(Duration::from_millis(800));
            lookup()
        })?;
        if !saved.is_empty() {
            let path = PathBuf::from(saved);
            if let Ok(file) = fs::File::open(&path) {
                let meta = file.metadata().ok()?;
                if meta.is_file() && stamp.is_none_or(|s| s == FileStamp::from_meta(&meta)) {
                    return Some((path, file, gif));
                }
            }
        }
        if id.is_empty() || HistoryCore::sanitize_id(id) != id {
            return None;
        }
        let ext = if gif { "gif" } else { "png" };
        let path = self.core.originals_dir.join(format!("{id}.{ext}"));
        let file = fs::File::open(&path).ok()?;
        Some((path, file, gif))
    }

    pub fn read_full_image_bytes(&self, id: &str) -> Option<Vec<u8>> {
        use std::io::Read;
        let (_, mut file, gif) = self.original_file(id)?;
        let before = FileStamp::from_meta(&file.metadata().ok()?);
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(usize::try_from(before.len).ok()?).ok()?;
        file.read_to_end(&mut bytes).ok()?;
        if before != FileStamp::from_meta(&file.metadata().ok()?) {
            return None;
        }
        let format = image::guess_format(&bytes).ok()?;
        (gif == (format == image::ImageFormat::Gif)).then_some(bytes)
    }

    fn matching_path(&self, id: &str, format: image::ImageFormat) -> Option<PathBuf> {
        use std::io::Read;
        let (path, mut file, gif) = self.original_file(id)?;
        if gif != (format == image::ImageFormat::Gif) {
            return None;
        }
        let mut header = [0; 12];
        file.read_exact(&mut header).ok()?;
        (image::guess_format(&header).ok()? == format).then_some(path)
    }

    pub fn resolve_png_path(&self, id: &str) -> Option<PathBuf> {
        self.matching_path(id, image::ImageFormat::Png)
    }

    pub fn resolve_gif_path(&self, id: &str) -> Option<PathBuf> {
        self.matching_path(id, image::ImageFormat::Gif)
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
            file_stamp: None,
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
        let file_stamp = FileStamp::capture(&saved_path);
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
            file_stamp,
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
            file_stamp: FileStamp::capture(&saved_path),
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
            file_stamp: None,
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
        let cleared = self.commit(&mut guard, removed);
        if cleared {
            self.clear_epoch.fetch_add(1, Ordering::Release);
        }
        cleared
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
        file_stamp: Option<FileStamp>,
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
        let item = Self::screenshot_item(id, created_at, created_label, width, height, saved_path, file_stamp, thumb_file);
        self.insert_and_prune(item, max_mb, retention_days);
    }

    fn screenshot_item(
        id: String,
        created_at: i64,
        created_label: String,
        width: u32,
        height: u32,
        saved_path: String,
        file_stamp: Option<FileStamp>,
        thumb_file: String,
    ) -> HistoryItem {
        HistoryItem {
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
            file_stamp,
            thumb_file,
            color_hex: String::new(),
            color_rgb: String::new(),
            color_hsl: String::new(),
            color_oklch: String::new(),
            contrast_white: String::new(),
            contrast_black: String::new(),
        }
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
    fn board_batch_respects_clear_and_failed_index_replacement() {
        let root = std::env::temp_dir().join(format!(
            "ys-board-history-{}-{}", std::process::id(), Utc::now().timestamp_micros()
        ));
        let store = HistoryStore::open_at(root.clone());
        let output = root.join("user.png");
        fs::write(&output, b"saved").unwrap();
        let path = output.to_string_lossy().into_owned();
        let mut stale = store.board_batch();
        stale.stage(&[255; 16], 2, 2, path.clone());
        assert!(store.clear(false));
        stale.stage(&[255; 16], 2, 2, path.clone());
        assert_eq!(stale.finish(200, 30), 0);
        drop(stale);
        assert_eq!(fs::read_dir(&store.core.thumbs_dir).unwrap().count(), 0);

        let mut batch = store.board_batch();
        batch.stage(&[255; 16], 2, 2, path.clone());
        batch.stage(&[255; 16], 2, 2, "second.png".into());
        assert!(store.core.mu.lock().items.is_empty());
        assert_eq!(batch.finish(200, 30), 2);
        drop(batch);
        assert_eq!(store.core.mu.lock().items[0].saved_path, "second.png");

        let blocked = store.core.index_path.with_added_extension("tmp");
        fs::create_dir(&blocked).unwrap();
        let mut failed = store.board_batch();
        failed.stage(&[255; 16], 2, 2, path);
        assert_eq!(failed.finish(200, 30), 0);
        drop(failed);
        assert_eq!(store.core.mu.lock().items.len(), 2);
        assert_eq!(fs::read_dir(&store.core.thumbs_dir).unwrap().count(), 2);
        assert_eq!(fs::read(output).unwrap(), b"saved");
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn replaced_png_is_rejected_after_restart_but_legacy_entries_still_load() {
        let root = std::env::temp_dir().join(format!(
            "ys-replaced-{}-{}", std::process::id(), Utc::now().timestamp_micros()
        ));
        let store = HistoryStore::open_at(root.clone());
        let path = root.join("same.png");
        let original = crate::commands::encode_rgba_to_png_bytes(&[120; 16], 2, 2).unwrap();
        fs::write(&path, &original).unwrap();
        store.add_screenshot(&[120; 16], 2, 2, path.to_string_lossy().into_owned(), 200, 30);
        let id = store.core.mu.lock().items[0].id.clone();
        drop(store);
        let store = HistoryStore::open_at(root.clone());
        assert_eq!(store.read_full_image_bytes(&id).unwrap(), original);
        let other = crate::commands::encode_rgba_to_png_bytes(&[1; 4096], 32, 32).unwrap();
        fs::write(&path, &other).unwrap();
        assert!(store.read_full_image_bytes(&id).is_none());
        assert!(store.resolve_png_path(&id).is_none());
        let mut legacy = serde_json::to_value(&store.core.mu.lock().items[0]).unwrap();
        legacy.as_object_mut().unwrap().remove("fileStamp");
        store.core.mu.lock().items[0] = serde_json::from_value(legacy).unwrap();
        assert_eq!(store.read_full_image_bytes(&id).unwrap(), other);
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_original_never_exports_thumbnail_or_unindexed_file() {
        let root = std::env::temp_dir().join(format!(
            "ys-missing-{}-{}", std::process::id(), Utc::now().timestamp_micros()
        ));
        let store = HistoryStore::open_at(root.clone());
        let path = root.join("saved.png");
        let pixels = [11, 33, 55, 0].repeat(600);
        let png = crate::commands::encode_rgba_to_png_bytes(&pixels, 600, 1).unwrap();
        fs::write(&path, &png).unwrap();
        store.add_screenshot(&pixels, 600, 1, path.to_string_lossy().into_owned(), 200, 30);
        let id = store.core.mu.lock().items[0].id.clone();
        assert_eq!(store.resolve_png_path(&id).as_ref(), Some(&path));
        fs::write(&path, b"not an image").unwrap();
        assert!(store.resolve_png_path(&id).is_none());
        assert!(store.read_full_image_bytes(&id).is_none());
        fs::remove_file(&path).unwrap();
        assert!(store.read_thumbnail_bytes(&id).is_some());
        assert!(store.read_full_image_bytes(&id).is_none());
        let cached = store.core.originals_dir.join(format!("{id}.png"));
        fs::create_dir_all(&store.core.originals_dir).unwrap();
        fs::write(&cached, &png).unwrap();
        assert_eq!(store.read_full_image_bytes(&id).unwrap(), png);
        assert!(store.clear(false));
        fs::write(cached, png).unwrap();
        assert!(store.read_full_image_bytes(&id).is_none());
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }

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
