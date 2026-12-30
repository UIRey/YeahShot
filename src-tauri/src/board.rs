//! Lightweight PureRef-style Infinite Canvas Board ("画板")
//!
//! - Stores up to 150 items with disk persistence (`board/layout.json` + `board/img_{id}.png`)
//!   when not in incognito mode, so closing the board releases all in-memory image caches.
//! - Serves full-res PNGs at `/staged/{id}` and lazy 1440px previews at `/staged/{id}?preview=1`.
//! - Composes horizontal, vertical, grid, and freeform collages purely in Rust from original PNGs.

use crate::commands::{self, AppState, StagedClipDto};
use crate::pin::{PinData, PinKind};
use crate::storage::history::HistoryKind;
use arboard::{Clipboard, ImageData};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use chrono::Local;
use image::{imageops::FilterType, GenericImageView, ImageBuffer, Rgba, RgbaImage};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewUrl, WebviewWindowBuilder};

pub const MAX_BOARD_ITEMS: usize = 150;
pub const BOARD_LAYOUT_VERSION: u32 = 2;
const THUMB_MAX_EDGE: u32 = 480;
const PREVIEW_MAX_EDGE: u32 = 1440;
const MAX_COLLAGE_DIM: u32 = 8192;
const MAX_COLLAGE_PIXELS: u64 = 48_000_000;
const MAX_EXTERNAL_FILE_BYTES: u64 = 40 * 1024 * 1024;
const MAX_TEXT_FILE_BYTES: u64 = 512 * 1024;
const MAX_TEXT_CHARS: usize = 24_000;
const MAX_DIR_IMPORT_FILES: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardLod {
    Low,
    Mid,
    Full,
}

fn default_item_kind() -> String {
    "image".to_string()
}

static NEXT_BOARD_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardViewport {
    pub pan_x: f64,
    pub pan_y: f64,
    pub zoom: f64,
}

