pub mod history;

use crate::security;
use directories::{ProjectDirs, UserDirs};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

fn default_repeat_hotkey() -> String {
    "Alt+R".to_string()
}

fn default_clipboard_hotkey() -> String {
    "Alt+V".to_string()
}

fn default_nested_hotkey() -> String {
    "Alt+F1".to_string()
}

fn default_board_hotkey() -> String {
    "Alt+B".to_string()
}

fn default_provider_id() -> String {
    "builtin_free".to_string()
}

fn default_prompt_template_id() -> String {
    "general".to_string()
}

fn default_vlm_provider_id() -> String {
    "qwen_vl".to_string()
}

fn default_vlm_base_url() -> String {
    "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string()
}

fn default_vlm_model() -> String {
    "qwen-vl-plus".to_string()
}

fn default_vlm_max_edge_px() -> u32 {
    1280
}

fn default_true() -> bool {
    true
}

fn default_history_max_mb() -> u32 {
    200
}

fn default_history_retention_days() -> u32 {
    30
}

fn default_image_format() -> String {
    "png".to_string()
}

fn default_ocr_tier() -> String {
    "fast".to_string()
}

fn default_image_quality() -> u8 {
    95
}

fn default_export_scale_mode() -> String {
    "physical".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HotkeySettings {
    pub translate_capture: String,
    pub screenshot_capture: String,
    pub color_picker: String,
    #[serde(default = "default_repeat_hotkey")]
    pub repeat_translate: String,
    #[serde(default = "default_clipboard_hotkey")]
    pub clipboard_translate: String,
    #[serde(default="clip_key")] pub clipboard_history:String,
    #[serde(default = "default_nested_hotkey")]
    pub nested_capture: String,
    #[serde(default = "default_board_hotkey")]
    pub board_toggle: String,
    #[serde(default="gif_stop_key")] pub gif_stop: String,
    #[serde(default="gif_pause_key")] pub gif_pause: String,
    #[serde(default="trace_key")] pub board_trace: String,
}

fn gif_stop_key()->String {"F9".into()}
fn gif_pause_key()->String {"F8".into()}
fn trace_key()->String {"Ctrl+Alt+T".into()}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            translate_capture: "Alt+Q".to_string(),
            screenshot_capture: "F1".to_string(),
            color_picker: "Alt+C".to_string(),
            repeat_translate: default_repeat_hotkey(),
            clipboard_translate: default_clipboard_hotkey(),clipboard_history:clip_key(),
            nested_capture: default_nested_hotkey(),
            board_toggle: default_board_hotkey(),
            gif_stop:gif_stop_key(),gif_pause:gif_pause_key(),board_trace:trace_key(),
        }
    }
}

/// Stored multi-model preset profile (API key protected via Windows DPAPI)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelProfile {
    pub id: String,
    pub name: String,
    pub provider_id: String,
    pub api_base_url: String,
    pub api_model: String,
    #[serde(default)]
    pub api_key_encrypted: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelProfileDto {
    pub id: String,
    pub name: String,
    pub provider_id: String,
    pub api_base_url: String,
    pub api_model: String,
    pub has_api_key: bool,
}

