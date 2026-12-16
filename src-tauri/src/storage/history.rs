use crate::storage::app_data_root;
use chrono::{Local, Utc};
use image::{imageops::FilterType, ImageBuffer, Rgba};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static HISTORY_SEQ: AtomicU64 = AtomicU64::new(1);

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

pub struct HistoryStore {
    mu: Mutex<HistoryIndex>,
    thumbs_dir: PathBuf,
    originals_dir: PathBuf,
    index_path: PathBuf,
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
            mu: Mutex::new(index),
            thumbs_dir,
            originals_dir,
            index_path,
        }
    }

    fn next_id() -> String {
        let seq = HISTORY_SEQ.fetch_add(1, Ordering::Relaxed);
        format!("h-{}-{}", Utc::now().timestamp_millis(), seq)
    }

    fn save_thumbnail_jpeg(&self, id: &str, rgba: &[u8], width: u32, height: u32) -> String {
        if width == 0 || height == 0 || rgba.len() < (width as usize * height as usize * 4) {
            return String::new();
        }
        let Some(rgb) = crate::image_util::fit_rgb(rgba, width, height, 480, FilterType::Triangle) else {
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
        if width == 0 || height == 0 || rgba.len() < (width as usize * height as usize * 4) {
            return;
        }
        let Some(img) = ImageBuffer::<Rgba<u8>, _>::from_raw(width, height, rgba) else {
            return;
        };
        let _ = fs::create_dir_all(&self.originals_dir);
        let path = self.originals_dir.join(format!("{id}.png"));
        let _ = img.save(&path);
    }

    fn sanitize_id(id: &str) -> String {
        id.chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect()
    }

    pub fn read_thumbnail_bytes(&self, id: &str) -> Option<Vec<u8>> {
        let safe_id = Self::sanitize_id(id);
        if safe_id.is_empty() {
            return None;
        }
        let path = self.thumbs_dir.join(format!("{safe_id}.jpg"));
        fs::read(path).ok()
    }

    /// Reads the FULL-RESOLUTION lossless image for a history item:
    /// 1) Saved file on disk (`saved_path`) if it still exists;
    /// 2) Cached lossless original PNG in `history/originals/{id}.png`;
    /// 3) Fallback to `thumbs/{id}.jpg` only for legacy records without an original.
    pub fn read_full_image_bytes(&self, id: &str) -> Option<Vec<u8>> {
        let saved_path = {
            let guard = self.mu.lock();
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
        let safe_id = Self::sanitize_id(id);
        if !safe_id.is_empty() {
            let orig_gif = self.originals_dir.join(format!("{safe_id}.gif"));
            if let Ok(bytes) = fs::read(orig_gif) {
                return Some(bytes);
            }
            let orig = self.originals_dir.join(format!("{safe_id}.png"));
            if let Ok(bytes) = fs::read(orig) {
                return Some(bytes);
            }
        }
        self.read_thumbnail_bytes(id)
    }

    /// Resolves an existing on-disk `.gif` file path for a GIF history item (for CF_HDROP clipboard paste)
    pub fn resolve_gif_path(&self, id: &str) -> Option<PathBuf> {
        let saved_path = {
            let guard = self.mu.lock();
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
        let safe_id = Self::sanitize_id(id);
        if !safe_id.is_empty() {
            let orig_gif = self.originals_dir.join(format!("{safe_id}.gif"));
            if orig_gif.exists() {
                return Some(orig_gif);
            }
        }
        None
    }

    fn asset_paths(&self, id: &str, thumb_file: &str) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        if !thumb_file.is_empty() && std::path::Path::new(thumb_file).file_name() == Some(thumb_file.as_ref()) {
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
        let id = Self::next_id();
        let thumb_file = match thumb {
            Some((rgba, w, h)) => {
                self.save_original_png(&id, rgba, w, h);
                self.save_thumbnail_jpeg(&id, rgba, w, h)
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

        self.insert_and_prune(item, max_mb, retention_days);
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
        let id = Self::next_id();
        let thumb_file = self.save_thumbnail_jpeg(&id, rgba, width, height);
        // Preserve full-resolution lossless PNG for clipboard-only screenshots (including panoramas!)
        // so copying later from History always yields crisp 1:1 pixels instead of a 480px thumbnail.
        if let Some(png) = encoded_png.filter(|_| saved_path.is_empty()) {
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
            created_at: Utc::now().timestamp(),
            created_label: Local::now().format("%m-%d %H:%M").to_string(),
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

    /// Saves a recorded animated GIF into history and returns the on-disk `.gif` path
    /// (either `saved_path` if provided or `originals/{id}.gif` so `CF_HDROP` clipboard stays valid!)
    pub fn add_gif(
        &self,
        gif_bytes: &[u8],
        first_frame_rgba: Option<&[u8]>,
        width: u32,
        height: u32,
        duration_ms: u64,
        frame_count: usize,
        saved_path: String,
        max_mb: u32,
        retention_days: u32,
    ) -> PathBuf {
        let id = Self::next_id();
        let thumb_file = match first_frame_rgba {
            Some(rgba) => self.save_thumbnail_jpeg(&id, rgba, width, height),
            None => String::new(),
        };

        let _ = fs::create_dir_all(&self.originals_dir);
        let fallback_gif_path = self.originals_dir.join(format!("{id}.gif"));
        let disk_path = if saved_path.is_empty() {
            let _ = fs::write(&fallback_gif_path, gif_bytes);
            fallback_gif_path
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
            thumb_file,
            color_hex: String::new(),
            color_rgb: String::new(),
            color_hsl: String::new(),
            color_oklch: String::new(),
            contrast_white: String::new(),
            contrast_black: String::new(),
        };
        self.insert_and_prune(item, max_mb, retention_days);
        disk_path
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
        self.insert_and_prune(item, max_mb, retention_days);
    }

    fn insert_and_prune(&self, item: HistoryItem, max_mb: u32, retention_days: u32) {
        let mut guard = self.mu.lock();
        guard.items.insert(0, item);
        self.prune_locked(&mut guard, max_mb, retention_days, true);
    }

    pub fn prune(&self, max_mb: u32, retention_days: u32) {
        let mut guard = self.mu.lock();
        self.prune_locked(&mut guard, max_mb, retention_days, false);
    }

    // Retire files only after a successful index replacement. On failure the
    // last committed index remains authoritative, including its favorites.
    fn commit(&self, index: &mut HistoryIndex, removed: Vec<HistoryItem>) -> bool {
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

    fn prune_locked(&self, index: &mut HistoryIndex, max_mb: u32, retention_days: u32, inserted: bool) {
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
        total += fs::metadata(super::backup_path(&self.index_path)).map(|m| m.len()).unwrap_or(0);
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

    pub(crate) fn count_saved_paths(&self, paths: &[String]) -> usize {
        let index = self.mu.lock();
        paths.iter().filter(|path| index.items.iter().any(|item| &item.saved_path == *path)).count()
    }

    pub fn query(
        &self,
        kind: Option<HistoryKind>,
        search: &str,
        favorites_only: bool,
        limit: usize,
    ) -> (Vec<HistoryItem>, HistoryStats) {
        let guard = self.mu.lock();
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
            storage_bytes: self.calc_storage_bytes_locked(),
        };

        let filtered: Vec<HistoryItem> = guard
            .items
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
        let mut guard = self.mu.lock();
        let mut new_val = None;
        for it in &mut guard.items {
            if it.id == id {
                it.favorite = !it.favorite;
                new_val = Some(it.favorite);
                break;
            }
        }
        if new_val.is_some() && !self.commit(&mut guard, Vec::new()) {
            return None;
        }
        new_val
    }

    pub fn delete_item(&self, id: &str) -> bool {
        let mut guard = self.mu.lock();
        let Some(pos) = guard.items.iter().position(|it| it.id == id) else {
            return false;
        };
        let item = guard.items.remove(pos);
        self.commit(&mut guard, vec![item])
    }

    pub fn clear(&self, keep_favorites: bool) -> bool {
        let mut guard = self.mu.lock();
        let (kept, removed) = std::mem::take(&mut guard.items)
            .into_iter()
            .partition(|it| keep_favorites && it.favorite);
        guard.items = kept;
        self.commit(&mut guard, removed)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_history_recovers_original_pixels_after_tray_release() {
        let root = std::env::temp_dir().join(format!("ys-history-{}-{}", std::process::id(), Utc::now().timestamp_micros()));
        let store = HistoryStore {
            mu: Mutex::new(HistoryIndex::default()),
            thumbs_dir: root.join("thumbs"),
            originals_dir: root.join("originals"),
            index_path: root.join("index.json"),
        };
        fs::create_dir_all(&store.originals_dir).unwrap();
        let pixels = [11, 33, 55, 0, 9, 7, 5, 231].repeat(510);
        let png = crate::commands::encode_rgba_to_png_bytes(&pixels, 510, 2).unwrap();
        store.record_screenshot(&pixels, (510, 2), String::new(), Some(&png), 200, 30);
        let id = store.mu.lock().items[0].id.clone();
        assert_eq!(store.read_full_image_bytes(&id).unwrap(), png);
        drop(png);
        let bytes = store.read_full_image_bytes(&id).unwrap();
        assert_eq!(image::load_from_memory(&bytes).unwrap().into_rgba8().into_raw(), pixels);
        assert!(store.clear(false));
        assert!(store.read_full_image_bytes(&id).is_none());
        fs::remove_file(store.index_path).unwrap();
        fs::remove_dir(store.thumbs_dir).unwrap();
        fs::remove_dir(store.originals_dir).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn failed_index_commit_preserves_favorites_and_assets() {
        let root = std::env::temp_dir().join(format!("prism-history-{}", std::process::id()));
        let store = HistoryStore {
            mu: Mutex::new(HistoryIndex::default()),
            thumbs_dir: root.join("thumbs"),
            originals_dir: root.join("originals"),
            index_path: root.join("index.json"),
        };
        store.add_screenshot(&[255; 16], 2, 2, String::new(), 200, 30);
        let id = store.mu.lock().items[0].id.clone();
        assert_eq!(store.toggle_favorite(&id), Some(true));
        let blocked = store.index_path.with_added_extension("tmp");
        fs::create_dir(&blocked).unwrap();
        assert!(!store.delete_item(&id));
        assert!(store.mu.lock().items[0].favorite);
        assert!(store.read_full_image_bytes(&id).unwrap().starts_with(b"\x89PNG"));
        fs::remove_dir(&blocked).unwrap();
        assert!(store.clear(true));
        assert_eq!(store.mu.lock().items.len(), 1);
        assert!(store.clear(false));
        assert!(store.read_full_image_bytes(&id).is_none());
        assert!(!super::super::backup_path(&store.index_path).exists());
        fs::remove_file(store.index_path).unwrap();
        fs::remove_dir(store.thumbs_dir).unwrap();
        fs::remove_dir(store.originals_dir).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