impl Default for BoardViewport {
    fn default() -> Self {
        Self {
            pan_x: 0.0,
            pan_y: 0.0,
            zoom: 1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardGroup {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardItem {
    pub id: String,
    #[serde(default = "default_item_kind")]
    pub kind: String, // "image" | "gif" | "text"
    pub width: u32,
    pub height: u32,
    pub x: f64,
    pub y: f64,
    pub display_w: f64,
    pub display_h: f64,
    pub z_index: i32,
    pub depth: u8,
    pub is_collage: bool,
    pub created_label: String,
    #[serde(default)]
    pub pinned_pos: bool,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub text_content: Option<String>,
    #[serde(default)]
    pub text_secondary: Option<String>,
    #[serde(default)]
    pub text_style: Option<String>, // "note" | "code" | "link" | "color" | "translate"
    #[serde(default)]
    pub source_label: Option<String>,
}

impl BoardItem {
    fn valid_geometry(&self) -> bool {
        self.width > 0 && self.height > 0
            && self.x.is_finite() && self.y.is_finite()
            && self.display_w.is_finite() && self.display_w > 0.0
            && self.display_h.is_finite() && self.display_h > 0.0
    }

    pub fn to_staged_dto(&self) -> StagedClipDto {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardLayoutFile {
    #[serde(default, skip_serializing_if="Vec::is_empty")]
    others: Vec<BoardLayoutFile>,
    #[serde(default, skip_serializing_if="std::collections::BTreeMap::is_empty")]
    revisions: std::collections::BTreeMap<String, Vec<BoardItem>>,
    #[serde(default)]
    last_opened: i64,
    #[serde(default = "default_layout_version")]
    pub version: u32,
    #[serde(default = "default_board_id")]
    pub board_id: String,
    #[serde(default = "default_board_name")]
    pub board_name: String,
    // A missing list is not an intentional empty board.
    pub items: Vec<BoardItem>,
    #[serde(default)]
    pub groups: Vec<BoardGroup>,
    #[serde(default)]
    pub viewport: BoardViewport,
    #[serde(default = "default_arrange_mode")]
    pub arrange_mode: String,
    #[serde(default = "default_true")]
    pub show_grid: bool,
    #[serde(default)]
    pub always_on_top: bool,
    #[serde(default = "default_true")]
    pub hide_on_capture: bool,
    #[serde(default)]
    pub window_bounds: Option<(i32, i32, u32, u32)>,
}

fn default_layout_version() -> u32 { 1 }
fn default_board_id() -> String { "default".to_string() }
fn default_board_name() -> String { "临时收集".to_string() }
fn default_arrange_mode() -> String { "auto".to_string() }
fn default_true() -> bool { true }

impl Default for BoardLayoutFile {
    fn default() -> Self {
        Self {
            others: Vec::new(), revisions: Default::default(), last_opened: 0, version: BOARD_LAYOUT_VERSION,
            board_id: default_board_id(),
            board_name: default_board_name(),
            items: Vec::new(),
            groups: Vec::new(),
            viewport: BoardViewport::default(),
            arrange_mode: "auto".to_string(),
            show_grid: true,
            always_on_top: false,
            hide_on_capture: true,
            window_bounds: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardStateDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_report: Option<ImportReport>,
    // Older cutouts belong to the same live card, not to separate board items.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub revision_owners: std::collections::BTreeMap<String, String>,
    pub version: u32,
    pub board_id: String,
    pub board_name: String,
    pub items: Vec<BoardItem>,
    pub groups: Vec<BoardGroup>,
    pub viewport: BoardViewport,
    pub arrange_mode: String,
    pub show_grid: bool,
    pub always_on_top: bool,
    pub hide_on_capture: bool,
    pub incognito: bool,
    pub max_items: usize,
    pub save_failed: bool,
    pub load_failed: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardLayoutPatch {
    pub board_id: String,
    pub incognito: bool,
    pub items: Vec<BoardItem>,
    pub groups: Vec<BoardGroup>,
    pub viewport: BoardViewport,
    pub arrange_mode: String,
    pub show_grid: bool,
    pub always_on_top: bool,
    pub hide_on_capture: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FreeCollageItem {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub z_index: i32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollageRequest {
    pub origin: ExportOrigin,
    pub mode: String, // "horizontal" | "vertical" | "grid" | "free"
    pub item_ids: Vec<String>,
    #[serde(default)]
    pub text_cards: HashMap<String, String>,
    #[serde(default)]
    pub free_items: Vec<FreeCollageItem>,
    #[serde(default = "default_true")]
    pub align_max: bool,
    #[serde(default = "default_gap")]
    pub gap: u32,
    #[serde(default = "default_padding")]
    pub padding: u32,
    #[serde(default)]
    pub corner_radius: u32,
    #[serde(default = "default_bg")]
    pub background: String, // "transparent" | "dark" | "light"
    pub action: String,     // "copy" | "save" | "saveAs"
    pub custom_path: Option<String>,
    #[serde(default = "default_true")]
    pub add_to_board: bool,
}

fn default_gap() -> u32 { 16 }
fn default_padding() -> u32 { 20 }
fn default_bg() -> String { "dark".to_string() }

type Media = (Arc<Vec<u8>>, &'static str);

// Originals awaiting a successful write and private originals live outside this LRU.
#[derive(Default)]
struct PreviewCache {
    entries: std::collections::VecDeque<(String, BoardLod, Media)>,
    bytes: usize,
}

impl PreviewCache {
    const BUDGET: usize = 24 * 1024 * 1024;

    fn get(&mut self, id: &str, lod: BoardLod) -> Option<Media> {
        let pos = self.entries.iter().position(|(key, level, _)| key == id && *level == lod)?;
        let hit = self.entries.remove(pos)?;
        let media = hit.2.clone();
        self.entries.push_back(hit);
        Some(media)
    }

    fn put(&mut self, id: &str, lod: BoardLod, media: Media) {
        let size = media.0.capacity();
        if size > Self::BUDGET { return; }
        while self.bytes + size > Self::BUDGET {
            let Some((_, _, old)) = self.entries.pop_front() else { break };
            self.bytes -= old.0.capacity();
        }
        self.bytes += size;
        self.entries.push_back((id.to_owned(), lod, media));
    }

    fn remove(&mut self, id: &str) {
        self.entries.retain(|(key, _, media)| {
            if key != id { return true; }
            self.bytes -= media.0.capacity();
            false
        });
    }
}

pub struct BoardStore {
    // Never held while awaiting network, filesystem or decode work.
    import_epoch: parking_lot::Mutex<u64>,
    layout_writer: parking_lot::Mutex<()>,
    asset_commit: Arc<parking_lot::Mutex<()>>,
    pending_removals: parking_lot::Mutex<Vec<String>>,
    load_failed: std::sync::atomic::AtomicBool,
    save_failed: std::sync::atomic::AtomicBool,
    root_override: Option<PathBuf>,
    layout: RwLock<BoardLayoutFile>,
    loaded: RwLock<bool>,
    /// In-memory original PNG/GIF cache (always used in incognito mode; cleared on window hide in persistent mode)
    mem_pngs: RwLock<HashMap<String, Arc<Vec<u8>>>>,
    previews: parking_lot::Mutex<PreviewCache>,
    // Same item always uses the same lane. Bound simultaneous preview decodes.
    decode_lanes: [parking_lot::Mutex<()>; 3],
}

impl BoardStore {
    pub fn new() -> Self {
        Self {
            import_epoch: Default::default(),
            layout_writer: parking_lot::Mutex::new(()),
            asset_commit: Default::default(),
            pending_removals: parking_lot::Mutex::new(Vec::new()),
            load_failed: Default::default(),
            save_failed: std::sync::atomic::AtomicBool::new(false),
            root_override: None,
            layout: RwLock::new(BoardLayoutFile::default()),
            loaded: RwLock::new(false),
            mem_pngs: RwLock::new(HashMap::new()),
            previews: Default::default(),
            decode_lanes: Default::default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn open_at(root: PathBuf) -> Self {
        Self {
            import_epoch: Default::default(),
            layout_writer: parking_lot::Mutex::new(()),
            asset_commit: Default::default(),
            pending_removals: parking_lot::Mutex::new(Vec::new()),
            load_failed: Default::default(),
            save_failed: std::sync::atomic::AtomicBool::new(false),
            root_override: Some(root),
            layout: RwLock::new(BoardLayoutFile::default()),
            loaded: RwLock::new(false),
            mem_pngs: RwLock::new(HashMap::new()),
            previews: Default::default(),
            decode_lanes: Default::default(),
        }
    }

    pub fn root_dir(&self) -> PathBuf {
        self.root_override
            .clone()
            .unwrap_or_else(|| crate::storage::app_data_root().join("board"))
    }

    fn layout_path(&self) -> PathBuf {
        self.root_dir().join("layout.json")
    }

    fn img_path(&self, id: &str) -> PathBuf {
        self.root_dir().join(format!("img_{id}.png"))
    }

    fn gif_path(&self, id: &str) -> PathBuf {
        self.root_dir().join(format!("img_{id}.gif"))
    }

    fn preview_path(&self, id: &str) -> PathBuf {
        self.root_dir().join(format!("prev_{id}.png"))
    }

    fn thumb_path(&self, id: &str) -> PathBuf {
        self.root_dir().join(format!("thumb_{id}.png"))
    }

    fn thumb_jpg_path(&self, id: &str) -> PathBuf {
        self.root_dir().join(format!("thumb_{id}.jpg"))
    }

    fn is_safe_id(id: &str) -> bool {
        !id.is_empty()
            && id.len() <= 40
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }

    fn check_layout_writable(&self) -> Result<(), String> {
        if self.load_failed.load(Ordering::Acquire) {
            return Err("无法读取原画板，已暂停保存。请检查文件后重启".into());
        }
        Ok(())
    }

    fn valid_layout(file: &BoardLayoutFile) -> bool {
        let mut boards = std::collections::HashSet::new();
        let mut assets = std::collections::HashSet::new();
        for board in std::iter::once(file).chain(&file.others) {
            if !boards.insert(&board.board_id)
                || (board.version >= 2 && board.board_id.trim().is_empty())
                || board.viewport.zoom <= 0.0
                || board.revisions.keys().any(|id| !board.items.iter().any(|item| &item.id == id))
            {
                return false;
            }
        }
        file.others.iter().all(|board| board.others.is_empty())
            && file.all_assets().all(|item| {
                Self::is_safe_id(&item.id) && assets.insert(item.id.as_str())
                    && matches!(item.kind.as_str(), "image" | "gif" | "text")
                    && item.valid_geometry()
            })
    }

    // An unreadable or newer layout must never be mistaken for an empty board.
    // Only trust the temporary snapshot when neither committed file exists.
    fn read_layout(&self) -> Result<Option<(BoardLayoutFile, String, bool)>, String> {
        let dir = self.root_dir();
        let mut damaged = false;
        for name in ["layout.json", "layout.backup.json", "layout.json.tmp"] {
            if damaged && name == "layout.json.tmp" {
                break;
            }
            let raw = match fs::read(dir.join(name)) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("读取画板失败：{e}")),
            };
            let file = match serde_json::from_slice::<BoardLayoutFile>(&raw) {
                Ok(file) => file,
                Err(_) => {
                    // The next schema may not deserialize as a BoardLayoutFile.
                    // Never let a compatible older mirror replace such a file.
                    #[derive(Deserialize)]
                    struct VersionOnly { version: u64 }
                    if serde_json::from_slice::<VersionOnly>(&raw)
                        .is_ok_and(|v| v.version > u64::from(BOARD_LAYOUT_VERSION))
                    {
                        return Err("画板由更高版本创建".into());
                    }
                    damaged = true;
                    continue;
                }
            };
            if file.version > BOARD_LAYOUT_VERSION
                || file.others.iter().any(|b| b.version > BOARD_LAYOUT_VERSION)
            {
                return Err("画板由更高版本创建".into());
            }
            if !Self::valid_layout(&file) {
                damaged = true;
                continue;
            }
            if name == "layout.json.tmp" {
                fs::rename(dir.join(name), self.layout_path()).map_err(|e| e.to_string())?;
            }
            let text = String::from_utf8(raw).map_err(|e| e.to_string())?;
            return Ok(Some((file, text, name != "layout.json")));
        }
        if damaged { Err("画板文件损坏".into()) } else { Ok(None) }
    }

    /// Lazily loads persisted board layout from disk once (skipped if already loaded).
    /// Safely backs up v1 `layout.json` to `layout.v1.bak.json` before upgrading to v2.
    pub fn ensure_loaded(&self, incognito: bool) {
        if *self.loaded.read() {
            return;
        }
        let mut loaded_guard = self.loaded.write();
        if *loaded_guard {
            return;
        }
        *loaded_guard = true;
        if incognito {
            return;
        }
        let (mut file, raw, recovered) = match self.read_layout() {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => return,
            Err(error) => {
                self.load_failed.store(true, Ordering::Release);
                self.save_failed.store(true, Ordering::Release);
                crate::diagnostics::append_log("ERROR", &error);
                return;
            }
        };
        let needs_migration = file.version < BOARD_LAYOUT_VERSION;
        if needs_migration {
            let bak = self.root_dir().join("layout.v1.bak.json");
            if !bak.exists() {
                let _ = fs::write(&bak, &raw);
            }
            file.version = BOARD_LAYOUT_VERSION;
            if file.board_id.trim().is_empty() {
                file.board_id = default_board_id();
            }
            if file.board_name.trim().is_empty() {
                file.board_name = default_board_name();
            }
            // Unified main window defaults to non-always-on-top; user can toggle pin-on-top anytime.
            file.always_on_top = false;
        }
        // The active layout and the shelf share one namespace for media files.
        // A temporarily missing original should not erase its placement,
        // group or undo history on the next viewport autosave.
        let validate = |board: &mut BoardLayoutFile| {
            board.viewport.zoom = board.viewport.zoom.clamp(0.1, 8.0);
            board.revisions.retain(|_, history| !history.is_empty());
            let used: std::collections::HashSet<_> = board.items.iter()
                .filter_map(|i| i.group_id.as_deref()).collect();
            board.groups.retain(|g| used.contains(g.id.as_str()));
        };
        validate(&mut file);
        for other in &mut file.others { validate(other); }
        // Advance monotonic id counter past any persisted numeric suffix
        let mut max_seq = 0u64;
        for it in file.all_assets() {
            if let Some(n) = it.id.strip_prefix("bd-").or_else(|| it.id.strip_prefix("st-")).and_then(|s| s.parse::<u64>().ok()) {
                if n < u64::MAX / 2 { max_seq = max_seq.max(n); }
            }
        }
        if max_seq > 0 {
            NEXT_BOARD_ID.fetch_max(max_seq + 1, Ordering::Relaxed);
        }
        legacy_assets::schedule(self, &file);
        *self.layout.write() = file;
        drop(loaded_guard);
        if needs_migration || recovered {
            self.persist_layout(false);
        }
    }

    fn persist_layout(&self, incognito: bool) {
        // Save failures remain visible in state_dto until a successful retry.
        let _ = self.try_persist_layout(incognito);
    }

    fn persist_removals(&self, ids: Vec<String>, incognito: bool) {
        if incognito {
            for id in ids { self.delete_backing_files(&id, true); }
        } else {
            self.pending_removals.lock().extend(ids);
            self.persist_layout(false);
        }
    }

    fn try_persist_layout(&self, incognito: bool) -> Result<(), String> {
        if incognito { return Ok(()); }
        // Serialize snapshot + replacement so an older snapshot cannot overwrite a newer one.
        let _writer = self.layout_writer.lock();
        let result = self.write_layout_snapshot(&self.layout.read());
        self.save_failed.store(result.is_err(), Ordering::Release);
        result
    }

    fn write_layout_snapshot(&self, snap: &BoardLayoutFile) -> Result<(), String> {
        self.check_layout_writable()?;
        if !Self::valid_layout(snap) {
            return Err("画板数据异常，已保留上次保存的内容".into());
        }
        let dir = self.root_dir();
        let failure = |_| "画板未保存，请检查存储空间和目录权限".to_string();
        fs::create_dir_all(&dir).map_err(failure)?;

        // Retain failed asset writes in memory until retry succeeds.
        let mut pending = self.mem_pngs.write();
        if !pending.is_empty() {
            for item in snap.all_assets() {
                if let Some(bytes) = pending.get(&item.id) {
                    let path = if item.kind == "gif" { self.gif_path(&item.id) } else { self.img_path(&item.id) };
                    commands::write_export_bytes(path, false, bytes.as_slice())?;
                    pending.remove(&item.id);
                }
            }
        }
        drop(pending);
        let json = serde_json::to_vec(&snap).map_err(|_| "画板未保存".to_string())?;
        let tmp = dir.join("layout.json.tmp");
        fs::write(&tmp, &json).map_err(failure)?;
        fs::rename(&tmp, self.layout_path()).map_err(failure)?;
        // Mirror the committed state, not the previous one: restoring an old
        // index after a clear could bring back deleted notes.
        let backup = dir.join("layout.backup.json");
        if let Err(e) = commands::write_export_bytes(backup.clone(), false, &json) {
            let _ = fs::remove_file(backup);
            crate::diagnostics::append_log("WARN", &format!("画板备份失败：{e}"));
        }
        self.pending_removals.lock().retain(|id| {
            if snap.all_assets().any(|item| item.id == *id) { return true; }
            self.delete_backing_files(id, false);
            false
        });
        Ok(())
    }

    /// Drops in-memory image caches when board closes (persistent mode only) to keep idle RAM ~11 MiB.
    pub fn release_memory_cache(&self, incognito: bool) {
        if !incognito {
            // Normal-mode originals in memory are awaiting a successful disk write.
            *self.previews.lock() = PreviewCache::default();
        }
    }

    pub fn count(&self, incognito: bool) -> usize {
        self.ensure_loaded(incognito);
        self.layout.read().items.len()
    }

    pub fn hide_on_capture(&self, incognito: bool) -> bool {
        self.ensure_loaded(incognito);
        self.layout.read().hide_on_capture
    }

    pub fn always_on_top(&self, incognito: bool) -> bool {
        self.ensure_loaded(incognito);
        self.layout.read().always_on_top
    }

    pub fn state_dto(&self, incognito: bool) -> BoardStateDto {
        self.ensure_loaded(incognito);
        let l = self.layout.read();
        BoardStateDto {
            import_report: None,
            revision_owners: l.revisions.iter().flat_map(|(current, versions)| {
                versions.iter().map(move |v| (v.id.clone(), current.clone()))
            }).collect(),
            version: l.version,
            board_id: l.board_id.clone(),
            board_name: l.board_name.clone(),
            items: l.items.clone(),
            groups: l.groups.clone(),
            viewport: l.viewport.clone(),
            arrange_mode: l.arrange_mode.clone(),
            show_grid: l.show_grid,
            always_on_top: l.always_on_top,
            hide_on_capture: l.hide_on_capture,
            incognito,
            max_items: MAX_BOARD_ITEMS,
            load_failed: self.load_failed.load(Ordering::Acquire),
            save_failed: self.save_failed.load(Ordering::Acquire),
        }
    }

    pub fn staged_dtos(&self, incognito: bool) -> Vec<StagedClipDto> {
        self.ensure_loaded(incognito);
        self.layout
            .read()
            .items
            .iter()
            .rev()
            .map(BoardItem::to_staged_dto)
            .collect()
    }

    pub(crate) fn is_active_board(&self,id:&str)->bool{self.layout.read().board_id==id}

    pub fn get_item(&self, id: &str, incognito: bool) -> Option<BoardItem> {
        self.ensure_loaded(incognito);
        self.layout.read().items.iter().find(|i| i.id == id).cloned()
    }

    /// Reads media bytes + MIME for a board item at the requested LOD tier (`Low`=480px, `Mid`=1440px, `Full`=original).
    pub fn read_media_bytes(&self, id: &str, lod: BoardLod, incognito: bool) -> Option<(Vec<u8>, &'static str)> {
        let (data, mime) = self.shared_media(id, lod, incognito)?;
        // Tauri responses require owned bytes. Keep this copy at the transport boundary.
        Some((Arc::unwrap_or_clone(data), mime))
    }

    pub(crate) fn shared_media(&self, id: &str, lod: BoardLod, incognito: bool) -> Option<Media> {
        if !Self::is_safe_id(id) { return None; }
        self.ensure_loaded(incognito);
        let (gif, edge) = {
            let layout = self.layout.read();
            let item = layout.items.iter()
                .chain(layout.revisions.values().flatten())
                .chain(layout.others.iter().filter(|_| lod == BoardLod::Low).flat_map(|b| b.items.iter()))
                .find(|item| item.id == id)?;
            if item.kind == "text" { return None; }
            (item.kind == "gif", item.width.max(item.height))
        };
        let lod = if gif && lod != BoardLod::Full { BoardLod::Low } else { lod };
        let original = || {
            if let Some(bytes) = self.mem_pngs.read().get(id) { return Some(bytes.clone()); }
            if incognito || self.load_failed.load(Ordering::Acquire) { return None; }
            let path = if gif { self.gif_path(id) } else { self.img_path(id) };
            fs::read(path).ok().map(Arc::new)
        };
        let mime = if gif { "image/gif" } else { "image/png" };
        if lod == BoardLod::Full { return Some((original()?, mime)); }
        if let Some(hit) = self.previews.lock().get(id, lod) { return Some(hit); }
        let lane = id.bytes().fold(0usize, |n, b| n.wrapping_mul(31).wrapping_add(b as usize)) % self.decode_lanes.len();
        let _permit = self.decode_lanes[lane].lock();
        if let Some(hit) = self.previews.lock().get(id, lod) { return Some(hit); }
        let low = lod == BoardLod::Low;
        let target = if low { THUMB_MAX_EDGE } else { PREVIEW_MAX_EDGE };
        let path = if low { self.thumb_path(id) } else { self.preview_path(id) };
        let disk = if incognito || self.load_failed.load(Ordering::Acquire) { None } else {
            low.then(|| fs::read(self.thumb_jpg_path(id)).ok()).flatten()
                .map(|v| (Arc::new(v), "image/jpeg"))
                .or_else(|| fs::read(&path).ok().map(|v| (Arc::new(v), "image/png")))
        };
        let media = if let Some(hit) = disk { hit } else {
            let bytes = original()?;
            let generated = if gif {
                let (w, h, pixels) = decode_gif_first_frame(&bytes)?;
                let png = commands::encode_rgba_to_png_bytes(&pixels, w, h)?;
                Some((make_preview_png(&png, target).unwrap_or(png), "image/png"))
            } else if edge > 0 && edge <= target {
                None
            } else if low {
                make_low_lod_bytes(&bytes, target)
            } else {
                make_preview_png(&bytes, target).map(|v| (v, "image/png"))
            };
            if let Some((preview, kind)) = generated {
                if !incognito && !self.load_failed.load(Ordering::Acquire) {
                    let path = if kind == "image/jpeg" { self.thumb_jpg_path(id) } else { path };
                    let _ = fs::write(path, &preview);
                }
                (Arc::new(preview), kind)
            } else { (bytes, mime) }
        };
        let layout = self.layout.read();
        if !layout.all_assets().any(|i| i.id == id) { return None; }
        self.previews.lock().put(id, lod, media.clone());
        Some(media)
    }

    /// Reads original or 1440px-preview PNG bytes for a board item.
    pub fn read_png_bytes(&self, id: &str, preview: bool, incognito: bool) -> Option<Vec<u8>> {
        let lod = if preview { BoardLod::Mid } else { BoardLod::Full };
        self.read_media_bytes(id, lod, incognito).map(|(b, _)| b)
    }

    pub fn decode_rgba(&self, id: &str, incognito: bool) -> Result<(u32, u32, Vec<u8>), String> {
        let (bytes, mime) = self
            .shared_media(id, BoardLod::Full, incognito)
            .ok_or_else(|| "画板中未找到该图片".to_string())?;
        if mime == "image/gif" || bytes.starts_with(b"GIF8") {
            return decode_gif_first_frame(&bytes).ok_or_else(|| "解码 GIF 首帧失败".to_string());
        }
        let img = image::load_from_memory(&bytes)
            .map_err(|e| format!("解码图片失败: {e}"))?
            .into_rgba8();
        let (w, h) = img.dimensions();
        Ok((w, h, img.into_raw()))
    }

    /// Inserts a new image into the board, placing it cleanly without disturbing manually arranged items.
    pub fn push_image(
        &self,
        width: u32,
        height: u32,
        png_bytes: Vec<u8>,
        depth: u8,
        is_collage: bool,
        anchor: Option<(f64, f64)>,
        incognito: bool,
    ) -> BoardItem {
        self.ensure_loaded(incognito);
        let seq = NEXT_BOARD_ID.fetch_add(1, Ordering::Relaxed);
        let id = if incognito { format!("private-{seq}") } else { format!("bd-{seq}") };

        if incognito || self.load_failed.load(Ordering::Acquire) {
            self.mem_pngs.write().insert(id.clone(), Arc::new(png_bytes));
        } else {
            let dir = self.root_dir();
            let _ = fs::create_dir_all(&dir);
            if commands::write_export_bytes(self.img_path(&id), false, &png_bytes).is_err() {
                self.mem_pngs.write().insert(id.clone(), Arc::new(png_bytes));
            }
        }

        self.insert_item_record(
            id,
            "image".to_string(),
            width,
            height,
            None,
            depth,
            is_collage,
            anchor,
            None,
            None,
            None,
            None,
            incognito,
        )
    }

    /// Inserts an animated GIF into the board, preserving all frames verbatim on disk/memory.
    pub fn push_gif(
        &self,
        width: u32,
        height: u32,
        gif_bytes: Vec<u8>,
        anchor: Option<(f64, f64)>,
        source_label: Option<String>,
        incognito: bool,
    ) -> BoardItem {
        self.ensure_loaded(incognito);
        let seq = NEXT_BOARD_ID.fetch_add(1, Ordering::Relaxed);
        let id = if incognito { format!("private-{seq}") } else { format!("bd-{seq}") };

        if incognito || self.load_failed.load(Ordering::Acquire) {
            self.mem_pngs.write().insert(id.clone(), Arc::new(gif_bytes));
        } else {
            let dir = self.root_dir();
            let _ = fs::create_dir_all(&dir);
            if commands::write_export_bytes(self.gif_path(&id), false, &gif_bytes).is_err() {
                self.mem_pngs.write().insert(id.clone(), Arc::new(gif_bytes));
            }
        }

        self.insert_item_record(
            id,
            "gif".to_string(),
            width,
            height,
            None,
            1,
            false,
            anchor,
            None,
            None,
            None,
            source_label,
            incognito,
        )
    }

    /// Copies an existing on-disk animated `.gif` into the board without re-encoding.
    pub fn push_linked_gif(
        &self,
        src_path: &Path,
        anchor: Option<(f64, f64)>,
        source_label: Option<String>,
        incognito: bool,
    ) -> Result<BoardItem, String> {
        self.ensure_loaded(incognito);
        let bytes = fs::read(src_path).map_err(|e| format!("读取 GIF 失败: {e}"))?;
        let (width, height) = gif_dimensions(&bytes).ok_or_else(|| "无法读取 GIF 尺寸".to_string())?;
        let seq = NEXT_BOARD_ID.fetch_add(1, Ordering::Relaxed);
        let id = if incognito { format!("private-{seq}") } else { format!("bd-{seq}") };

        if incognito || self.load_failed.load(Ordering::Acquire) {
            self.mem_pngs.write().insert(id.clone(), Arc::new(bytes));
        } else {
            let dst = self.gif_path(&id);
            crate::platform::snapshot_file(src_path, &dst).map_err(|e| e.to_string())?;
        }

        Ok(self.insert_item_record(
            id,
            "gif".to_string(),
            width,
            height,
            None,
            1,
            false,
            anchor,
            None,
            None,
            None,
            source_label,
            incognito,
        ))
    }

    /// Inserts a text/code/link/color/translation card directly into the board layout.
    pub fn push_text(
        &self,
        text: String,
        secondary: Option<String>,
        style: Option<String>,
        source_label: Option<String>,
        anchor: Option<(f64, f64)>,
        incognito: bool,
    ) -> BoardItem {
        self.ensure_loaded(incognito);
        let trimmed: String = text.trim().chars().take(MAX_TEXT_CHARS).collect();
        let sec_clean = secondary
            .map(|s| s.trim().chars().take(MAX_TEXT_CHARS).collect::<String>())
            .filter(|s| !s.is_empty());
        let resolved_style = style
            .filter(|s| matches!(s.as_str(), "note" | "code" | "link" | "color" | "translate"))
            .unwrap_or_else(|| classify_text_style(&trimmed).to_string());
        let (dw, dh) = initial_text_card_size(&trimmed, sec_clean.as_deref(), &resolved_style);
        let seq = NEXT_BOARD_ID.fetch_add(1, Ordering::Relaxed);
        let id = if incognito { format!("private-{seq}") } else { format!("bd-{seq}") };

        self.insert_item_record(
            id,
            "text".to_string(),
            dw.round() as u32,
            dh.round() as u32,
            Some((dw, dh)),
            1,
            false,
            anchor,
            Some(trimmed),
            sec_clean,
            Some(resolved_style),
            source_label.filter(|s| !s.trim().is_empty()),
            incognito,
        )
    }

    /// Import an independent copy without re-encoding the PNG.
    pub fn push_linked_png(
        &self,
        src_path: &Path,
        depth: u8,
        is_collage: bool,
        anchor: Option<(f64, f64)>,
        incognito: bool,
    ) -> Result<BoardItem, String> {
        self.ensure_loaded(incognito);
        let (width, height) = image::image_dimensions(src_path)
            .map_err(|e| format!("无法读取图片尺寸: {e}"))?;
        let seq = NEXT_BOARD_ID.fetch_add(1, Ordering::Relaxed);
        let id = if incognito { format!("private-{seq}") } else { format!("bd-{seq}") };

        if incognito || self.load_failed.load(Ordering::Acquire) {
            let bytes = fs::read(src_path).map_err(|e| format!("读取图片失败: {e}"))?;
            self.mem_pngs.write().insert(id.clone(), Arc::new(bytes));
        } else {
            let dst = self.img_path(&id);
            crate::platform::snapshot_file(src_path, &dst).map_err(|e| e.to_string())?;
        }

        Ok(self.insert_item_record(
            id,
            "image".to_string(),
            width,
            height,
            None,
            depth,
            is_collage,
            anchor,
            None,
            None,
            None,
            None,
            incognito,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_item_record(
        &self,
        id: String,
        kind: String,
        width: u32,
        height: u32,
        explicit_display: Option<(f64, f64)>,
        depth: u8,
        is_collage: bool,
        anchor: Option<(f64, f64)>,
        text_content: Option<String>,
        text_secondary: Option<String>,
        text_style: Option<String>,
        source_label: Option<String>,
        incognito: bool,
    ) -> BoardItem {
        let (dw, dh) = explicit_display.unwrap_or_else(|| initial_display_size(width, height));
        let mut evicted_ids: Vec<String> = Vec::new();
        let item = {
            let mut l = self.layout.write();
            while l.items.len() >= MAX_BOARD_ITEMS {
                // Only rotate out oldest unpinned, ungrouped, non-text auto-collected items.
                // Never silently delete user-curated (pinned, grouped, or text) cards.
                if let Some(pos) = l
                    .items
                    .iter()
                    .position(|it| !it.pinned_pos && it.group_id.is_none() && it.kind != "text")
                {
                    let old = l.items.remove(pos);
                    evicted_ids.push(old.id);
                    l.forget_versions(&mut evicted_ids);
                } else {
                    break;
                }
            }

            let max_z = l.items.iter().map(|i| i.z_index).max().unwrap_or(0);
            let (x, y) = if let Some((ax, ay)) = anchor {
                (ax - dw * 0.5, ay - dh * 0.5)
            } else {
                find_free_spot(&l.items, dw, dh)
            };

            let item = BoardItem {
                id,
                kind,
                width,
                height,
                x,
                y,
                display_w: dw,
                display_h: dh,
                z_index: max_z.saturating_add(1),
                depth,
                is_collage,
                created_label: Local::now().format("%H:%M:%S").to_string(),
                pinned_pos: anchor.is_some(),
                group_id: None,
                text_content,
                text_secondary,
                text_style,
                source_label,
            };
            l.items.push(item.clone());
            if l.arrange_mode == "auto" && anchor.is_none() {
                auto_pack_unpinned(&mut l.items);
                l.items.last().cloned().unwrap_or(item)
            } else {
                item
            }
        };

        self.persist_removals(evicted_ids, incognito);
        item
    }

    pub fn remove_items(&self, ids: &[String], incognito: bool) -> BoardStateDto {
        self.ensure_loaded(incognito);
        let set: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut removed = Vec::new();
        {
            let mut l = self.layout.write();
            l.items.retain(|i| {
                if !set.contains(i.id.as_str()) { return true; }
                removed.push(i.id.clone());
                false
            });
            l.forget_versions(&mut removed);
            let used_groups: std::collections::HashSet<String> = l
                .items
                .iter()
                .filter_map(|i| i.group_id.clone())
                .collect();
            l.groups.retain(|g| used_groups.contains(&g.id));
            if l.arrange_mode == "auto" {
                auto_pack_unpinned(&mut l.items);
            }
        }
        self.persist_removals(removed, incognito);
        self.state_dto(incognito)
    }

    fn import_guard(&self, expected: u64) -> Result<parking_lot::MutexGuard<'_,u64>,String> {
        let epoch=self.import_epoch.lock();
        if *epoch != expected { return Err("画板已切换或清空，请重新添加".into()); }
        Ok(epoch)
    }

    pub fn clear_all(&self, incognito: bool) {
        let mut epoch=self.import_epoch.lock();
        *epoch=epoch.wrapping_add(1);
        self.ensure_loaded(incognito);
        let old_ids: Vec<String> = {
            let mut l = self.layout.write();
            let ids = l.items.iter().chain(l.revisions.values().flatten()).map(|i| i.id.clone()).collect();
            l.revisions.clear();
            l.items.clear();
            l.groups.clear();
            l.viewport = BoardViewport::default();
            l.arrange_mode = "auto".to_string();
            ids
        };
        self.persist_removals(old_ids, incognito);
        // persist_removals already releases exactly the removed private assets.
        *self.previews.lock() = PreviewCache::default();
    }

    pub fn apply_layout_patch(&self, patch: BoardLayoutPatch, incognito: bool) -> Result<(), String> {
        if patch.incognito != incognito { return Err("画板已切换".into()); }
        self.ensure_loaded(incognito);
        {
            let mut l = self.layout.write();
            if patch.board_id != l.board_id { return Err("画板已切换".into()); }
            // Validate before swapping revisions: an invalid patch must not
            // change even the in-memory undo state.
            let mut seen = std::collections::HashSet::new();
            if !patch.viewport.pan_x.is_finite() || !patch.viewport.pan_y.is_finite()
                || !patch.viewport.zoom.is_finite() || patch.viewport.zoom <= 0.0
                || patch.items.iter().any(|item| !seen.insert(&item.id) || !item.valid_geometry())
            {
                return Err("画板布局异常，请重新调整后保存".into());
            }
            l.restore_versions(&patch.items);
            let originals: HashMap<_, _> =
                l.items.iter().map(|item| (item.id.as_str(), item)).collect();
            let mut next_items: Vec<BoardItem> = patch
                .items
                .into_iter()
                .filter_map(|mut item| {
                    let original = originals.get(item.id.as_str())?;
                    // Layout edits can resize the card, never its backing image.
                    item.kind.clone_from(&original.kind);
                    item.width = original.width;
                    item.height = original.height;
                    item.is_collage = original.is_collage;
                    item.depth = original.depth;
                    Some(item)
                })
                .collect();
            // Keep any item that arrived concurrently while frontend was saving
            let patched_ids: std::collections::HashSet<String> =
                next_items.iter().map(|i| i.id.clone()).collect();
            for existing in &l.items {
                if !patched_ids.contains(&existing.id) {
                    next_items.push(existing.clone());
                }
            }
            l.items = next_items;
            l.groups = patch.groups;
            l.viewport = BoardViewport {
                pan_x: patch.viewport.pan_x,
                pan_y: patch.viewport.pan_y,
                zoom: patch.viewport.zoom.clamp(0.1, 8.0),
            };
            l.arrange_mode = if patch.arrange_mode == "free" {
                "free".to_string()
            } else {
                "auto".to_string()
            };
            l.show_grid = patch.show_grid;
            l.always_on_top = patch.always_on_top;
            l.hide_on_capture = patch.hide_on_capture;
        }
        self.try_persist_layout(incognito)
    }

    pub fn set_window_bounds(&self, bounds: (i32, i32, u32, u32), incognito: bool) {
        self.ensure_loaded(incognito);
        self.layout.write().window_bounds = Some(bounds);
        self.persist_layout(incognito);
    }

    pub fn rename_board(&self, name: &str, incognito: bool) -> BoardStateDto {
        self.ensure_loaded(incognito);
        let cleaned: String = name.trim().chars().take(32).collect();
        {
            let mut l = self.layout.write();
            l.board_name = if cleaned.is_empty() {
                default_board_name()
            } else {
                cleaned
            };
        }
        self.persist_layout(incognito);
        self.state_dto(incognito)
    }

    pub fn saved_window_bounds(&self, incognito: bool) -> Option<(i32, i32, u32, u32)> {
        self.ensure_loaded(incognito);
        self.layout.read().window_bounds
    }

    fn delete_backing_files(&self, id: &str, incognito: bool) {
        self.mem_pngs.write().remove(id);
        self.previews.lock().remove(id);
        if !incognito && !self.load_failed.load(Ordering::Acquire) && Self::is_safe_id(id) {
            let _commit = self.asset_commit.lock();
            let _ = fs::remove_file(self.img_path(id));
            let _ = fs::remove_file(self.gif_path(id));
            let _ = fs::remove_file(self.preview_path(id));
            let _ = fs::remove_file(self.thumb_path(id));
            let _ = fs::remove_file(self.thumb_jpg_path(id));
        }
    }
}

#[path = "board_legacy_assets.rs"]
mod legacy_assets;

#[path = "board_library.rs"]
pub mod library;

fn gif_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let decoder = opts.read_info(std::io::Cursor::new(bytes)).ok()?;
    let w = decoder.width() as u32;
    let h = decoder.height() as u32;
    (w > 0 && h > 0).then_some((w, h))
}

fn decode_gif_first_frame(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = opts.read_info(std::io::Cursor::new(bytes)).ok()?;
    let canvas_w = decoder.width() as u32;
    let canvas_h = decoder.height() as u32;
    if canvas_w == 0 || canvas_h == 0 {
        return None;
    }
    let frame = decoder.read_next_frame().ok()??;
    let fw = frame.width as u32;
    let fh = frame.height as u32;
    let mut canvas = vec![0u8; (canvas_w as usize) * (canvas_h as usize) * 4];
    let left = frame.left as u32;
    let top = frame.top as u32;
    for y in 0..fh {
        let dy = top + y;
        if dy >= canvas_h {
            break;
        }
        let src_row = (y as usize) * (fw as usize) * 4;
        let dst_row = (dy as usize) * (canvas_w as usize) * 4;
        for x in 0..fw {
            let dx = left + x;
            if dx >= canvas_w {
                break;
            }
            let si = src_row + (x as usize) * 4;
            let di = dst_row + (dx as usize) * 4;
            if si + 4 <= frame.buffer.len() && di + 4 <= canvas.len() {
                canvas[di..di + 4].copy_from_slice(&frame.buffer[si..si + 4]);
            }
        }
    }
    Some((canvas_w, canvas_h, canvas))
}

fn classify_text_style(text: &str) -> &'static str {
    let t = text.trim();
    if (t.starts_with("https://") || t.starts_with("http://")) && !t.contains('\n') && !t.contains(' ') {
        "link"
    } else if t
        .strip_prefix('#')
        .is_some_and(|x| matches!(x.len(), 3 | 6 | 8) && x.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        "color"
    } else if [
        "fn ", "function ", "const ", "let ", "class ", "def ", "import ", "export ",
        "SELECT ", "CREATE ", "<html", "<!DOCTYPE", "pub fn ", "async fn ", "{",
    ]
    .iter()
    .any(|s| t.starts_with(s))
        || (t.contains('\n') && (t.contains("=>") || t.contains("();") || t.contains("};")))
    {
        "code"
    } else {
        "note"
    }
}

fn initial_text_card_size(text: &str, secondary: Option<&str>, style: &str) -> (f64, f64) {
    match style {
        "color" => (228.0, 134.0),
        "link" => (310.0, 114.0),
        _ => {
            let combined_len = text.chars().count() + secondary.map_or(0, |s| s.chars().count());
            let lines = text.lines().count()
                + secondary.map_or(0, |s| s.lines().count() + 1);
            let w = if style == "code" || combined_len > 140 {
                360.0
            } else if combined_len > 60 {
                310.0
            } else {
                260.0
            };
            let approx_wrapped = ((combined_len as f64) / ((w - 32.0) / 13.0)).ceil().max(lines as f64);
            let h = (64.0 + approx_wrapped * 22.0).clamp(112.0, 340.0);
            (w, h)
        }
    }
}

#[cfg(target_os = "windows")]
fn read_clipboard_file_paths() -> Vec<String> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    const CF_HDROP: u32 = 15;
    unsafe {
        if OpenClipboard(None).is_err() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Ok(handle) = GetClipboardData(CF_HDROP) {
            let hdrop = HDROP(handle.0 as *mut core::ffi::c_void);
            let count = DragQueryFileW(hdrop, 0xFFFFFFFF, None);
            for idx in 0..count.min(MAX_DIR_IMPORT_FILES as u32 + 1) {
                let len = DragQueryFileW(hdrop, idx, None);
                if len == 0 {
                    continue;
                }
                let mut buf = vec![0u16; (len as usize) + 1];
                let copied = DragQueryFileW(hdrop, idx, Some(&mut buf));
                if copied > 0 {
                    out.push(String::from_utf16_lossy(&buf[..copied as usize]));
                }
            }
        }
        let _ = CloseClipboard();
        out
    }
}

#[cfg(not(target_os = "windows"))]
fn read_clipboard_file_paths() -> Vec<String> {
    Vec::new()
}

fn is_supported_import_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "txt" | "md" | "json" | "log" | "csv"
            )
        })
        .unwrap_or(false)
}

fn is_text_import_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| matches!(ext.to_ascii_lowercase().as_str(), "txt" | "md" | "json" | "log" | "csv"))
        .unwrap_or(false)
}

fn collect_importable_paths(paths: Vec<String>) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
        if depth > 2 || out.len() > MAX_DIR_IMPORT_FILES {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            if out.len() > MAX_DIR_IMPORT_FILES {
                break;
            }
            if p.is_dir() {
                walk(&p, depth + 1, out);
            } else if p.is_file() && is_supported_import_ext(&p) {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for raw in paths {
        if out.len() > MAX_DIR_IMPORT_FILES {
            break;
        }
        let p = PathBuf::from(raw);
        if p.is_dir() {
            walk(&p, 0, &mut out);
        } else if p.is_file() && is_supported_import_ext(&p) {
            out.push(p);
        }
    }
    out
}

enum DecodedImport {
    Linked {
        path: PathBuf,
        gif: bool,
        label: Option<String>,
    },
    Image {
        width: u32,
        height: u32,
        png: Vec<u8>,
    },
    Gif {
        width: u32,
        height: u32,
        bytes: Vec<u8>,
        label: Option<String>,
    },
    Text {
        content: String,
        secondary: Option<String>,
        style: Option<String>,
        label: Option<String>,
    },
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    added: usize,
    skipped: usize,
    truncated: bool,
}

const IMPORT_MEMORY_BUDGET: usize = 192 * 1024 * 1024;
impl DecodedImport {
    fn retained_bytes(&self) -> usize {
        match self {
            Self::Linked { .. } => 0,
            Self::Image { png, .. } => png.len(),
            Self::Gif { bytes, .. } => bytes.len(),
            Self::Text { content, .. } => content.len(),
        }
    }
}

fn decode_batch(mut paths: Vec<PathBuf>) -> Result<(Vec<DecodedImport>, ImportReport), String> {
    let mut report = ImportReport {
        truncated: paths.len() > MAX_DIR_IMPORT_FILES,
        ..Default::default()
    };
    paths.truncate(MAX_DIR_IMPORT_FILES);
    let mut out = Vec::new();
    let mut retained = 0usize;
    let mut first_err = None;
    for path in paths {
        match decode_import_path(&path) {
            Ok(item) => {
                retained += item.retained_bytes();
                if retained > IMPORT_MEMORY_BUDGET {
                    return Err("所选素材过大，请分批导入".into());
                }
                out.push(item);
            }
            Err(e) => {
                report.skipped += 1;
                first_err.get_or_insert(e);
            }
        }
    }
    if out.is_empty() {
        return Err(first_err.unwrap_or_else(|| "未找到可导入的图片、动图或文本文件".into()));
    }
    Ok((out, report))
}

fn decode_import_path(path: &Path) -> Result<DecodedImport, String> {
    let meta = fs::metadata(path).map_err(|e| format!("无法读取文件: {e}"))?;
    let label = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string());
    if is_text_import_ext(path) {
        if meta.len() > MAX_TEXT_FILE_BYTES {
            return Err(format!("文本文件过大（超过 512KB）：{}", path.display()));
        }
        let raw = fs::read_to_string(path).map_err(|e| format!("读取文本失败: {e}"))?;
        if raw.trim().is_empty() {
            return Err("文本文件为空".to_string());
        }
        return Ok(DecodedImport::Text {
            secondary: None,
            style: None,
            content: raw,
            label,
        });
    }
    if meta.len() > MAX_EXTERNAL_FILE_BYTES {
        return Err(format!("文件过大（超过 40MB）：{}", path.display()));
    }
    let bytes = fs::read(path).map_err(|e| format!("读取文件失败: {e}"))?;
    decode_media_bytes_inner(bytes, label)
}

fn decode_media_bytes_inner(
    bytes: Vec<u8>,
    label: Option<String>,
) -> Result<DecodedImport, String> {
    if bytes.starts_with(b"GIF8") {
        let (w, h) = gif_dimensions(&bytes).ok_or_else(|| "无法解析 GIF 动图".to_string())?;
        return Ok(DecodedImport::Gif {
            width: w,
            height: h,
            bytes,
            label,
        });
    }
    let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|_| "无法读取图片格式")?;
    let format = reader.format();
    let (width, height) = reader
        .into_dimensions()
        .map_err(|_| "图片损坏或格式不支持")?;
    if u64::from(width) * u64::from(height) > MAX_COLLAGE_PIXELS {
        return Err("图片尺寸过大，请先缩小图片".into());
    }
    let decoded = image::load_from_memory(&bytes).map_err(|_| "图片损坏或格式不支持")?;
    // Keep validated 8-bit RGBA PNGs without another full encode.
    if format == Some(image::ImageFormat::Png) && decoded.color() == image::ColorType::Rgba8 {
        return Ok(DecodedImport::Image {
            width,
            height,
            png: bytes,
        });
    }
    let img = decoded.into_rgba8();
    let (w, h) = img.dimensions();
    let png = commands::encode_rgba_to_png_bytes(&img.into_raw(), w, h)
        .ok_or_else(|| "图片编码失败".to_string())?;
    Ok(DecodedImport::Image {
        width: w,
        height: h,
        png,
    })
}

/// Scales initial canvas display size cleanly so huge 4K captures remain ergonomic alongside small snippets.
fn initial_display_size(w: u32, h: u32) -> (f64, f64) {
    let wf = w.max(1) as f64;
    let hf = h.max(1) as f64;
    let max_edge = 360.0;
    let scale = if wf.max(hf) > max_edge {
        max_edge / wf.max(hf)
    } else {
        1.0
    };
    ((wf * scale).round().max(48.0), (hf * scale).round().max(48.0))
}

/// Smart masonry/shelf auto-pack for unpinned items (leaves manually arranged `pinned_pos` items untouched!).
fn auto_pack_unpinned(items: &mut [BoardItem]) {
    let gap = 24.0;
    let max_row_w = 1040.0;
    let mut cursor_x = 0.0;
    let mut cursor_y = 0.0;
    let mut row_h = 0.0f64;

    // Collect bounding boxes of manually positioned items to avoid colliding with them
    let pinned_boxes: Vec<(f64, f64, f64, f64)> = items
        .iter()
        .filter(|i| i.pinned_pos)
        .map(|i| (i.x, i.y, i.display_w, i.display_h))
        .collect();

    if !pinned_boxes.is_empty() {
        // Place auto items cleanly below existing pinned items
        let max_bottom = pinned_boxes
            .iter()
            .map(|(_, y, _, h)| y + h)
            .fold(f64::NEG_INFINITY, f64::max);
        let min_left = pinned_boxes
            .iter()
            .map(|(x, _, _, _)| *x)
            .fold(f64::INFINITY, f64::min);
        cursor_x = min_left;
        cursor_y = max_bottom + gap * 1.5;
    }

    let start_x = cursor_x;
    for item in items.iter_mut() {
        if item.pinned_pos {
            continue;
        }
        if cursor_x > start_x && (cursor_x - start_x) + item.display_w > max_row_w {
            cursor_x = start_x;
            cursor_y += row_h + gap;
            row_h = 0.0;
        }
        item.x = cursor_x;
        item.y = cursor_y;
        cursor_x += item.display_w + gap;
        row_h = row_h.max(item.display_h);
    }
}

/// Finds a clean empty spot to the right or below existing items without overlapping any existing image.
fn find_free_spot(existing: &[BoardItem], w: f64, h: f64) -> (f64, f64) {
    if existing.is_empty() {
        return (0.0, 0.0);
    }
    let gap = 24.0;
    let min_x = existing.iter().map(|i| i.x).fold(f64::INFINITY, f64::min);
    let max_x = existing.iter().map(|i| i.x + i.display_w).fold(f64::NEG_INFINITY, f64::max);
    let min_y = existing.iter().map(|i| i.y).fold(f64::INFINITY, f64::min);
    let max_y = existing.iter().map(|i| i.y + i.display_h).fold(f64::NEG_INFINITY, f64::max);

    // Prefer placing to the right of the last item if row stays compact; otherwise start a new row below
    if let Some(last) = existing.last() {
        let cand_x = last.x + last.display_w + gap;
        let cand_y = last.y;
        if (cand_x - min_x) + w <= 1280.0 && !overlaps_any(existing, cand_x, cand_y, w, h, 8.0) {
            return (cand_x, cand_y);
        }
    }
    if (max_x - min_x) + w <= 1280.0 && !overlaps_any(existing, max_x + gap, min_y, w, h, 8.0) {
        return (max_x + gap, min_y);
    }
    (min_x, max_y + gap)
}

fn overlaps_any(items: &[BoardItem], x: f64, y: f64, w: f64, h: f64, pad: f64) -> bool {
    items.iter().any(|i| {
        x < i.x + i.display_w + pad
            && x + w + pad > i.x
            && y < i.y + i.display_h + pad
            && y + h + pad > i.y
    })
}

fn make_preview_png(orig_png: &[u8], max_edge: u32) -> Option<Vec<u8>> {
    let img = image::load_from_memory(orig_png).ok()?;
    let (w, h) = img.dimensions();
    if w.max(h) <= max_edge {
        return None;
    }
    let scale = max_edge as f64 / w.max(h) as f64;
    let nw = ((w as f64) * scale).round().max(1.0) as u32;
    let nh = ((h as f64) * scale).round().max(1.0) as u32;
    let resized = img.resize_exact(nw, nh, FilterType::Triangle).to_rgba8();
    commands::encode_rgba_to_png_bytes(&resized.into_raw(), nw, nh)
}

/// Fast low-LOD thumbnail encoder: emits compact JPEG Q86 for opaque images (~5x faster & ~6x smaller
/// than PNG) and automatically preserves lossless fast PNG when any pixel has transparency.
fn make_low_lod_bytes(orig_png: &[u8], max_edge: u32) -> Option<(Vec<u8>, &'static str)> {
    let img = image::load_from_memory(orig_png).ok()?;
    let (w, h) = img.dimensions();
    if w.max(h) <= max_edge {
        return None;
    }
    let scale = max_edge as f64 / w.max(h) as f64;
    let nw = ((w as f64) * scale).round().max(1.0) as u32;
    let nh = ((h as f64) * scale).round().max(1.0) as u32;
    let resized = img.resize_exact(nw, nh, FilterType::Triangle).to_rgba8();
    let raw = resized.as_raw();
    let has_alpha = raw.chunks_exact(4).any(|px| px[3] < 255);
    if has_alpha {
        let png = commands::encode_rgba_to_png_bytes(raw, nw, nh)?;
        return Some((png, "image/png"));
    }
    let mut jpg = Vec::with_capacity((nw as usize * nh as usize / 6).max(4096));
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 86)
        .encode_image(&resized)
        .ok()?;
    Some((jpg, "image/jpeg"))
}

// ============================================================================
// Pure Rust Original-Resolution Collage Composer (H / V / Grid / Free)
// ============================================================================

fn background_rgba(bg: &str) -> [u8; 4] {
    match bg {
        "transparent" => [0, 0, 0, 0],
        "light" => [248, 250, 252, 255],
        _ => [11, 18, 32, 255],
    }
}

fn apply_rounded_corners(img: &mut RgbaImage, radius: u32) {
    if radius == 0 {
        return;
    }
    let (w, h) = img.dimensions();
    let r = (radius.min(w / 2).min(h / 2)) as f32;
    if r < 1.0 {
        return;
    }
    let ri = r.ceil() as u32;
    let corners = [
        (0..ri, 0..ri, r - 0.5, r - 0.5),
        ((w - ri)..w, 0..ri, w as f32 - r - 0.5, r - 0.5),
        (0..ri, (h - ri)..h, r - 0.5, h as f32 - r - 0.5),
        ((w - ri)..w, (h - ri)..h, w as f32 - r - 0.5, h as f32 - r - 0.5),
    ];
    for (xr, yr, cx, cy) in corners {
        for y in yr {
            for x in xr.clone() {
                let dx = (x as f32 - cx).abs();
                let dy = (y as f32 - cy).abs();
                let dist = (dx * dx + dy * dy).sqrt();
                if dist > r + 0.5 {
                    img.get_pixel_mut(x, y).0[3] = 0;
                } else if dist > r - 0.5 {
                    let cov = (r + 0.5 - dist).clamp(0.0, 1.0);
                    let px = img.get_pixel_mut(x, y);
                    px.0[3] = ((px.0[3] as f32) * cov).round() as u8;
                }
            }
        }
    }
}

fn blit_alpha(dst: &mut RgbaImage, src: &RgbaImage, ox: i32, oy: i32) {
    let (dw, dh) = dst.dimensions();
    let (sw, sh) = src.dimensions();
    for y in 0..sh {
        let dy = oy + y as i32;
        if dy < 0 || dy >= dh as i32 {
            continue;
        }
        for x in 0..sw {
            let dx = ox + x as i32;
            if dx < 0 || dx >= dw as i32 {
                continue;
            }
            let sp = src.get_pixel(x, y).0;
            let sa = sp[3] as u32;
            if sa == 0 {
                continue;
            }
            let dp = dst.get_pixel_mut(dx as u32, dy as u32);
            if sa == 255 || dp.0[3] == 0 {
                *dp = Rgba(sp);
                continue;
            }
            // Keep exact coverage until both straight RGB and alpha are stored.
            // Rounding alpha first biases even two layers of identical color.
            let top = sa * 255;
            let bottom = u32::from(dp.0[3]) * (255 - sa);
            let coverage = top + bottom;
            let blend = |sc: u8, dc: u8| -> u8 {
                let num = u32::from(sc) * top + u32::from(dc) * bottom;
                ((num + coverage / 2) / coverage) as u8
            };
            *dp = Rgba([
                blend(sp[0], dp.0[0]),
                blend(sp[1], dp.0[1]),
                blend(sp[2], dp.0[2]),
                ((coverage + 127) / 255) as u8,
            ]);
        }
    }
}

// Filter associated colors so RGB hidden under zero alpha cannot bleed
// into visible edges. Keep opaque inputs on the borrowed-buffer path.
fn resize_collage_tile(mut src: RgbaImage, w: u32, h: u32) -> RgbaImage {
    let transparent = src.pixels().any(|p| p[3] != 255);
    if transparent {
        for p in src.pixels_mut() {
            let alpha = p[3] as u16;
            for c in &mut p.0[..3] {
                *c = ((*c as u16 * alpha + 127) / 255) as u8;
            }
        }
    }
    let view = ImageBuffer::from_raw(src.width(), src.height(), src.as_raw().as_slice()).unwrap();
    let mut bytes = crate::image_util::resize_rgba(&view, w, h, FilterType::Lanczos3);
    if transparent {
        for p in bytes.chunks_exact_mut(4) {
            let alpha = p[3] as u16;
            for c in &mut p[..3] {
                *c = if alpha == 0 { 0 } else {
                    ((*c as u16 * 255 + alpha / 2) / alpha).min(255) as u8
                };
            }
        }
    }
    RgbaImage::from_raw(w, h, bytes).unwrap()
}

#[cfg(test)]
pub fn compose_board_collage_rgba(
    mode: &str,
    sources: &[(String, RgbaImage)],
    free_items: &[FreeCollageItem],
    align_max: bool,
    gap: u32,
    padding: u32,
    corner_radius: u32,
    background: &str,
) -> Result<(u32, u32, Vec<u8>), String> {
    let dims: Vec<_> = sources.iter().map(|(id, im)| (id.clone(), im.dimensions())).collect();
    compose_streamed(mode, &dims, free_items, align_max, gap, padding, corner_radius,
        background, |idx| Ok(sources[idx].1.clone()))
}

// Plan from metadata and decode only a bounded batch at a time.
fn compose_streamed(
    mode: &str,
    sources: &[(String, (u32, u32))],
    free_items: &[FreeCollageItem],
    align_max: bool,
    gap: u32,
    padding: u32,
    corner_radius: u32,
    background: &str,
    load: impl Fn(usize) -> Result<RgbaImage, String> + Sync,
) -> Result<(u32, u32, Vec<u8>), String> {
    if sources.is_empty() {
        return Err("没有可用于拼图的图片".to_string());
    }
    if padding > 4095 || gap > MAX_COLLAGE_DIM {
        return Err("拼图留白或间距过大".into());
    }
    let bg = background_rgba(background);

    // Compute placement list: (source_index, dst_x, dst_y, dst_w, dst_h)
    let mut placements: Vec<Placement> = Vec::with_capacity(sources.len());
    let (out_w, out_h): (u32, u32);

    match mode {
        "free" => {
            let idx_by_id: HashMap<&str, usize> = sources
                .iter()
                .enumerate()
                .map(|(idx, (id, _))| (id.as_str(), idx))
                .collect();
            let mut active: Vec<(&FreeCollageItem, usize)> = free_items
                .iter()
                .filter_map(|fi| idx_by_id.get(fi.id.as_str()).map(|&idx| (fi, idx)))
                .collect();
            if active.len() != sources.len() || active.len() != free_items.len()
                || active.iter().map(|(_, idx)| idx).collect::<std::collections::HashSet<_>>().len() != active.len()
                || active.iter().any(|(f, _)| !f.x.is_finite() || !f.y.is_finite()
                    || !f.width.is_finite() || !f.height.is_finite() || f.width <= 0.0 || f.height <= 0.0)
            {
                return Err("拼图素材或位置已变化，请重新选择".into());
            }
            active.sort_by_key(|(fi, _)| fi.z_index);

            let min_x = active.iter().map(|(f, _)| f.x).fold(f64::INFINITY, f64::min);
            let min_y = active.iter().map(|(f, _)| f.y).fold(f64::INFINITY, f64::min);
            let max_x = active
                .iter()
                .map(|(f, _)| f.x + f.width.max(1.0))
                .fold(f64::NEG_INFINITY, f64::max);
            let max_y = active
                .iter()
                .map(|(f, _)| f.y + f.height.max(1.0))
                .fold(f64::NEG_INFINITY, f64::max);
            let span_w = (max_x - min_x).max(1.0);
            let span_h = (max_y - min_y).max(1.0);

            // Pick highest native pixel density across participating images so full-res detail is preserved!
            let mut density = 1.0f64;
            for (fi, idx) in &active {
                let (sw, sh) = sources[*idx].1;
                let dx = sw as f64 / fi.width.max(1.0);
                let dy = sh as f64 / fi.height.max(1.0);
                density = density.max(dx.max(dy));
            }
            // Fit the entire selection including output-pixel padding. The
            // preview uses the same calculation in CollageModal.
            if !span_w.is_finite() || !span_h.is_finite() {
                return Err("素材相距过远，请移近后再拼图".into());
            }
            let pad2 = padding * 2;
            let mut scale = density.min(f64::from(MAX_COLLAGE_DIM - pad2) / span_w.max(span_h));
            let size = |s: f64| {
                let side = |v: f64| ((v * s).round() as u32).max(1) + pad2;
                (side(span_w), side(span_h))
            };
            let fits = |s| {
                let (w, h) = size(s);
                u64::from(w) * u64::from(h) <= MAX_COLLAGE_PIXELS
            };
            if !fits(0.0) {
                return Err("拼图留白过大".into());
            }
            if !fits(scale) {
                let (mut low, mut high) = (0.0, scale);
                for _ in 0..32 {
                    let mid = (low + high) / 2.0;
                    if fits(mid) { low = mid; } else { high = mid; }
                }
                scale = low;
            }
            (out_w, out_h) = size(scale);
            // Round shared edges once, rather than independently rounding
            // position and size (which leaves 1px seams or clips the last tile).
            let axis = |start: f64, length: f64, limit: u32| {
                let left = ((start * scale).round() as u32).min(limit - 1);
                let right = (((start + length) * scale).round() as u32).clamp(left + 1, limit);
                (left + padding, right - left)
            };
            for (fi, idx) in active {
                let (x, w) = axis(fi.x - min_x, fi.width, out_w - pad2);
                let (y, h) = axis(fi.y - min_y, fi.height, out_h - pad2);
                placements.push((idx, x, y, w, h));
            }
        }
        "grid" | "horizontal" | "vertical" => {
            (out_w, out_h) = plan_regular_collage(mode, sources, align_max, gap, padding, &mut placements)?;
        }
        _ => return Err("请选择拼图方式".into()),
    }

    if out_w > MAX_COLLAGE_DIM || out_h > MAX_COLLAGE_DIM
        || u64::from(out_w) * u64::from(out_h) > MAX_COLLAGE_PIXELS
    {
        return Err(format!("导出画布尺寸过大 ({out_w}×{out_h})，请减少图片或缩小间距"));
    }

    let mut canvas: RgbaImage = ImageBuffer::from_pixel(out_w, out_h, Rgba(bg));
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().min(3))
        .unwrap_or(1);
    render_tiles(&mut canvas, sources, &placements, corner_radius, workers, load)?;
    Ok((out_w, out_h, canvas.into_raw()))
}

type Placement = (usize, u32, u32, u32, u32);

// Decode and scale independent tiles concurrently, but always blend them in
// painter's order. Oversized inputs and outputs stay on the serial path.
fn render_tiles(
    canvas: &mut RgbaImage,
    sources: &[(String, (u32, u32))],
    placements: &[Placement],
    corner_radius: u32,
    workers: usize,
    load: impl Fn(usize) -> Result<RgbaImage, String> + Sync,
) -> Result<(), String> {
    let prepare = |(idx, _, _, dw, dh): Placement| -> Result<RgbaImage, String> {
        let src = load(idx)?;
        if src.dimensions() != sources[idx].1 {
            return Err("原图尺寸已变化，请重新拼图".into());
        }
        let mut tile = if src.dimensions() == (dw, dh) {
            src
        } else {
            resize_collage_tile(src, dw, dh)
        };
        if corner_radius > 0 {
            apply_rounded_corners(&mut tile, corner_radius);
        }
        Ok(tile)
    };
    let eligible = |&(idx, _, _, dw, dh): &Placement| {
        let (sw, sh) = sources[idx].1;
        let pixels = u64::from(sw) * u64::from(sh);
        // Keep tiny icons serial, and bound intermediate RGBA32F resampling
        // buffers for extreme aspect ratios on non-SIMD paths.
        (128 * 1024..=4_194_304).contains(&pixels)
            && u64::from(dw) * u64::from(dh) <= 4_194_304
            && u64::from(sw) * u64::from(dh) <= 4_194_304
    };
    let mut remaining = placements;
    while let Some(&first) = remaining.first() {
        let count = remaining.iter().take(workers).take_while(|p| eligible(p)).count();
        if count < 2 {
            let tile = prepare(first)?;
            blit_alpha(canvas, &tile, first.1 as i32, first.2 as i32);
            remaining = &remaining[1..];
            continue;
        }
        let batch = &remaining[..count];
        std::thread::scope(|scope| -> Result<(), String> {
            let handles: Vec<_> = batch[1..].iter().map(|&placement| {
                std::thread::Builder::new()
                    .spawn_scoped(scope, move || prepare(placement))
                    .ok()
            }).collect();
            let tile = prepare(first)?;
            blit_alpha(canvas, &tile, first.1 as i32, first.2 as i32);
            drop(tile);
            for (&placement, handle) in batch[1..].iter().zip(handles) {
                let tile = match handle {
                    Some(h) => h.join().map_err(|_| "拼图任务中断")??,
                    None => prepare(placement)?,
                };
                blit_alpha(canvas, &tile, placement.1 as i32, placement.2 as i32);
            }
            Ok(())
        })?;
        remaining = &remaining[count..];
    }
    Ok(())
}

// Measure rounded rows, columns and gutters at each scale. Scaling the
// unrounded total alone can exceed the limit by one pixel per tile.
fn plan_regular_collage(
    mode: &str,
    sources: &[(String, (u32, u32))],
    align: bool,
    gap: u32,
    padding: u32,
    placements: &mut Vec<(usize, u32, u32, u32, u32)>,
) -> Result<(u32, u32), String> {
    let n = sources.len();
    if n == 0 || sources.iter().any(|(_, (w, h))| *w == 0 || *h == 0) {
        return Err("图片尺寸无效".into());
    }
    let cols = match mode {
        "grid" => (n as f64).sqrt().ceil() as usize,
        "horizontal" => n,
        _ => 1,
    };
    let rows = n.div_ceil(cols);
    let max_w = sources.iter().map(|s| s.1.0).max().unwrap();
    let max_h = sources.iter().map(|s| s.1.1).max().unwrap();
    let mut widths = vec![max_w; cols];
    let mut heights = vec![max_h; rows];
    for (i, &(_, (w, h))) in sources.iter().enumerate() {
        let scaled = |v: u32, target: u32, base: u32| -> Result<u32, String> {
            if !align { return Ok(v); }
            let value = (v as f64 * target as f64 / base as f64).round();
            if value > u32::MAX as f64 {
                return Err("素材比例差异过大，请关闭等比齐边".into());
            }
            Ok(value as u32)
        };
        match mode {
            "horizontal" => widths[i] = scaled(w, max_h, h)?,
            "vertical" => heights[i] = scaled(h, max_w, w)?,
            _ => {}
        }
    }
    let px = |v: u32, s: f64| ((v as f64 * s).round() as u32).max(u32::from(v > 0));
    let extent = |tracks: &[u32], s: f64| {
        let tiles: u64 = tracks.iter().map(|&v| u64::from(px(v, s))).sum();
        tiles + 2 * u64::from(px(padding, s)) + (tracks.len()-1) as u64 * u64::from(px(gap, s))
    };
    let fits = |s| {
        let (w, h) = (extent(&widths, s), extent(&heights, s));
        w <= u64::from(MAX_COLLAGE_DIM) && h <= u64::from(MAX_COLLAGE_DIM) && w * h <= MAX_COLLAGE_PIXELS
    };
    let mut scale = 1.0;
    if !fits(scale) {
        if !fits(0.0) { return Err("素材过多，请分批拼图".into()); }
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..48 {
            let mid = (lo + hi) / 2.0;
            if fits(mid) { lo = mid; } else { hi = mid; }
        }
        scale = lo;
    }
    let tracks = |sizes: &[u32]| {
        let mut pos = px(padding, scale);
        sizes.iter().map(|&size| {
            let length = px(size, scale);
            let start = pos;
            pos += length + px(gap, scale);
            (start, length)
        }).collect::<Vec<_>>()
    };
    let xs = tracks(&widths);
    let ys = tracks(&heights);
    for (i, &(_, (w, h))) in sources.iter().enumerate() {
        let (x, cw) = xs[i % cols];
        let (y, ch) = ys[i / cols];
        let (dw, dh) = if !align {
            (px(w, scale).min(cw), px(h, scale).min(ch))
        } else if mode == "grid" {
            let factor = (cw as f64 / w as f64).min(ch as f64 / h as f64);
            (px(w, factor).min(cw), px(h, factor).min(ch))
        } else {
            (cw, ch)
        };
        placements.push((i, x + (cw - dw)/2, y + (ch - dh)/2, dw, dh));
    }
    Ok((extent(&widths, scale) as u32, extent(&heights, scale) as u32))
}

// ============================================================================
// Window Lifecycle & Anti-Self-Capture (Unified Main Window + Legacy Fallback)
// ============================================================================

/// Opt-in rollback switch (`YEAHSHOT_LEGACY_BOARD=1`) keeps the legacy standalone
/// `staged-tray` window available during Stage 1 migration validation.
pub fn legacy_board_mode() -> bool {
    std::env::var_os("YEAHSHOT_LEGACY_BOARD").is_some()
}

/// Hides the board/main window right before grabbing the virtual desktop (if visible and
/// `hide_on_capture` is true, and not currently recording a hotkey).
/// Returns the label of the hidden window so it can be restored without stealing focus.
pub fn hide_before_capture(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    let incognito = state.settings.read().incognito_mode;
    if !state.board_for(incognito).hide_on_capture(incognito) {
        return false;
    }
    if crate::capture::hotkey_hook::is_recording_paused() {
        return false;
    }
    let label = if legacy_board_mode() { "staged-tray" } else { "settings" };
    let Some(win) = app.get_webview_window(label) else {
        return false;
    };
    if !win.is_visible().unwrap_or(false) {
        return false;
    }
    crate::platform::hide_window_immediate(&win);
    std::thread::sleep(std::time::Duration::from_millis(18));
    true
}

/// Restores the board/main window after desktop capture WITHOUT stealing focus from the active overlay.
pub fn restore_after_capture(app: &AppHandle, was_hidden: bool) {
    if !was_hidden {
        return;
    }
    let label = if legacy_board_mode() { "staged-tray" } else { "settings" };
    let Some(win) = app.get_webview_window(label) else {
        return;
    };
    crate::platform::show_window_no_activate(&win);
}

/// Opens or refreshes the "画板" view.
/// - Unified mode (default): routes directly to the main `"settings"` window (no duplicate WebView2!).
///   When `focus` is false (continuous capture collection), never steals focus from the user's app.
/// - Legacy rollback mode (`YEAHSHOT_LEGACY_BOARD=1`): spawns standalone `"staged-tray"`.
pub fn open_board_window(app: &AppHandle, focus: bool) {
    let state = app.state::<AppState>();
    let incognito = state.settings.read().incognito_mode;
    let dto = state.board_for(incognito).state_dto(incognito);
    let legacy = state.board_for(incognito).staged_dtos(incognito);

    if !legacy_board_mode() {
        if let Some(existing) = app.get_webview_window("settings") {
            let _ = existing.set_always_on_top(dto.always_on_top);
            if focus {
                crate::popup::navigate_settings(app, "board".to_string());
            } else {
                // Continuous collection: reveal or refresh without stealing focus or moving items.
                if !existing.is_visible().unwrap_or(false) {
                    let _ = existing.unminimize();
                    crate::platform::show_window_no_activate(&existing);
                }
            }
            let _ = app.emit_to("settings", "board-state-updated", &dto);
            let _ = app.emit_to("tray-menu", "tray-menu-state", ());
            return;
        }
        if focus {
            crate::popup::navigate_settings(app, "board".to_string());
        } else {
            // Cold start during background collection: keep data saved & tray count updated,
            // and let user open the board via hotkey/tray without interrupting their workflow.
            let _ = app.emit_to("tray-menu", "tray-menu-state", ());
        }
        return;
    }

    if let Some(existing) = app.get_webview_window("staged-tray") {
        crate::glass::prepare(&existing);
        let _ = existing.unminimize();
        if focus {
            let _ = existing.show();
            let _ = existing.set_focus();
        } else {
            crate::platform::show_window_no_activate(&existing);
        }
        let _ = app.emit_to("staged-tray", "board-state-updated", &dto);
        let _ = app.emit_to("staged-tray", "staged-clips-updated", &legacy);
        return;
    }

    let always_on_top = dto.always_on_top;
    let saved_bounds = state.board_for(incognito).saved_window_bounds(incognito);
    let app_handle = app.clone();

    tauri::async_runtime::spawn(async move {
        if let Some(existing) = app_handle.get_webview_window("staged-tray") {
            crate::glass::prepare(&existing);
            let _ = existing.show();
            if focus {
                let _ = existing.set_focus();
            }
            let _ = existing.emit("board-state-updated", &dto);
            return;
        }

        let monitors = crate::capture::list_monitors().unwrap_or_default();
        let primary = monitors.iter().find(|m| m.is_primary).or_else(|| monitors.first());
        let scale = primary.map_or(1.0, |m| m.scale_factor.max(1.0) as f64);

        let (tx, ty, bw, bh) = if let Some((sx, sy, sw, sh)) = saved_bounds {
            (sx, sy, sw.max((560.0 * scale) as u32), sh.max((400.0 * scale) as u32))
        } else {
            let (lw, lh) = (880.0, 600.0);
            let pw = (lw * scale).round() as u32;
            let ph = (lh * scale).round() as u32;
            if let Some(m) = primary {
                let clamped_w = pw.min(m.width.saturating_sub(48));
                let clamped_h = ph.min(m.height.saturating_sub(84));
                (
                    m.x + ((m.width as i32 - clamped_w as i32) / 2).max(12),
                    m.y + ((m.height as i32 - clamped_h as i32) / 2).max(12),
                    clamped_w,
                    clamped_h,
                )
            } else {
                (120, 80, pw, ph)
            }
        };

        if let Ok(win) = WebviewWindowBuilder::new(
            &app_handle,
            "staged-tray",
            WebviewUrl::App("staged.html".into()),
        )
        .title("画板 — YeahShot")
        .decorations(false)
        .transparent(true)
        .always_on_top(always_on_top)
        .skip_taskbar(false)
        .shadow(false)
        .resizable(true)
        .focused(focus)
        .visible(false)
        .disable_drag_drop_handler()
        .inner_size(880.0, 600.0)
        .min_inner_size(480.0, 360.0)
        .build()
        {
            commands::disable_dwm_window_chrome(&win);
            let _ = win.set_position(PhysicalPosition::new(tx, ty));
            let _ = win.set_size(PhysicalSize::new(bw, bh));
            crate::glass::prepare(&win);
            if focus {
                let _ = win.show();
                let _ = win.set_focus();
            } else {
                crate::platform::show_window_no_activate(&win);
            }
        }
    });
}

pub fn toggle_board_window(app: &AppHandle) {
    if crate::commands::controls::tracing() {crate::commands::controls::restore(app);return;}
    if !legacy_board_mode() {
        if let Some(win) = app.get_webview_window("settings") {
            if win.is_visible().unwrap_or(false) && !win.is_minimized().unwrap_or(false) {
                hide_board_window(app);
                return;
            }
        }
        open_board_window(app, true);
        return;
    }
    if let Some(win) = app.get_webview_window("staged-tray") {
        if win.is_visible().unwrap_or(false) && !win.is_minimized().unwrap_or(false) {
            hide_board_window(app);
            return;
        }
    }
    open_board_window(app, true);
}

pub fn hide_board_window(app: &AppHandle) {
    crate::commands::controls::restore(app);
    let state = app.state::<AppState>();
    let incognito = state.settings.read().incognito_mode;
    if !legacy_board_mode() {
        if let Some(win) = app.get_webview_window("settings") {
            if win.hide().is_ok() {
                commands::disarm_settings(app);
                let _ = win.emit("settings-hidden", ());
                commands::idle::hidden(app, commands::idle::Surface::Settings);
            }
        }
        return;
    }
    if let Some(win) = app.get_webview_window("staged-tray") {
        if let (Ok(pos), Ok(size)) = (win.outer_position(), win.inner_size()) {
            if size.width >= 320 && size.height >= 240 {
                state.board_for(incognito).set_window_bounds((pos.x, pos.y, size.width, size.height), incognito);
            }
        }
        crate::glass::release("staged-tray");
        let _ = win.hide();
        let _ = win.destroy();
    }
    // Release in-memory image caches so idle background RAM drops back to ~11 MiB!
    state.board_for(incognito).release_memory_cache(incognito);
}

pub fn emit_board_updated(app: &AppHandle, state: &AppState) {
    let incognito = state.settings.read().incognito_mode;
    let dto = state.board_for(incognito).state_dto(incognito);
    let legacy = state.board_for(incognito).staged_dtos(incognito);
    let _ = app.emit_to("settings", "board-state-updated", &dto);
    let _ = app.emit_to("staged-tray", "board-state-updated", &dto);
    let _ = app.emit_to("staged-tray", "staged-clips-updated", &legacy);
    let _ = app.emit_to("tray-menu", "tray-menu-state", ());
}

// ============================================================================
// Tauri Commands
// ============================================================================

#[tauri::command]
pub fn get_board_state(state: State<'_, AppState>) -> BoardStateDto {
    let incognito = state.settings.read().incognito_mode;
    state.board_for(incognito).state_dto(incognito)
}

#[tauri::command]
pub fn save_board_layout(state: State<'_, AppState>, patch: BoardLayoutPatch) -> Result<(), String> {
    let incognito = state.settings.read().incognito_mode;
    state.board_for(incognito).apply_layout_patch(patch, incognito)
}

#[tauri::command]
pub fn rename_board(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
) -> Result<BoardStateDto, String> {
    let incognito = state.settings.read().incognito_mode;
    let dto = state.board_for(incognito).rename_board(&name, incognito);
    emit_board_updated(&app, &state);
    Ok(dto)
}

#[tauri::command]
pub fn open_board(app: AppHandle) {
    open_board_window(&app, true);
}

#[tauri::command]
pub fn hide_board(app: AppHandle) {
    hide_board_window(&app);
}

#[tauri::command]
pub fn set_board_always_on_top(app: AppHandle, state: State<'_, AppState>, on_top: bool) -> Result<(), String> {
    let incognito = state.settings.read().incognito_mode;
    state.board_for(incognito).ensure_loaded(incognito);
    state.board_for(incognito).layout.write().always_on_top = on_top;
    state.board_for(incognito).try_persist_layout(incognito)?;
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.set_always_on_top(on_top);
    }
    if let Some(win) = app.get_webview_window("staged-tray") {
        let _ = win.set_always_on_top(on_top);
    }
    Ok(())
}

#[tauri::command]
pub fn set_board_hide_on_capture(state: State<'_, AppState>, hide: bool) -> Result<(), String> {
    let incognito = state.settings.read().incognito_mode;
    state.board_for(incognito).ensure_loaded(incognito);
    state.board_for(incognito).layout.write().hide_on_capture = hide;
    state.board_for(incognito).try_persist_layout(incognito)?;
    Ok(())
}

fn remove_from_board(
    app: AppHandle, state: State<'_, AppState>, board_id: String,
    incognito: bool, ids: Vec<String>, clear: bool,
) -> Result<BoardStateDto,String> {
    let settings=state.settings.read();
    if incognito != settings.incognito_mode {return Err("画板已切换，请重新确认".into());}
    let store = state.board_for(incognito);
    store.remove_checked(incognito,&board_id,&ids,clear)?;
    let dto=store.state_dto(incognito);
    drop(settings);
    emit_board_updated(&app,&state);
    Ok(dto)
}

#[tauri::command]
pub async fn remove_board_items(app: AppHandle, state: State<'_, AppState>, board_id: String, incognito: bool, ids: Vec<String>) -> Result<BoardStateDto,String> {
    remove_from_board(app,state,board_id,incognito,ids,false)
}

#[tauri::command]
pub async fn clear_board(app: AppHandle, state: State<'_, AppState>, board_id: String, incognito: bool, ids: Vec<String>) -> Result<BoardStateDto,String> {
    remove_from_board(app,state,board_id,incognito,ids,true)
}

// Decode without locks. Only the final commit must be serialized with board switches.
fn commit_import(
    app: &AppHandle,
    state: &AppState,
    incognito: bool,
    epoch: u64,
    anchor: Option<(f64, f64)>,
    decoded: Vec<DecodedImport>,
    mut report: ImportReport,
) -> Result<BoardStateDto, String> {
    report.added = decoded.len();
    let mut dto = {
        let settings = state.settings.read();
        if settings.incognito_mode != incognito {
            return Err("画板已切换，请重新添加".into());
        }
        let store = state.board_for(incognito);
        let _guard = store.import_guard(epoch)?;
        store.import_batch(incognito, decoded, anchor)?;
        store.state_dto(incognito)
    };
    emit_board_updated(app, state);
    dto.import_report = Some(report);
    Ok(dto)
}

#[tauri::command]
pub async fn add_external_images_to_board(
    app: AppHandle,
    state: State<'_, AppState>,
    paths: Vec<String>,
    anchor_x: Option<f64>,
    anchor_y: Option<f64>,
) -> Result<BoardStateDto, String> {
    let incognito = state.settings.read().incognito_mode;
    let store = state.board_for(incognito);
    let epoch = *store.import_epoch.lock();
    if paths.is_empty() {
        return Ok(get_board_state(state));
    }
    let (decoded, report) =
        tokio::task::spawn_blocking(move || decode_batch(collect_importable_paths(paths)))
            .await
            .map_err(|e| e.to_string())??;
    commit_import(
        &app,
        &state,
        incognito,
        epoch,
        anchor_x.zip(anchor_y),
        decoded,
        report,
    )
}

#[tauri::command]
pub async fn add_media_bytes_to_board(
    app: AppHandle,
    state: State<'_, AppState>,
    name: Option<String>,
    mime: Option<String>,
    base64_data: String,
    anchor_x: Option<f64>,
    anchor_y: Option<f64>,
) -> Result<BoardStateDto, String> {
    let incognito = state.settings.read().incognito_mode;
    let store = state.board_for(incognito);
    let epoch = *store.import_epoch.lock();
    if base64_data.len() as u64 > (MAX_EXTERNAL_FILE_BYTES * 4 / 3) + 1024 {
        return Err("文件过大（超过 40MB）".to_string());
    }
    let decoded = tokio::task::spawn_blocking(move || -> Result<DecodedImport, String> {
        let cleaned = base64_data
            .split_once(',')
            .map(|(_, rhs)| rhs)
            .unwrap_or(&base64_data)
            .trim();
        let bytes = BASE64
            .decode(cleaned)
            .map_err(|e| format!("解码媒体数据失败: {e}"))?;
        if bytes.len() as u64 > MAX_EXTERNAL_FILE_BYTES {
            return Err("文件过大（超过 40MB）".to_string());
        }
        let is_text = mime
            .as_deref()
            .map(|m| m.starts_with("text/") || m == "application/json")
            .unwrap_or(false);
        if is_text {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if text.trim().is_empty() {
                return Err("文本内容为空".to_string());
            }
            return Ok(DecodedImport::Text {
                secondary: None,
                style: None,
                content: text,
                label: name,
            });
        }
        decode_media_bytes_inner(bytes, name)
    })
    .await
    .map_err(|e| e.to_string())??;

    commit_import(
        &app,
        &state,
        incognito,
        epoch,
        anchor_x.zip(anchor_y),
        vec![decoded],
        ImportReport::default(),
    )
}

#[tauri::command]
pub fn add_text_to_board(
    app: AppHandle,
    state: State<'_, AppState>,
    text: String,
    secondary: Option<String>,
    style: Option<String>,
    source_label: Option<String>,
    anchor_x: Option<f64>,
    anchor_y: Option<f64>,
) -> Result<BoardStateDto, String> {
    if text.trim().is_empty() {
        return Err("文字内容为空".to_string());
    }
    let incognito = state.settings.read().incognito_mode;
    let anchor = anchor_x.zip(anchor_y);
    let epoch = *state.board_for(incognito).import_epoch.lock();
    let entry = DecodedImport::Text {
        content: text,
        secondary,
        style,
        label: source_label,
    };
    commit_import(
        &app,
        &state,
        incognito,
        epoch,
        anchor,
        vec![entry],
        ImportReport::default(),
    )
}

#[tauri::command]
pub async fn add_url_to_board(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
    referer: Option<String>,
    alt_text: Option<String>,
    anchor_x: Option<f64>,
    anchor_y: Option<f64>,
) -> Result<BoardStateDto, String> {
    let incognito = state.settings.read().incognito_mode;
    let store = state.board_for(incognito);
    let epoch = *store.import_epoch.lock();
    let trimmed = url.trim().to_string();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("仅支持 http / https 链接".to_string());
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

    let mut req = client
        .get(&trimmed)
        .header(reqwest::header::ACCEPT, "image/avif,image/webp,image/apng,image/gif,image/*,*/*;q=0.8");
    if let Some(ref rf) = referer {
        if rf.starts_with("http://") || rf.starts_with("https://") {
            req = req.header(reqwest::header::REFERER, rf);
        }
    }

    let fetched = match req.send().await {
        Ok(mut resp) if resp.status().is_success() => {
            let ct = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_ascii_lowercase();
            let content_len = resp.content_length().unwrap_or(0);
            if content_len > MAX_EXTERNAL_FILE_BYTES {
                return Err("远程图片过大（超过 40MB）".to_string());
            }
            if ct.starts_with("image/") || ct == "application/octet-stream" || ct.is_empty() {
                let mut bytes = Vec::new();
                while let Some(chunk) = resp.chunk().await.map_err(|_| "图片下载中断，请重试")? {
                    if *store.import_epoch.lock()!=epoch {return Err("画板已切换或清空".into());}
                    if (bytes.len() + chunk.len()) as u64 > MAX_EXTERNAL_FILE_BYTES {
                        return Err("远程图片过大（超过 40MB）".into());
                    }
                    bytes.extend_from_slice(&chunk);
                }
                (!bytes.is_empty()).then_some(bytes)
            } else {
                None
            }
        }
        _ => None,
    };

    let anchor = anchor_x.zip(anchor_y);

    if let Some(bytes) = fetched {
        let label = alt_text.clone().filter(|s| !s.trim().is_empty());
        let decoded = tokio::task::spawn_blocking(move || decode_media_bytes_inner(bytes, label))
            .await
            .map_err(|e| e.to_string())?;
        if let Ok(item) = decoded {
            return commit_import(&app,&state,incognito,epoch,anchor,vec![item],ImportReport::default());
        }
    }

    // Graceful fallback: if the URL is a normal webpage link (not an image), add a sleek link card!
    let label = alt_text
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            trimmed
                .split("://")
                .nth(1)
                .and_then(|rest| rest.split('/').next())
                .map(|host| host.to_string())
        });
    commit_import(&app,&state,incognito,epoch,anchor,vec![DecodedImport::Text{content:trimmed,secondary:None,style:Some("link".into()),label}],ImportReport::default())
}