impl ModelProfile {
    pub fn to_dto(&self) -> ModelProfileDto {
        ModelProfileDto {
            id: self.id.clone(),
            name: self.name.clone(),
            provider_id: self.provider_id.clone(),
            api_base_url: self.api_base_url.clone(),
            api_model: self.api_model.clone(),
            has_api_key: !self.api_key_encrypted.is_empty(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub hotkeys: HotkeySettings,
    pub screenshot_dir: String,
    pub glass_tier: String,
    #[serde(default = "default_true")]
    pub adaptive_glass: bool,
    pub color_format: String,
    pub ocr_idle_unload_secs: u64,
    #[serde(default = "default_ocr_tier")]
    pub ocr_tier: String,
    pub target_lang: String,
    #[serde(default = "default_provider_id")]
    pub provider_id: String,
    pub api_base_url: String,
    pub api_model: String,
    #[serde(default)]
    pub api_key_encrypted: String,
    pub proxy_url: String,
    pub autostart: bool,
    // ---- V2.0 Prompt & Multi-Profile ----
    #[serde(default = "default_prompt_template_id")]
    pub prompt_template_id: String,
    #[serde(default)]
    pub custom_prompt: String,
    #[serde(default = "default_true")]
    pub ai_phrase_align: bool,
    #[serde(default)]
    pub active_profile_id: String,
    #[serde(default)]
    pub model_profiles: Vec<ModelProfile>,
    // ---- V2.0 VLM Multimodal Fallback ----
    #[serde(default)]
    pub vlm_enabled: bool,
    #[serde(default = "default_vlm_provider_id")]
    pub vlm_provider_id: String,
    #[serde(default = "default_vlm_base_url")]
    pub vlm_base_url: String,
    #[serde(default = "default_vlm_model")]
    pub vlm_model: String,
    #[serde(default)]
    pub vlm_api_key_encrypted: String,
    #[serde(default = "default_vlm_max_edge_px")]
    pub vlm_max_edge_px: u32,
    // ---- V2.0 History & Privacy Governance ----
    #[serde(default)]
    pub incognito_mode: bool,
    #[serde(default="default_true")] pub paper_pins: bool,
    #[serde(default)] pub clipboard_history_enabled:bool,
    #[serde(default="clip_limit")] pub clipboard_limit:u32,
    #[serde(default="clip_mb")] pub clipboard_mb:u32,
    #[serde(default = "default_history_max_mb")]
    pub history_max_mb: u32,
    #[serde(default = "default_history_retention_days")]
    pub history_retention_days: u32,
    // ---- V2.6 Hotkey Interception & Export Quality ----
    #[serde(default = "default_true")]
    pub strict_hotkey_hook: bool,
    #[serde(default = "default_image_format")]
    pub image_format: String,
    #[serde(default = "default_image_quality")]
    pub image_quality: u8,
    #[serde(default = "default_export_scale_mode")]
    pub export_scale_mode: String,
    #[serde(default)]
    pub text_window_size: Option<(u32, u32)>,
}

impl Default for AppSettings {
    fn default() -> Self {
        let default_dir = UserDirs::new()
            .and_then(|u| u.picture_dir().map(|p| p.join("YeahShot")))
            .unwrap_or_else(|| PathBuf::from("Screenshots"))
            .to_string_lossy()
            .into_owned();

        Self {
            hotkeys: HotkeySettings::default(),
            screenshot_dir: default_dir,
            glass_tier: "L2".to_string(),
            adaptive_glass: true,
            color_format: "HEX".to_string(),
            ocr_idle_unload_secs: 300,
            ocr_tier: default_ocr_tier(),
            target_lang: "auto".to_string(),
            provider_id: default_provider_id(),
            api_base_url: "https://api.deepseek.com/v1".to_string(),
            api_model: "deepseek-chat".to_string(),
            api_key_encrypted: String::new(),
            proxy_url: String::new(),
            autostart: false,
            prompt_template_id: default_prompt_template_id(),
            custom_prompt: String::new(),
            ai_phrase_align: true,
            active_profile_id: String::new(),
            model_profiles: Vec::new(),
            vlm_enabled: false,
            vlm_provider_id: default_vlm_provider_id(),
            vlm_base_url: default_vlm_base_url(),
            vlm_model: default_vlm_model(),
            vlm_api_key_encrypted: String::new(),
            vlm_max_edge_px: default_vlm_max_edge_px(),
            incognito_mode: false,paper_pins:true,clipboard_history_enabled:false,clipboard_limit:clip_limit(),clipboard_mb:clip_mb(),
            history_max_mb: default_history_max_mb(),
            history_retention_days: default_history_retention_days(),
            strict_hotkey_hook: true,
            image_format: default_image_format(),
            image_quality: default_image_quality(),
            export_scale_mode: default_export_scale_mode(),
            text_window_size: None,
        }
    }
}

/// Frontend-safe DTO (never leaks raw encrypted bytes or plaintext API keys)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDto {
    pub hotkeys: HotkeySettings,
    pub screenshot_dir: String,
    pub glass_tier: String,
    pub adaptive_glass: bool,
    pub color_format: String,
    pub ocr_idle_unload_secs: u64,
    pub ocr_tier: String,
    pub target_lang: String,
    pub provider_id: String,
    pub api_base_url: String,
    pub api_model: String,
    pub has_api_key: bool,
    pub proxy_url: String,
    pub autostart: bool,
    pub prompt_template_id: String,
    pub custom_prompt: String,
    pub ai_phrase_align: bool,
    pub active_profile_id: String,
    pub model_profiles: Vec<ModelProfileDto>,
    pub vlm_enabled: bool,
    pub vlm_provider_id: String,
    pub vlm_base_url: String,
    pub vlm_model: String,
    pub has_vlm_api_key: bool,
    pub vlm_max_edge_px: u32,
    pub incognito_mode: bool,
    #[serde(default="default_true")] pub paper_pins: bool,
    #[serde(default)] pub clipboard_history_enabled:bool,
    #[serde(default="clip_limit")] pub clipboard_limit:u32,
    #[serde(default="clip_mb")] pub clipboard_mb:u32,
    pub history_max_mb: u32,
    pub history_retention_days: u32,
    pub strict_hotkey_hook: bool,
    pub image_format: String,
    pub image_quality: u8,
    pub export_scale_mode: String,
    pub is_portable: bool,
    pub app_version: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettingsPayload {
    pub hotkeys: HotkeySettings,
    pub screenshot_dir: String,
    pub glass_tier: String,
    #[serde(default = "default_true")]
    pub adaptive_glass: bool,
    pub color_format: String,
    pub ocr_idle_unload_secs: u64,
    #[serde(default = "default_ocr_tier")]
    pub ocr_tier: String,
    pub target_lang: String,
    pub provider_id: String,
    pub api_base_url: String,
    pub api_model: String,
    pub api_key_plain: Option<String>,
    pub clear_api_key: Option<bool>,
    pub proxy_url: String,
    pub autostart: bool,
    #[serde(default = "default_prompt_template_id")]
    pub prompt_template_id: String,
    #[serde(default)]
    pub custom_prompt: String,
    #[serde(default = "default_true")]
    pub ai_phrase_align: bool,
    #[serde(default)]
    pub vlm_enabled: bool,
    #[serde(default = "default_vlm_provider_id")]
    pub vlm_provider_id: String,
    #[serde(default = "default_vlm_base_url")]
    pub vlm_base_url: String,
    #[serde(default = "default_vlm_model")]
    pub vlm_model: String,
    pub vlm_api_key_plain: Option<String>,
    pub clear_vlm_api_key: Option<bool>,
    #[serde(default = "default_vlm_max_edge_px")]
    pub vlm_max_edge_px: u32,
    #[serde(default)]
    pub incognito_mode: bool,
    #[serde(default="default_true")] pub paper_pins: bool,
    #[serde(default)] pub clipboard_history_enabled:bool,
    #[serde(default="clip_limit")] pub clipboard_limit:u32,
    #[serde(default="clip_mb")] pub clipboard_mb:u32,
    #[serde(default = "default_history_max_mb")]
    pub history_max_mb: u32,
    #[serde(default = "default_history_retention_days")]
    pub history_retention_days: u32,
    #[serde(default = "default_true")]
    pub strict_hotkey_hook: bool,
    #[serde(default = "default_image_format")]
    pub image_format: String,
    #[serde(default = "default_image_quality")]
    pub image_quality: u8,
    #[serde(default = "default_export_scale_mode")]
    pub export_scale_mode: String,
    #[serde(default)]
    pub text_window_size: Option<(u32, u32)>,
}

impl AppSettings {
    pub fn to_dto(&self) -> SettingsDto {
        SettingsDto {
            hotkeys: self.hotkeys.clone(),
            screenshot_dir: self.screenshot_dir.clone(),
            glass_tier: self.glass_tier.clone(),
            adaptive_glass: self.adaptive_glass,
            color_format: self.color_format.clone(),
            ocr_idle_unload_secs: self.ocr_idle_unload_secs,
            ocr_tier: self.ocr_tier.clone(),
            target_lang: self.target_lang.clone(),
            provider_id: self.provider_id.clone(),
            api_base_url: self.api_base_url.clone(),
            api_model: self.api_model.clone(),
            has_api_key: !self.api_key_encrypted.is_empty(),
            proxy_url: self.proxy_url.clone(),
            autostart: self.autostart,
            prompt_template_id: self.prompt_template_id.clone(),
            custom_prompt: self.custom_prompt.clone(),
            ai_phrase_align: self.ai_phrase_align,
            active_profile_id: self.active_profile_id.clone(),
            model_profiles: self.model_profiles.iter().map(|p| p.to_dto()).collect(),
            vlm_enabled: self.vlm_enabled,
            vlm_provider_id: self.vlm_provider_id.clone(),
            vlm_base_url: self.vlm_base_url.clone(),
            vlm_model: self.vlm_model.clone(),
            has_vlm_api_key: !self.vlm_api_key_encrypted.is_empty(),
            vlm_max_edge_px: self.vlm_max_edge_px,
            incognito_mode: self.incognito_mode,paper_pins:self.paper_pins,clipboard_history_enabled:self.clipboard_history_enabled,clipboard_limit:self.clipboard_limit,clipboard_mb:self.clipboard_mb,
            history_max_mb: self.history_max_mb,
            history_retention_days: self.history_retention_days,
            strict_hotkey_hook: self.strict_hotkey_hook,
            image_format: self.image_format.clone(),
            image_quality: self.image_quality,
            export_scale_mode: self.export_scale_mode.clone(),
            is_portable: is_portable_mode(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    pub fn apply_update(&mut self, payload: UpdateSettingsPayload) -> Result<(), String> {
        self.hotkeys = payload.hotkeys;
        self.screenshot_dir = payload.screenshot_dir;
        self.glass_tier = payload.glass_tier;
        self.adaptive_glass = payload.adaptive_glass;
        self.color_format = payload.color_format;
        self.ocr_idle_unload_secs = payload.ocr_idle_unload_secs;
        self.ocr_tier = payload.ocr_tier;
        self.target_lang = payload.target_lang;
        self.provider_id = payload.provider_id;
        self.api_base_url = payload.api_base_url;
        self.api_model = payload.api_model;
        self.proxy_url = payload.proxy_url;
        self.autostart = payload.autostart;
        self.prompt_template_id = payload.prompt_template_id;
        self.custom_prompt = payload.custom_prompt;
        self.ai_phrase_align = payload.ai_phrase_align;
        self.vlm_enabled = payload.vlm_enabled;
        self.vlm_provider_id = payload.vlm_provider_id;
        self.vlm_base_url = payload.vlm_base_url;
        self.vlm_model = payload.vlm_model;
        self.vlm_max_edge_px = payload.vlm_max_edge_px.clamp(640, 2048);
        self.incognito_mode = payload.incognito_mode;self.paper_pins=payload.paper_pins;
        self.clipboard_history_enabled=payload.clipboard_history_enabled;
        self.clipboard_limit=payload.clipboard_limit.clamp(1,5000);
        self.clipboard_mb=payload.clipboard_mb.clamp(1,4096);
        self.history_max_mb = payload.history_max_mb.clamp(20, 2048);
        self.history_retention_days = payload.history_retention_days.clamp(0, 365);
        self.strict_hotkey_hook = payload.strict_hotkey_hook;
        self.image_format = match payload.image_format.to_ascii_lowercase().as_str() {
            "jpeg" | "jpg" => "jpeg".to_string(),
            "webp" => "webp".to_string(),
            _ => "png".to_string(),
        };
        self.image_quality = payload.image_quality.clamp(60, 100);
        self.export_scale_mode = if payload.export_scale_mode == "logical" {
            "logical".to_string()
        } else {
            "physical".to_string()
        };

        if payload.clear_api_key.unwrap_or(false) {
            self.api_key_encrypted.clear();
        } else if let Some(key) = payload.api_key_plain {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                self.api_key_encrypted = security::encrypt_secret(trimmed)?;
            }
        }

        if payload.clear_vlm_api_key.unwrap_or(false) {
            self.vlm_api_key_encrypted.clear();
        } else if let Some(key) = payload.vlm_api_key_plain {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                self.vlm_api_key_encrypted = security::encrypt_secret(trimmed)?;
            }
        }

        // Sync active profile if user edited the active config
        if !self.active_profile_id.is_empty() {
            if let Some(prof) = self
                .model_profiles
                .iter_mut()
                .find(|p| p.id == self.active_profile_id)
            {
                prof.provider_id = self.provider_id.clone();
                prof.api_base_url = self.api_base_url.clone();
                prof.api_model = self.api_model.clone();
                prof.api_key_encrypted = self.api_key_encrypted.clone();
            }
        }

        Ok(())
    }

    pub fn decrypted_api_key(&self) -> Result<String, String> {
        security::decrypt_secret(&self.api_key_encrypted)
    }

    pub fn decrypted_vlm_api_key(&self) -> Result<String, String> {
        if !self.vlm_api_key_encrypted.is_empty() {
            security::decrypt_secret(&self.vlm_api_key_encrypted)
        } else {
            // Convenience: if VLM shares the same provider/base_url as main model and user didn't enter a separate VLM key, reuse main key
            if self.vlm_base_url.trim() == self.api_base_url.trim() {
                self.decrypted_api_key()
            } else {
                Ok(String::new())
            }
        }
    }
}

/// Returns true when running in portable mode (a `portable.flag` or `portable.txt` sits next to the executable).
pub fn is_portable_mode() -> bool {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("portable.flag").is_file() || dir.join("portable.txt").is_file();
        }
    }
    false
}

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if ty.is_file() && !to.exists() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// One-time non-destructive migration of settings, history, and recordings from legacy PrismShot directory.
fn migrate_legacy_prismshot_dir(old_dir: &std::path::Path, new_dir: &std::path::Path) -> bool {
    if !old_dir.is_dir() || old_dir == new_dir {
        return false;
    }
    let has_new_data = new_dir.join("settings.json").exists()
        || new_dir.join("history").join("index.json").exists();
    if has_new_data {
        return false;
    }
    let has_old_data = old_dir.join("settings.json").exists()
        || old_dir.join("settings.json.bak").exists()
        || old_dir.join("history").is_dir();
    if !has_old_data {
        return false;
    }

    let _ = fs::create_dir_all(new_dir);
    for file_name in ["settings.json", "settings.json.bak"] {
        let src = old_dir.join(file_name);
        let dst = new_dir.join(file_name);
        if src.is_file() && !dst.exists() {
            let _ = fs::copy(&src, &dst);
        }
    }
    for sub_dir in ["history", "stitch_recordings"] {
        let src = old_dir.join(sub_dir);
        let dst = new_dir.join(sub_dir);
        if src.is_dir() {
            let _ = copy_dir_recursive(&src, &dst);
        }
    }
    true
}

/// Root directory for settings, history DB, and logs (supports both standard installed mode and portable mode).
pub fn app_data_root() -> PathBuf {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        if is_portable_mode() {
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    let data = dir.join("data");
                    let _ = fs::create_dir_all(&data);
                    return data;
                }
            }
        }
        if let Some(proj) = ProjectDirs::from("com", "yeahshot", "YeahShot") {
            let dir = proj.config_dir().to_path_buf();
            let _ = fs::create_dir_all(&dir);
            if let Some(legacy) = ProjectDirs::from("com", "prismshot", "PrismShot") {
                let _ = migrate_legacy_prismshot_dir(legacy.config_dir(), &dir);
            }
            dir
        } else {
            PathBuf::from("data")
        }
    })
    .clone()
}

pub fn config_path() -> PathBuf {
    app_data_root().join("settings.json")
}

fn backup_path(path: &std::path::Path) -> PathBuf {
    path.with_extension("json.bak")
}

fn load_json<T: serde::de::DeserializeOwned + Default>(path: &std::path::Path) -> T {
    for candidate in [path.to_path_buf(), backup_path(path)] {
        match fs::read(&candidate) {
            Ok(data) => match serde_json::from_slice(&data) {
                Ok(value) => return value,
                Err(err) => crate::diagnostics::append_log("ERROR", &format!(
                    "Invalid JSON in {:?} at line {}", candidate.file_name(), err.line()
                )),
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => crate::diagnostics::append_log("ERROR", &format!("Cannot read settings or history: {err}")),
        }
    }
    T::default()
}

// Callers serialize writes under the corresponding settings or history lock.
fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_added_extension("tmp");
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn save_json<T: Serialize + serde::de::DeserializeOwned>(
    path: &std::path::Path,
    value: &T,
) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    let backup = backup_path(path);
    let valid_backup = || fs::read(&backup).ok()
        .is_some_and(|data| serde_json::from_slice::<T>(&data).is_ok());
    match fs::read(path) {
        Ok(old) if serde_json::from_slice::<T>(&old).is_ok() => {
            if old == bytes {
                return Ok(());
            }
            atomic_write(&backup, &old).map_err(|e| format!("备份失败: {e}"))?;
        }
        Ok(_) if !valid_backup() => return Err("原文件损坏且没有有效备份，已阻止覆盖".into()),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if backup.try_exists().map_err(|e| e.to_string())? && !valid_backup() {
                return Err("备份损坏，已阻止覆盖".into());
            }
        }
        Err(e) => return Err(e.to_string()),
    }
    atomic_write(path, &bytes).map_err(|e| format!("写入失败: {e}"))
}