#[tauri::command]
pub async fn paste_clipboard_to_board(
    app: AppHandle,
    state: State<'_, AppState>,
    anchor_x: Option<f64>,
    anchor_y: Option<f64>,
) -> Result<BoardStateDto, String> {
    let incognito = state.settings.read().incognito_mode;
    let store = state.board_for(incognito);
    let epoch = *store.import_epoch.lock();
    let (decoded, report) =
        tokio::task::spawn_blocking(|| -> Result<(Vec<DecodedImport>, ImportReport), String> {
            let files = read_clipboard_file_paths();
            if !files.is_empty() {
                let expanded = collect_importable_paths(files);
                if !expanded.is_empty() {
                    return decode_batch(expanded);
                }
            }

            // 2) Clipboard bitmap image
            let mut cb = Clipboard::new().map_err(|e| format!("无法打开剪贴板: {e}"))?;
            if let Ok(img) = cb.get_image() {
                let w = img.width as u32;
                let h = img.height as u32;
                if let Some(png) = commands::encode_rgba_to_png_bytes(img.bytes.as_ref(), w, h) {
                    return Ok((
                        vec![DecodedImport::Image {
                            width: w,
                            height: h,
                            png,
                        }],
                        ImportReport::default(),
                    ));
                }
            }

            // 3) Clipboard text -> creates a text/code/link/color block directly on canvas!
            if let Ok(txt) = cb.get_text() {
                if !txt.trim().is_empty() {
                    return Ok((
                        vec![DecodedImport::Text {
                            secondary: None,
                            style: None,
                            content: txt,
                            label: None,
                        }],
                        ImportReport::default(),
                    ));
                }
            }

            Err("剪贴板中没有可粘贴的图片、动图或文字".to_string())
        })
        .await
        .map_err(|e| e.to_string())??;

    commit_import(
        &app,
        &state,
        incognito,
        epoch,
        anchor_x.zip(anchor_y),
        decoded,
        report,
    )
}

#[tauri::command]
pub async fn add_history_item_to_board(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    prefer_image: Option<bool>,
    anchor_x: Option<f64>,
    anchor_y: Option<f64>,
) -> Result<BoardStateDto, String> {
    let incognito = state.settings.read().incognito_mode;
    let store = state.board_for(incognito);
    let epoch = *store.import_epoch.lock();
    let anchor = anchor_x.zip(anchor_y);
    let add = |item| {
        commit_import(
            &app,
            &state,
            incognito,
            epoch,
            anchor,
            vec![item],
            ImportReport::default(),
        )
    };
    let item = state.history.get_item(&id);

    if let Some(ref hist) = item {
        match hist.kind {
            HistoryKind::Gif => {
                if let Some(gif_path) = state.history.resolve_gif_path(&id) {
                    return add(DecodedImport::Linked {
                        path: gif_path,
                        gif: true,
                        label: Some(format!("GIF · {}", hist.created_label)),
                    });
                }
                if let Some(bytes) = state.history.read_full_image_bytes(&id) {
                    if bytes.starts_with(b"GIF8") {
                        if let Some((w, h)) = gif_dimensions(&bytes) {
                            return add(DecodedImport::Gif {
                                width: w,
                                height: h,
                                bytes,
                                label: Some(format!("GIF · {}", hist.created_label)),
                            });
                        }
                    }
                }
            }
            HistoryKind::Color => {
                let mut lines = Vec::new();
                if !hist.color_rgb.is_empty() {
                    lines.push(hist.color_rgb.clone());
                }
                if !hist.color_hsl.is_empty() {
                    lines.push(hist.color_hsl.clone());
                }
                if !hist.color_oklch.is_empty() {
                    lines.push(hist.color_oklch.clone());
                }
                return add(DecodedImport::Text {
                    content: hist.color_hex.clone(),
                    secondary: Some(lines.join("\n")),
                    style: Some("color".into()),
                    label: Some("色板取色".into()),
                });
            }
            HistoryKind::Translate if !prefer_image.unwrap_or(false) => {
                let primary = if !hist.translated_text.trim().is_empty() {
                    hist.translated_text.clone()
                } else {
                    hist.source_text.clone()
                };
                let secondary = if !hist.translated_text.trim().is_empty()
                    && !hist.source_text.trim().is_empty()
                {
                    Some(hist.source_text.clone())
                } else {
                    None
                };
                if !primary.trim().is_empty() {
                    let label = if !hist.engine_label.is_empty() {
                        Some(format!("翻译 · {}", hist.engine_label))
                    } else {
                        Some("翻译文字块".to_string())
                    };
                    return add(DecodedImport::Text {
                        content: primary,
                        secondary,
                        style: Some("translate".into()),
                        label,
                    });
                }
            }
            _ => {}
        }
    }

    if let Some(png_path) = state.history.resolve_png_path(&id) {
        return add(DecodedImport::Linked {
            path: png_path,
            gif: false,
            label: None,
        });
    }

    let bytes = state
        .history
        .read_full_image_bytes(&id)
        .ok_or_else(|| "原图不可用，请检查文件是否已移动或删除".to_string())?;
    let decoded = tokio::task::spawn_blocking(move || decode_media_bytes_inner(bytes, None))
        .await
        .map_err(|e| e.to_string())??;
    add(decoded)
}