pub fn load_settings() -> AppSettings {
    let mut s: AppSettings = load_json(&config_path());
    // Non-destructive API key & profile recovery from legacy PrismShot config if YeahShot has none yet
    if s.api_key_encrypted.is_empty() && s.model_profiles.is_empty() {
        if let Some(legacy) = ProjectDirs::from("com", "prismshot", "PrismShot") {
            let old_cfg = legacy.config_dir().join("settings.json");
            if old_cfg.is_file() {
                let old: AppSettings = load_json(&old_cfg);
                if !old.api_key_encrypted.is_empty() || !old.model_profiles.is_empty() {
                    if !old.api_key_encrypted.is_empty() {
                        s.provider_id = old.provider_id;
                        s.api_base_url = old.api_base_url;
                        s.api_model = old.api_model;
                        s.api_key_encrypted = old.api_key_encrypted;
                    }
                    if !old.model_profiles.is_empty() {
                        s.model_profiles = old.model_profiles;
                        s.active_profile_id = old.active_profile_id;
                    }
                    let _ = save_settings(&s);
                }
            }
        }
    }
    s
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    save_json(&config_path(), settings)
}

#[test]
fn corrupt_json_never_overwrites_the_last_valid_copy() {
    let dir = std::env::temp_dir().join(format!("yeahshot-json-{}", std::process::id()));
    let path = dir.join("sample.json");
    fs::create_dir_all(&dir).unwrap();
    fs::write(&path, b"{").unwrap();
    assert!(save_json(&path, &1u32).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"{");
    fs::write(&path, b"1").unwrap();
    save_json(&path, &2u32).unwrap();
    fs::write(&path, b"{").unwrap();
    assert_eq!(load_json::<u32>(&path), 1);
    save_json(&path, &3u32).unwrap();
    assert_eq!(load_json::<u32>(&path), 3);
    fs::remove_file(&path).unwrap();
    fs::remove_file(backup_path(&path)).unwrap();
    fs::remove_dir(&dir).unwrap();
}