#[tauri::command]
pub async fn add_clipboard_item_to_board(
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    anchor_x: Option<f64>,
    anchor_y: Option<f64>,
) -> Result<BoardStateDto, String> {
    if !matches!(
        window.label(),
        "settings" | "clipboard-popup" | "staged-tray"
    ) {
        return Err("不支持此窗口".into());
    }
    if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("无效的剪贴板条目标识".into());
    }
    let incognito = state.settings.read().incognito_mode;
    let anchor = anchor_x.zip(anchor_y);

    let epoch = *state.board_for(incognito).import_epoch.lock();
    let entry = crate::clipboard::store::find(&id)?;
    let item = if entry.kind == "Image" {
        let path = crate::clipboard::store::root().join(format!("images/{id}.png"));
        DecodedImport::Linked {
            path,
            gif: false,
            label: None,
        }
    } else {
        let style = match entry.kind.as_str() {
            "Code" => "code",
            "Link" => "link",
            "Color" => "color",
            _ => "note",
        };
        DecodedImport::Text {
            content: entry.text,
            secondary: None,
            style: Some(style.into()),
            label: Some("剪贴板".into()),
        }
    };
    commit_import(
        &app,
        &state,
        incognito,
        epoch,
        anchor,
        vec![item],
        ImportReport::default(),
    )
}

#[tauri::command]
pub async fn send_history_to_board(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> Result<usize, String> {
    if ids.is_empty() {
        return Ok(0);
    }
    let incognito = state.settings.read().incognito_mode;
    let store=state.board_for(incognito);
    let epoch=*store.import_epoch.lock();
    let mut entries=Vec::new();
    let mut retained=0usize;
    for id in ids {
        if let Some(path)=state.history.resolve_png_path(&id) {
            entries.push(DecodedImport::Linked{path,gif:false,label:None});
        } else if let Some(bytes)=state.history.read_full_image_bytes(&id) {
            if let Ok(item)=decode_media_bytes_inner(bytes,None) {
                retained+=item.retained_bytes();
                if retained>IMPORT_MEMORY_BUDGET {return Err("所选素材过大，请分批导入".into());}
                entries.push(item);
            }
        }
    }
    let count=entries.len();
    if count==0 {return Err("所选历史记录中没有可用图片".into());}
    commit_import(&app,&state,incognito,epoch,None,entries,ImportReport::default())?;
    open_board_window(&app,true);
    Ok(count)
}

#[tauri::command]
pub fn copy_board_item(state: State<'_, AppState>, id: String) -> Result<String, String> {
    let incognito = state.settings.read().incognito_mode;
    if let Some(item) = state.board_for(incognito).get_item(&id, incognito) {
        if item.kind == "text" {
            let text = item.text_content.unwrap_or_default();
            let mut cb = Clipboard::new().map_err(|e| format!("无法打开剪贴板: {e}"))?;
            cb.set_text(text)
                .inspect(|_| crate::clipboard::watcher::mark_own())
                .map_err(|e| format!("复制文字失败: {e}"))?;
            return Ok("已复制文字内容".to_string());
        }
        if item.kind == "gif" {
            let disk_path = if !incognito && state.board_for(incognito).gif_path(&id).is_file() {
                state.board_for(incognito).gif_path(&id)
            } else if let Some((bytes, _)) = state.board_for(incognito).read_media_bytes(&id, BoardLod::Full, incognito) {
                let tmp = std::env::temp_dir().join(format!("yeahshot_board_{id}.gif"));
                fs::write(&tmp, bytes).map_err(|e| format!("写入临时 GIF 失败: {e}"))?;
                tmp
            } else {
                return Err("未找到 GIF 数据".to_string());
            };
            crate::gif_rec::copy_file_to_clipboard(&disk_path)?;
            crate::clipboard::watcher::mark_own();
            return Ok(format!("已复制 GIF 动图 ({}×{})", item.width, item.height));
        }
    }
    let (w, h, rgba) = state.board_for(incognito).decode_rgba(&id, incognito)?;
    let mut cb = Clipboard::new().map_err(|e| format!("无法打开剪贴板: {e}"))?;
    cb.set_image(ImageData {
        width: w as usize,
        height: h as usize,
        bytes: Cow::Borrowed(&rgba),
    })
    .inspect(|_| crate::clipboard::watcher::mark_own())
    .map_err(|e| format!("复制图片失败: {e}"))?;
    Ok(format!("已复制图片 ({w}×{h})"))
}

pub(crate) fn board_image_ext(format: &str, rgba: &[u8]) -> &'static str {
    let ext = commands::default_ext_for_format_pub(format);
    if ext == "jpg" && rgba.chunks_exact(4).any(|px| px[3] != 255) {
        "png"
    } else {
        ext
    }
}

#[derive(Debug, serde::Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ExportOrigin {
    board_id: String,
    incognito: bool,
}

impl ExportOrigin {
    fn matches(&self, board: &BoardStore, private: bool) -> bool {
        self.incognito == private && board.is_active_board(&self.board_id)
    }

    fn check(&self, state: &AppState) -> Result<(), String> {
        let private = state.settings.read().incognito_mode;
        if !self.matches(state.board_for(private), private) {
            return Err("画板或无痕模式已切换，保存已停止".into());
        }
        Ok(())
    }
}

// Only the exact name confirmed in the dialog may replace an existing file.
fn reserve_unique_name(custom: Option<&str>) -> bool {
    custom.is_none_or(|p| std::path::Path::new(p).extension().is_none())
}

struct BoardExport {
    history: crate::storage::history::BoardHistoryBatch,
    origin: ExportOrigin,
    dir: PathBuf,
    stamp: String,
    format: String,
    quality: u8,
    incognito: bool,
    hist_mb: u32,
    hist_days: u32,
}
impl BoardExport {
    fn new(state: &AppState, origin: ExportOrigin) -> Result<Self, String> {
        state.board_for(origin.incognito).ensure_loaded(origin.incognito);
        origin.check(state)?;
        let s = state.settings.read();
        Ok(Self {
            history: state.history.board_batch(),
            dir: PathBuf::from(&s.screenshot_dir),
            stamp: Local::now().format("%Y%m%d_%H%M%S").to_string(),
            format: s.image_format.clone(),
            quality: s.image_quality,
            incognito: origin.incognito,
            hist_mb: s.history_max_mb,
            hist_days: s.history_retention_days,
            origin,
        })
    }

    // The boolean indicates eligibility, not a successful history commit.
    fn save(
        &mut self,
        state: &AppState,
        id: &str,
        custom: Option<String>,
        number: Option<usize>,
    ) -> Result<(PathBuf, bool), String> {
        self.origin.check(state)?;
        let board = state.board_for(self.incognito);
        let item = board
            .get_item(id, self.incognito)
            .ok_or("素材已移除或画板已切换")?;
        let automatic = reserve_unique_name(custom.as_deref());
        let target = |prefix: &str, ext: &str| -> Result<PathBuf, String> {
            self.origin.check(state)?;
            if let Some(path) = &custom {
                let mut path = PathBuf::from(path);
                if path.extension().is_none() {
                    path.set_extension(ext);
                }
                let actual = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if actual != ext && !(ext == "txt" && actual == "md") {
                    return Err(format!("请选择 .{ext} 文件"));
                }
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
                }
                Ok(path)
            } else {
                let suffix = number.map(|n| format!("_{n:02}")).unwrap_or_default();
                Ok(self
                    .dir
                    .join(format!("YeahShot_{prefix}_{}{suffix}.{ext}", self.stamp)))
            }
        };
        if item.kind == "text" {
            let body = match (item.text_secondary, item.text_content) {
                (Some(sec), Some(main)) if !sec.is_empty() => format!("{sec}\n\n{main}"),
                (_, Some(main)) => main,
                (sec, None) => sec.unwrap_or_default(),
            };
            return Ok((
                commands::write_export_bytes(target("Note", "txt")?, automatic, body.as_bytes())?,
                false,
            ));
        }
        if item.kind == "gif" {
            let (bytes, _) = board
                .shared_media(id, BoardLod::Full, self.incognito)
                .ok_or("未找到动图")?;
            return Ok((
                commands::write_export_bytes(target("Board", "gif")?, automatic, &bytes)?,
                false,
            ));
        }
        let (w, h, rgba) = board.decode_rgba(id, self.incognito)?;
        let ext = if custom.is_none() {
            board_image_ext(&self.format, &rgba)
        } else {
            "png"
        };
        let path = commands::write_rgba_by_settings_pub(
            target("Board", ext)?,
            &rgba,
            w,
            h,
            ext,
            self.quality,
            automatic,
        )?;
        let index = !self.incognito && !state.settings.read().incognito_mode;
        if index {
            self.history.stage(
                &rgba,
                w,
                h,
                path.to_string_lossy().into_owned(),
            );
        }
        Ok((path, index))
    }
}

#[tauri::command]
pub async fn save_board_item(
    app: AppHandle,
    id: String,
    custom_path: Option<String>,
    origin: ExportOrigin,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let mut export = BoardExport::new(&state, origin)?;
        if custom_path.is_none() {
            fs::create_dir_all(&export.dir).map_err(|e| format!("创建目录失败：{e}"))?;
        }
        let (path, _) = export.save(&state, &id, custom_path, None)?;
        if !state.settings.read().incognito_mode {
            export.history.finish(export.hist_mb, export.hist_days);
        }
        Ok(path.to_string_lossy().into_owned())
    }).await.map_err(|e| format!("保存任务中断：{e}"))?
}