#[test]
fn migrates_legacy_prismshot_data_non_destructively() {
    let base = std::env::temp_dir().join(format!("yeahshot-migrate-{}", std::process::id()));
    let old_dir = base.join("old");
    let new_dir = base.join("new");
    let _ = fs::remove_dir_all(&base);

    fs::create_dir_all(old_dir.join("history").join("thumbs")).unwrap();
    fs::write(old_dir.join("settings.json"), b"{\"targetLang\":\"en\"}").unwrap();
    fs::write(old_dir.join("history").join("index.json"), b"[]").unwrap();
    fs::write(old_dir.join("history").join("thumbs").join("a.jpg"), b"jpg").unwrap();

    assert!(migrate_legacy_prismshot_dir(&old_dir, &new_dir));
    assert_eq!(fs::read(new_dir.join("settings.json")).unwrap(), b"{\"targetLang\":\"en\"}");
    assert_eq!(fs::read(new_dir.join("history").join("thumbs").join("a.jpg")).unwrap(), b"jpg");
    // Second run must be a no-op and legacy files stay intact
    assert!(!migrate_legacy_prismshot_dir(&old_dir, &new_dir));
    assert!(old_dir.join("settings.json").is_file());

    let _ = fs::remove_dir_all(&base);
}

fn clip_key()->String{"Alt+Shift+V".into()}
fn clip_limit()->u32{200}
fn clip_mb()->u32{150}