pub(crate) fn current_export_origin(state: &AppState) -> ExportOrigin {
    let incognito = state.settings.read().incognito_mode;
    let board = state.board_for(incognito);
    board.ensure_loaded(incognito);
    let board_id = board.layout.read().board_id.clone();
    ExportOrigin { board_id, incognito }
}

#[tauri::command]
pub async fn pin_board_item(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<String, String> {
    let incognito = state.settings.read().incognito_mode;
    let (w, h, rgba) = state.board_for(incognito).decode_rgba(&id, incognito)?;
    let (cx, cy) = crate::capture::get_cursor_physical_pos();
    let sx = cx.saturating_sub((w as i32) / 2);
    let sy = cy.saturating_sub((h as i32) / 2);
    let label = commands::next_pin_label();
    let pin_data = Arc::new(PinData {
        id: label.clone(),
        kind: PinKind::Image,
        tack: None,
        corner_radius: 0,
        width: w,
        height: h,
        rgba,
        blocks: Vec::new(),
        translations: HashMap::new(),
        color_info: None,
    });
    if commands::try_native_picture_pub(&app, &pin_data, Some((sx, sy))).await {
        return Ok(label);
    }
    commands::open_webview_pin(&app, &state, pin_data, sx, sy)
}

#[tauri::command]
pub async fn ocr_board_item(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    translate: bool,
) -> Result<(), String> {
    let incognito = state.settings.read().incognito_mode;
    let (w, h, rgba) = state.board_for(incognito).decode_rgba(&id, incognito)?;
    commands::start_text_from_rgba(&app, w, h, rgba, translate).await
}

#[tauri::command]
pub async fn save_board_items(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<String>,
    view: bool,
    origin: ExportOrigin,
) -> Result<serde_json::Value, String> {
    let mut export = BoardExport::new(&state, origin.clone())?;
    let incognito = export.incognito;
    // An empty or stale selection must never expand to the entire active board.
    let mut target_ids = ids;
    let mut seen = std::collections::HashSet::new();
    target_ids.retain(|id| seen.insert(id.clone()));
    if target_ids.is_empty() {
        return Err("画板为空".into());
    }

    let handle = app.clone();
    let (saved, indexed, eligible, failed, dir) = tauri::async_runtime::spawn_blocking(move || {
        let state = handle.state::<AppState>();
        fs::create_dir_all(&export.dir).map_err(|e| format!("创建目录失败：{e}"))?;
        let mut saved = 0usize;
        let mut eligible = 0usize;
        let mut failed = Vec::new();
        for (idx, id) in target_ids.iter().enumerate() {
            let n = idx + 1;
            if let Err(e) = export.origin.check(&state) {
                failed.extend((n..=target_ids.len()).map(|i| format!("第 {i} 项 · {e}")));
                break;
            }
            match export.save(&state, id, None, Some(n)) {
                Ok((_, in_history)) => {
                    saved += 1;
                    eligible += usize::from(in_history);
                }
                Err(e) => failed.push(format!("第 {n} 项 · {e}")),
            }
        }
        let indexed = if state.settings.read().incognito_mode {
            0
        } else {
            export.history.finish(export.hist_mb, export.hist_days)
        };
        Ok::<_, String>((saved, indexed, eligible, failed, export.dir))
    }).await.map_err(|e| format!("保存任务中断：{e}"))??;

    let mut view_error = None;
    if view && saved > 0 && origin.check(&state).is_ok() {
        if indexed == saved && !state.settings.read().incognito_mode {
            crate::popup::navigate_settings(&app, "history".to_string());
        } else {
            view_error = crate::platform::open_directory(&dir).err().map(|e| e.to_string());
        }
    }
    Ok(serde_json::json!({
        "saved": saved,
        "failed": failed,
        "indexed": indexed,
        "notIndexed": eligible.saturating_sub(indexed),
        "incognito": incognito,
        "viewError": view_error
    }))
}

#[tauri::command]
pub async fn compose_board_collage(
    app: AppHandle,
    req: CollageRequest,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || export_collage(&app, req))
        .await.map_err(|e| format!("拼图任务中断：{e}"))?
}

fn export_collage(app: &AppHandle, mut req: CollageRequest) -> Result<String, String> {
    let state = app.state::<AppState>();
    let incognito = req.origin.incognito;
    let board = state.board_for(incognito);
    board.ensure_loaded(incognito);
    let epoch = *board.import_epoch.lock();
    req.origin.check(&state)?;
    if req.item_ids.is_empty() || (req.mode != "free" && req.item_ids.len() < 2) {
        return Err("拼图素材不足，请重新选择".into());
    }
    if !matches!(req.action.as_str(), "save" | "saveAs" | "copy") {
        return Err("无法识别拼图操作".into());
    }
    let mut sources = Vec::with_capacity(req.item_ids.len());
    let mut cards = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for id in &req.item_ids {
        if !seen.insert(id) {
            return Err("拼图素材重复，请重新选择".into());
        }
        let item = board.get_item(id, incognito).ok_or("画板内容已变化，请重新拼图")?;
        let size = if item.kind == "text" {
            let encoded = req.text_cards.remove(id).ok_or("文字卡未加载，请重新拼图")?;
            let bytes = BASE64.decode(encoded).map_err(|_| "文字卡读取失败")?;
            let size = image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Png)
                .into_dimensions().map_err(|_| "文字卡读取失败")?;
            cards.insert(id.as_str(), bytes);
            size
        } else {
            (item.width, item.height)
        };
        sources.push((id.clone(), size));
    }
    let cards = parking_lot::Mutex::new(cards);
    let (ow, oh, rgba) = compose_streamed(
        &req.mode, &sources, &req.free_items, req.align_max, req.gap, req.padding,
        req.corner_radius, &req.background, |idx| {
            req.origin.check(&state)?;
            let id = &sources[idx].0;
            let card = cards.lock().remove(id.as_str());
            if let Some(bytes) = card {
                return image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                    .map(|im| im.into_rgba8()).map_err(|_| "文字卡读取失败".into());
            }
            let (w, h, bytes) = board.decode_rgba(id, incognito)
                .map_err(|_| format!("第 {} 项图片读取失败，请检查原图", idx + 1))?;
            RgbaImage::from_raw(w, h, bytes).ok_or_else(|| "图片尺寸异常".into())
        },
    )?;
    let png_bytes = if req.add_to_board {
        Some(commands::encode_rgba_to_png_bytes(&rgba, ow, oh).ok_or("拼图编码失败")?)
    } else {
        None
    };
    req.origin.check(&state)?;
    drop(board.import_guard(epoch)?);

    let (img_format, img_quality, dir_str, hist_mb, hist_days) = {
        let s = state.settings.read();
        (
            s.image_format.clone(),
            s.image_quality,
            s.screenshot_dir.clone(),
            s.history_max_mb,
            s.history_retention_days,
        )
    };

    let mode_label = match req.mode.as_str() {
        "horizontal" => "横向拼图",
        "vertical" => "纵向拼图",
        "grid" => "网格拼图",
        _ => "自由拼图",
    };

    let msg = if req.action == "save" || req.action == "saveAs" {
        let automatic = reserve_unique_name(req.custom_path.as_deref());
        let target_path = if let Some(p) = req.custom_path {
            let mut path = PathBuf::from(p);
            if path.extension().is_none() { path.set_extension("png"); }
            if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png")) {
                return Err("请选择 PNG 格式".into());
            }
            path
        } else {
            let dir = PathBuf::from(dir_str);
            fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {e}"))?;
            let ts = Local::now().format("%Y%m%d_%H%M%S");
            let ext = if req.background == "transparent" {
                "png"
            } else {
                commands::default_ext_for_format_pub(&img_format)
            };
            dir.join(format!("YeahShot_Board_{ts}.{ext}"))
        };
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
        }
        let eff_fmt = if req.background == "transparent" {
            "png"
        } else {
            &img_format
        };
        let final_path = match png_bytes.as_deref() {
            Some(png) if target_path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png")) =>
                commands::write_export_bytes(target_path, automatic, png)?,
            _ => commands::write_rgba_by_settings_pub(target_path, &rgba, ow, oh, eff_fmt, img_quality, automatic)?,
        };
        if !incognito && !state.settings.read().incognito_mode {
            let pstr = final_path.to_string_lossy().into_owned();
            state.history.add_screenshot(&rgba, ow, oh, pstr, hist_mb, hist_days);
        }
        format!("已保存{mode_label} ({ow}×{oh})")
    } else {
        let mut cb = Clipboard::new().map_err(|e| format!("无法打开剪贴板: {e}"))?;
        cb.set_image(ImageData {
            width: ow as usize,
            height: oh as usize,
            bytes: Cow::Borrowed(&rgba),
        })
        .inspect(|_| crate::clipboard::watcher::mark_own())
        .map_err(|e| format!("复制拼图失败: {e}"))?;
        drop(cb);
        if !incognito && !state.settings.read().incognito_mode {
            state.history.record_screenshot(&rgba, (ow, oh), String::new(), png_bytes.as_deref(), hist_mb, hist_days);
        }
        format!("已复制{mode_label} ({ow}×{oh})")
    };

    if let Some(png) = png_bytes {
        {
            let settings = state.settings.read();
            let Ok(_guard) = board.import_guard(epoch) else {
                return Ok(format!("{msg}，画板已变化，未添加拼图"));
            };
            if !req.origin.matches(board, settings.incognito_mode) {
                return Ok(format!("{msg}，画板已切换，未添加拼图"));
            }
            if board.count(incognito) >= MAX_BOARD_ITEMS {
                return Ok(format!("{msg}，画板已满，未添加拼图"));
            }
            board.push_image(ow, oh, png, 0, true, None, incognito);
        }
        emit_board_updated(app, &state);
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_img(w: u32, h: u32, rgba: [u8; 4]) -> RgbaImage {
        ImageBuffer::from_pixel(w, h, Rgba(rgba))
    }

    #[test]
    fn regular_collages_fit_after_rounding_and_keep_every_tile() {
        for mode in ["horizontal", "vertical", "grid"] {
            for align in [true, false] {
                for (n, w, h, gap, pad) in [(150, 100, 100, 0, 0), (9, 4000, 4000, 16, 20),
                    (37, 300, 730, 1, 1), (150, 1, 18000, 64, 64)] {
                    let sources = vec![(String::new(), (w,h)); n];
                    let mut slots = vec![];
                    let (ow,oh) = plan_regular_collage(mode, &sources, align, gap, pad, &mut slots).unwrap();
                    assert!(ow <= 8192 && oh <= 8192 && ow as u64 * oh as u64 <= 48_000_000);
                    assert_eq!(slots.len(), n);
                    for (_,x,y,dw,dh) in slots {
                        assert!(dw > 0 && dh > 0 && x + dw <= ow && y + dh <= oh);
                    }
                    if n == 150 && w == 100 && mode == "horizontal" { assert_eq!((ow,oh), (8100,54)); }
                }
            }
        }
    }

    // Optional isolated benchmark. Files are read-only, numbered 0-1920.png
    // through 149-1920.png. Run alone to keep memory samples meaningful.
    #[test]
    #[ignore = "requires local 150-image fixture directory"]
    fn collage_150_photos() {
        let dir = PathBuf::from(std::env::var_os("YS_COLLAGE_FIXTURES").unwrap());
        let sources: Vec<_> = (0..150).map(|n| (n.to_string(), (1920, 1080))).collect();
        let start = std::time::Instant::now();
        let stats = parking_lot::Mutex::new((0usize, 0u64, std::time::Duration::ZERO));
        let (w,h,rgba) = compose_streamed("grid", &sources, &[], true, 16, 20, 12, "dark", |idx| {
            let tick = std::time::Instant::now();
            let bytes = fs::read(dir.join(format!("{idx}-1920.png"))).unwrap();
            let im = image::load_from_memory(&bytes).unwrap().into_rgba8();
            let elapsed = tick.elapsed();
            let mut stats = stats.lock();
            stats.0 += 1;
            stats.1 = stats.1.max(crate::platform::current_process_working_set_mib().unwrap_or(0));
            stats.2 += elapsed;
            Ok(im)
        }).unwrap();
        let (count, peak, decoding) = stats.into_inner();
        assert_eq!(count, 150);
        assert!(w <= 8192 && h <= 8192);
        let render = start.elapsed();
        let encoded = commands::encode_rgba_to_png_bytes(&rgba,w,h).unwrap();
        println!("summed read+decode {:?}, render including decode {:?}, encode {:?}, sampled working set {peak} MiB",
            decoding, render, start.elapsed() - render);
        println!("{w}x{h}, {} PNG bytes, total {:?}, final working set {:?} MiB",
            encoded.len(), start.elapsed(), crate::platform::current_process_working_set_mib());
    }

    #[test]
    fn parallel_tiles_match_serial_blending_and_propagate_errors() {
        let sources: Vec<_> = (0..7).map(|i| (i.to_string(), (512, 256))).collect();
        let placements: Vec<_> = (0..7).map(|i| (i, i as u32, 0, 32, 32)).collect();
        let render = |workers, fail| {
            let mut canvas = RgbaImage::new(40, 32);
            render_tiles(&mut canvas, &sources, &placements, 6, workers, |i| {
                if fail && i == 1 {
                    return Err("decode failed".to_string());
                }
                Ok(solid_img(512, 256, [i as u8 * 40, 80, 120, 128]))
            })?;
            Ok::<_, String>(canvas)
        };
        assert_eq!(render(1, false).unwrap(), render(3, false).unwrap());
        assert_eq!(render(3, true).unwrap_err(), "decode failed");
    }

    #[test]
    fn streamed_collage_checks_dimensions_and_stops_on_failure() {
        let dims = vec![("a".into(), (2, 1)), ("b".into(), (2, 1)), ("c".into(), (2, 1))];
        let read = parking_lot::Mutex::new(Vec::new());
        let err = compose_streamed("horizontal", &dims, &[], false, 0, 0, 0, "transparent", |i| {
            read.lock().push(i);
            Ok(solid_img(if i == 1 { 3 } else { 2 }, 1, [255; 4]))
        }).unwrap_err();
        assert!(err.contains("尺寸"));
        assert_eq!(*read.lock(), [0, 1]);
        for mode in ["horizontal", "vertical", "grid"] {
            let (w, h, pixels) = compose_streamed(mode, &dims, &[], false, 0, 0, 0, "transparent",
                |i| Ok(solid_img(2, 1, [i as u8, 0, 0, 255]))).unwrap();
            assert_eq!(pixels.len(), (w * h * 4) as usize);
            assert_eq!(pixels.chunks_exact(4).filter(|p| p[0] == 2).count(), 2);
        }
        let extreme = vec![("a".into(), (100_000, 1)), ("b".into(), (1, 100_000))];
        assert!(compose_streamed("horizontal", &extreme, &[], true, 16, 0, 0, "dark",
            |_| panic!("must reject overflow before decode")).is_err());
    }

    #[test]
    fn free_collage_keeps_distant_tiles_and_exact_padding() {
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        let sources = vec![("a".into(), solid_img(1, 1, red)), ("b".into(), solid_img(1, 1, blue))];
        let mut free = vec![
            FreeCollageItem { id: "a".into(), x: -50000.0, y: 0.0, width: 1.0, height: 1.0, z_index: 1 },
            FreeCollageItem { id: "b".into(), x: 50000.0, y: 0.0, width: 1.0, height: 1.0, z_index: 2 },
        ];
        let (w, h, pixels) = compose_board_collage_rgba("free", &sources, &free, false, 0, 2, 0, "transparent").unwrap();
        let img = RgbaImage::from_raw(w, h, pixels).unwrap();
        assert_eq!((w, h), (8192, 5));
        assert_eq!(img[(2, 2)].0, red);
        assert_eq!(img[(w-3, 2)].0, blue);
        assert_eq!(img[(w-2, 2)][3], 0);
        free[1].x = free[0].x;
        free[1].z_index = -1;
        let (_, _, pixels) = compose_board_collage_rgba("free", &sources, &free, false, 0, 0, 0, "transparent").unwrap();
        assert_eq!(pixels, red);
        free[1].id = "a".into();
        assert!(compose_board_collage_rgba("free", &sources, &free, false, 0, 0, 0, "transparent").is_err());
    }

    #[test]
    fn collage_blends_use_unrounded_alpha_for_color() {
        // Compare every pair of 8-bit opacities against straight-alpha source over.
        let mut src = solid_img(256, 256, [240, 30, 179, 0]);
        let mut dst = solid_img(256, 256, [240, 210, 80, 0]);
        for (x, y, pixel) in src.enumerate_pixels_mut() {
            pixel[3] = x as u8;
            dst[(x, y)][3] = y as u8;
        }
        blit_alpha(&mut dst, &src, 0, 0);
        for (x, y, p) in dst.enumerate_pixels() {
            let top = x as f64;
            let bottom = y as f64 * (1.0 - top / 255.0);
            let sum = top + bottom;
            assert_eq!(p[3], sum.round() as u8);
            assert_eq!(p[0], 240, "identical color changed at {x}, {y}");
            if sum > 0.0 {
                let expected = (30.0 * top + 210.0 * bottom) / sum;
                assert!((p[1] as f64 - expected).abs() <= 0.500001);
            }
        }
    }

    #[test]
    fn transparent_pixels_do_not_tint_resized_collage_edges() {
        let mut image = solid_img(2, 1, [0, 255, 0, 0]);
        image[(0, 0)] = Rgba([255, 0, 0, 255]);
        let resized = resize_collage_tile(image, 9, 1);
        let middle = resized[(4, 0)];
        assert!((120..=135).contains(&middle[3]));
        assert_eq!(middle[0], 255);
        assert_eq!(middle[1], 0);
    }

    #[test]
    fn compose_grid_and_free_preserve_resolution_and_alpha() {
        let a = solid_img(200, 100, [255, 0, 0, 255]);
        let b = solid_img(400, 200, [0, 255, 0, 255]);
        let sources = vec![("a".into(), a), ("b".into(), b)];

        // Grid collage with transparent background and rounded corners
        let (gw, gh, gbytes) = compose_board_collage_rgba("grid", &sources, &[], true, 10, 12, 8, "transparent").unwrap();
        assert_eq!(gw, 12 * 2 + 400 * 2 + 10);
        assert_eq!(gh, 12 * 2 + 200);
        assert_eq!(gbytes.len(), (gw * gh * 4) as usize);
        // Corner pixel should be transparent
        assert_eq!(gbytes[3], 0);

        // Free collage preserves 400x200 density when both displayed at 200x100 on canvas
        let free = vec![
            FreeCollageItem { id: "a".into(), x: 0.0, y: 0.0, width: 200.0, height: 100.0, z_index: 1 },
            FreeCollageItem { id: "b".into(), x: 220.0, y: 0.0, width: 200.0, height: 100.0, z_index: 2 },
        ];
        let (fw, fh, fbytes) = compose_board_collage_rgba("free", &sources, &free, true, 0, 10, 0, "dark").unwrap();
        // density = max(200/200, 400/200) = 2.0 -> span 420x100 -> 840x200 + 20 pad = 860x220
        assert_eq!(fw, 860);
        assert_eq!(fh, 220);
        assert_eq!(fbytes.len(), (fw * fh * 4) as usize);
    }

    #[test]
    fn free_spot_avoids_overlap_with_pinned_items() {
        let pinned = vec![BoardItem {
            id: "bd-1".into(),
            kind: "image".into(),
            width: 300,
            height: 200,
            x: 0.0,
            y: 0.0,
            display_w: 300.0,
            display_h: 200.0,
            z_index: 1,
            depth: 1,
            is_collage: false,
            created_label: "12:00:00".into(),
            pinned_pos: true,
            group_id: None,
            text_content: None,
            text_secondary: None,
            text_style: None,
            source_label: None,
        }];
        let (nx, ny) = find_free_spot(&pinned, 300.0, 200.0);
        assert!(!overlaps_any(&pinned, nx, ny, 300.0, 200.0, 0.0));
    }

    #[test]
    fn private_preview_shares_bytes_and_eviction_preserves_originals() {
        let store = BoardStore::new();
        let item = store.push_image(1, 1, vec![1,2,3], 1, false, None, true);
        let get = || store.shared_media(&item.id, BoardLod::Low, true).unwrap().0;
        let a = get();
        assert!(Arc::ptr_eq(&a, &get()));
        store.previews.lock().put("other", BoardLod::Mid,
            (Arc::new(Vec::with_capacity(PreviewCache::BUDGET)), "image/png"));
        assert!(store.previews.lock().get(&item.id, BoardLod::Low).is_none());
        assert!(Arc::ptr_eq(&a, &get()));
        store.clear_all(true);
        assert!(store.shared_media(&item.id, BoardLod::Low, true).is_none());
    }

    #[test]
    fn recover_latest_board_without_reviving_deleted_notes() {
        let root = std::env::temp_dir().join(format!("ys-layout-recover-{}-{}", std::process::id(), Local::now().timestamp_micros()));
        let board = BoardStore::open_at(root.clone());
        board.push_text("obsolete".into(), None, None, None, None, false);
        board.clear_all(false);
        let item = board.push_image(2, 2, vec![42], 1, false, None, false);
        let path = board.img_path(&item.id);
        fs::remove_file(&path).unwrap();
        fs::write(board.layout_path(), "{").unwrap();
        let recovered = BoardStore::open_at(root.clone());
        assert_eq!(recovered.count(false), 1);
        recovered.try_persist_layout(false).unwrap();
        fs::write(path, [42]).unwrap();
        let reopened = BoardStore::open_at(root.clone());
        assert_eq!(reopened.read_png_bytes(&item.id, false, false).unwrap(), [42]);
        fs::remove_file(root.join("layout.backup.json")).unwrap();
        fs::rename(board.layout_path(), root.join("layout.json.tmp")).unwrap();
        assert_eq!(BoardStore::open_at(root.clone()).count(false), 1);
        assert!(board.layout_path().is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn damaged_or_newer_board_is_not_overwritten_by_autosave() {
        let root = std::env::temp_dir().join(format!("ys-layout-guard-{}-{}", std::process::id(), Local::now().timestamp_micros()));
        fs::create_dir_all(&root).unwrap();
        for raw in ["broken", r#"{"version":999,"items":[]}"#] {
            let board = BoardStore::open_at(root.clone());
            fs::write(board.layout_path(), raw).unwrap();
            let item = board.push_image(1, 1, vec![9], 1, false, None, false);
            assert!(board.state_dto(false).load_failed);
            assert!(board.try_persist_layout(false).is_err());
            assert_eq!(board.read_png_bytes(&item.id, false, false).unwrap(), [9]);
            assert!(!board.img_path(&item.id).exists());
            assert_eq!(fs::read_to_string(board.layout_path()).unwrap(), raw);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn private_board_cannot_delete_persistent_assets_or_replace_layout() {
        let root = std::env::temp_dir().join(format!("ys-private-test-{}", std::process::id()));
        let normal = BoardStore::open_at(root.clone());
        let private = BoardStore::open_at(root.clone());
        let image = normal.push_image(1, 1, vec![7], 1, false, None, false);
        let disk = fs::read(normal.layout_path()).unwrap();
        private.push_text("temporary".into(), None, None, None, None, true);
        private.remove_items(&[image.id.clone()], true);
        private.clear_all(true);
        assert_eq!(fs::read(normal.img_path(&image.id)).unwrap(), [7]);
        assert_eq!(fs::read(normal.layout_path()).unwrap(), disk);
        assert_eq!(private.count(true), 0);
        fs::create_dir(root.join("layout.json.tmp")).unwrap();
        assert!(normal.try_persist_layout(false).is_err());
        normal.remove_items(&[image.id.clone()], false);
        assert!(normal.state_dto(false).save_failed);
        assert!(normal.img_path(&image.id).is_file());
        assert_eq!(fs::read(normal.layout_path()).unwrap(), disk);
        fs::remove_dir(root.join("layout.json.tmp")).unwrap();
        normal.try_persist_layout(false).unwrap();
        assert!(!normal.img_path(&image.id).exists());
        assert!(!normal.state_dto(false).save_failed);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn lod_tiers_gif_and_text_persist_cleanly() {
        let root = std::env::temp_dir().join(format!(
            "ys-board-lod-gif-text-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let store = BoardStore::open_at(root.clone());

        // 1) Large 2000x1000 image exercises 3-tier LOD: Low (<=480), Mid (<=1440), Full (2000x1000)
        let big_rgba = vec![64u8, 128, 220, 255].repeat(2000 * 1000);
        let big_png = commands::encode_rgba_to_png_bytes(&big_rgba, 2000, 1000).unwrap();
        let img_item = store.push_image(2000, 1000, big_png, 1, false, None, false);

        let (low_bytes, low_mime) = store.read_media_bytes(&img_item.id, BoardLod::Low, false).unwrap();
        assert_eq!(low_mime, "image/jpeg");
        let low_im = image::load_from_memory(&low_bytes).unwrap();
        assert_eq!(low_im.dimensions(), (480, 240));

        let (mid_bytes, _) = store.read_media_bytes(&img_item.id, BoardLod::Mid, false).unwrap();
        let mid_im = image::load_from_memory(&mid_bytes).unwrap();
        assert_eq!(mid_im.dimensions(), (1440, 720));

        let (full_bytes, _) = store.read_media_bytes(&img_item.id, BoardLod::Full, false).unwrap();
        let full_im = image::load_from_memory(&full_bytes).unwrap();
        assert_eq!(full_im.dimensions(), (2000, 1000));

        // 2) Animated GIF preserves raw GIF89a bytes at Full and decodes first frame for RGBA/Low
        let mut gif_bytes = Vec::new();
        {
            let mut enc = gif::Encoder::new(&mut gif_bytes, 8, 6, &[]).unwrap();
            let mut px = [255u8, 0, 128, 255].repeat(48);
            let frame = gif::Frame::from_rgba_speed(8, 6, &mut px, 10);
            enc.write_frame(&frame).unwrap();
        }
        let gif_item = store.push_gif(8, 6, gif_bytes.clone(), Some((20.0, 30.0)), Some("anim.gif".into()), false);
        assert_eq!(gif_item.kind, "gif");
        let (served_gif, gif_mime) = store.read_media_bytes(&gif_item.id, BoardLod::Full, false).unwrap();
        assert_eq!(gif_mime, "image/gif");
        assert_eq!(served_gif, gif_bytes);
        let (gw, gh, grgba) = store.decode_rgba(&gif_item.id, false).unwrap();
        assert_eq!((gw, gh), (8, 6));
        assert_eq!(grgba.len(), 8 * 6 * 4);

        // 3) Text block persists and reloads cleanly without any image backing file
        let txt_item = store.push_text(
            "https://github.com/UIRey/YeahShot".into(),
            None,
            None,
            Some("GitHub".into()),
            Some((120.0, 80.0)),
            false,
        );
        assert_eq!(txt_item.kind, "text");
        assert_eq!(txt_item.text_style.as_deref(), Some("link"));

        // Reopen fresh store from disk to verify persistence of image + gif + text
        let reopened = BoardStore::open_at(root.clone());
        let dto = reopened.state_dto(false);
        assert_eq!(dto.items.len(), 3);
        assert!(dto.items.iter().any(|i| i.kind == "image"));
        assert!(dto.items.iter().any(|i| i.kind == "gif"));
        assert!(dto.items.iter().any(|i| i.kind == "text" && i.text_style.as_deref() == Some("link")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn v1_layout_migrates_with_backup_and_preserves_items_groups_viewport() {
        let dir = std::env::temp_dir().join(format!(
            "ys-board-migrate-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let sample_png = commands::encode_rgba_to_png_bytes(&[200, 100, 50, 255].repeat(16), 4, 4).unwrap();
        fs::write(dir.join("img_bd-7.png"), &sample_png).unwrap();

        let v1_json = r#"{
          "version": 1,
          "items": [{
            "id": "bd-7",
            "width": 4,
            "height": 4,
            "x": 120.5,
            "y": -48.0,
            "displayW": 200.0,
            "displayH": 150.0,
            "zIndex": 3,
            "depth": 1,
            "isCollage": false,
            "createdLabel": "09:30:00",
            "pinnedPos": true,
            "groupId": "g-1"
          }],
          "groups": [{"id": "g-1", "name": "分组 1"}],
          "viewport": {"panX": 88.0, "panY": -16.0, "zoom": 1.25},
          "arrangeMode": "free",
          "showGrid": true,
          "alwaysOnTop": true,
          "hideOnCapture": true
        }"#;
        fs::write(dir.join("layout.json"), v1_json).unwrap();

        let store = BoardStore::open_at(dir.clone());
        let dto = store.state_dto(false);
        assert_eq!(dto.version, BOARD_LAYOUT_VERSION);
        assert_eq!(dto.board_id, "default");
        assert_eq!(dto.board_name, "临时收集");
        assert!(!dto.always_on_top);
        assert_eq!(dto.items.len(), 1);
        assert_eq!(dto.items[0].id, "bd-7");
        assert!((dto.items[0].x - 120.5).abs() < 1e-6);
        assert_eq!(dto.groups.len(), 1);
        assert!((dto.viewport.zoom - 1.25).abs() < 1e-6);
        assert!(dir.join("layout.v1.bak.json").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn linked_png_survives_source_deletion_and_stays_exportable() {
        let root = std::env::temp_dir().join(format!(
            "ys-board-link-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let src_dir = root.join("src");
        let board_dir = root.join("board");
        fs::create_dir_all(&src_dir).unwrap();

        let png = commands::encode_rgba_to_png_bytes(&[12, 34, 56, 255].repeat(24), 6, 4).unwrap();
        let src_file = src_dir.join("clip.png");
        fs::write(&src_file, &png).unwrap();

        let store = BoardStore::open_at(board_dir);
        let item = store
            .push_linked_png(&src_file, 1, false, Some((100.0, 200.0)), false)
            .unwrap();
        assert_eq!((item.width, item.height), (6, 4));
        assert!(item.pinned_pos);

        // Clearing history/clipboard deletes original source file; board asset MUST remain intact!
        fs::remove_file(&src_file).unwrap();
        let (w, h, rgba) = store.decode_rgba(&item.id, false).unwrap();
        assert_eq!((w, h), (6, 4));
        assert_eq!(&rgba[0..4], &[12, 34, 56, 255]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn curated_items_are_never_silently_evicted_at_capacity() {
        let store = BoardStore::new();
        let tiny_png = commands::encode_rgba_to_png_bytes(&[10, 20, 30, 255].repeat(4), 2, 2).unwrap();

        // Add a curated text note first (index 0), then a pinned image (index 1), then fill up to MAX_BOARD_ITEMS with auto images.
        let note = store.push_text("重要手写便签".into(), None, Some("note".into()), None, None, true);
        let pinned = store.push_image(2, 2, tiny_png.clone(), 1, false, Some((10.0, 20.0)), true);
        let first_auto = store.push_image(2, 2, tiny_png.clone(), 1, false, None, true);
        for _ in 3..MAX_BOARD_ITEMS {
            store.push_image(2, 2, tiny_png.clone(), 1, false, None, true);
        }
        assert_eq!(store.count(true), MAX_BOARD_ITEMS);

        // One more auto-collected image should evict `first_auto` (oldest unpinned auto image), NOT `note` or `pinned`!
        let extra = store.push_image(2, 2, tiny_png, 1, false, None, true);
        let dto = store.state_dto(true);
        assert_eq!(dto.items.len(), MAX_BOARD_ITEMS);
        assert!(dto.items.iter().any(|i| i.id == note.id), "text note must never be evicted");
        assert!(dto.items.iter().any(|i| i.id == pinned.id), "pinned image must never be evicted");
        assert!(dto.items.iter().any(|i| i.id == extra.id));
        assert!(!dto.items.iter().any(|i| i.id == first_auto.id), "oldest unpinned auto image should rotate out");
    }
}

#[cfg(test)]
mod export_tests {
    use super::*;

    #[test]
    fn concurrent_exports_and_failed_replacement_preserve_existing_files() {
        let dir = std::env::temp_dir().join(format!(
            "ys-export-{}-{}",
            std::process::id(),
            Local::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&dir).unwrap();
        let dest = dir.join("同名.gif");
        fs::write(&dest, b"original").unwrap();
        std::thread::scope(|scope| {
            let tasks: Vec<_> = (0..8u8)
                .map(|n| {
                    let path = dest.clone();
                    scope.spawn(move || commands::write_export_bytes(path, true, &[n]).unwrap())
                })
                .collect();
            for (n, task) in tasks.into_iter().enumerate() {
                assert_eq!(fs::read(task.join().unwrap()).unwrap(), [n as u8]);
            }
        });
        for auto in [true, false] {
            assert!(commands::write_export_file(dest.clone(), auto, |mut file| {
                std::io::Write::write_all(&mut file, b"partial").unwrap();
                Err("simulated disk error".into())
            })
            .is_err());
            assert_eq!(fs::read(&dest).unwrap(), b"original");
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 9);
        }
        commands::write_export_bytes(dest.clone(), false, b"replacement").unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"replacement");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 9);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn export_origin_requires_both_board_and_privacy_mode() {
        let store = BoardStore::new();
        let origin = ExportOrigin { board_id: "default".into(), incognito: false };
        assert!(origin.matches(&store, false));
        assert!(!origin.matches(&store, true));
        store.layout.write().board_id = "other".into();
        assert!(!origin.matches(&store, false));
    }

    #[test]
    fn only_exact_dialog_names_can_replace_files() {
        assert!(reserve_unique_name(None));
        assert!(reserve_unique_name(Some("dir.with.dot/同名")));
        assert!(!reserve_unique_name(Some("同名.PNG")));
    }

    #[test]
    fn transparent_cutout_survives_jpeg_default() {
        let pixels = [255, 20, 3, 255, 1, 2, 3, 127];
        assert_eq!(board_image_ext("jpg", &pixels[..4]), "jpg");
        assert_eq!(board_image_ext("webp", &pixels), "webp");
        let ext = board_image_ext("jpeg", &pixels);
        assert_eq!(ext, "png");
        let path = std::env::temp_dir().join(format!("ys-alpha-{}.{ext}", std::process::id()));
        let path =
            commands::write_rgba_by_settings_pub(path, &pixels, 2, 1, "jpeg", 90, true).unwrap();
        assert_eq!(image::open(&path).unwrap().into_rgba8().into_raw(), pixels);
        fs::remove_file(path).unwrap();
    }
}
