use crate::capture;
use crate::storage::{self, AppSettings};
use chrono::Local;
use parking_lot::Mutex;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024; // 2 MB auto-rotation

static LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub fn logs_dir() -> PathBuf {
    let dir = storage::app_data_root().join("logs");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn log_file_path() -> PathBuf {
    logs_dir().join("yeahshot.log")
}

/// Redacts API keys, bearer tokens, and common secret patterns before writing logs or diagnostics.
pub fn redact_sensitive(input: &str) -> String {
    static SECRETS: OnceLock<regex::Regex> = OnceLock::new();
    let pattern = SECRETS.get_or_init(|| {
        regex::Regex::new(
            r#"(?i)(\bbearer\s+|\b(?:key|api[-_]?key|access_token|token)["']?\s*[:=]\s*["']?)([^\s"'&,;<>]+)|\b(?:sk-|gsk_|aiza)[a-z0-9_.-]{7,}"#,
        ).expect("valid secret redaction expression")
    });
    pattern.replace_all(input, "$1[REDACTED]").into_owned()
}

#[test]
fn redact_headers_and_query_values() {
    let line = r#"Authorization: Bearer private.jwt.value ?key=secret&lang=en "api_key":"private" sk-abcdefghi"#;
    let safe = redact_sensitive(line);
    assert_eq!(safe.matches("[REDACTED]").count(), 4);
    assert!(safe.contains("&lang=en"));
    assert!(!safe.contains("private"));
}

pub fn append_log(level: &str, message: &str) {
    let lock = LOG_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock.lock();
    let path = log_file_path();

    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_LOG_BYTES {
            let rotated = logs_dir().join("yeahshot.prev.log");
            let _ = fs::remove_file(&rotated);
            let _ = fs::rename(&path, &rotated);
        }
    }

    let ts = Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
    let safe_msg = redact_sensitive(message);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "[{ts}] [{level}] {safe_msg}");
    }
}

pub fn export_diagnostic_report(settings: &AppSettings, warnings: &[String]) -> Result<String, String> {
    let ts = Local::now().format("%Y%m%d_%H%M%S");
    let out_dir = logs_dir();
    let report_path = out_dir.join(format!("YeahShot_Diagnostics_{ts}.txt"));

    let monitors = capture::list_monitors().unwrap_or_default();
    let recent_logs = fs::read_to_string(log_file_path())
        .map(|txt| {
            let lines: Vec<&str> = txt.lines().collect();
            let start = lines.len().saturating_sub(250);
            redact_sensitive(&lines[start..].join("\n"))
        })
        .unwrap_or_else(|_| "(暂无运行日志)".to_string());

    let mut report = String::new();
    report.push_str("==============================================\n");
    report.push_str("  YeahShot 脱敏诊断报告 (Diagnostics Bundle)\n");
    report.push_str("==============================================\n");
    report.push_str(&format!("版本: {}\n", env!("CARGO_PKG_VERSION")));
    report.push_str(&format!(
        "生成时间: {}\n",
        Local::now().format("%Y-%m-%d %H:%M:%S")
    ));
    report.push_str(&format!(
        "运行模式: {}\n",
        if storage::is_portable_mode() {
            "绿色便携版 (Portable)"
        } else {
            "标准安装版 (Installed)"
        }
    ));
    report.push_str(&format!("数据目录: {}\n", storage::app_data_root().display()));
    report.push_str(&format!("系统架构: {} / {}\n\n", std::env::consts::OS, std::env::consts::ARCH));

    report.push_str("--- 显示器与 DPI 拓扑 ---\n");
    for m in &monitors {
        report.push_str(&format!(
            "- [{}] {} ({}x{} @ ({}, {}), scale={}x{})\n",
            m.id,
            m.name,
            m.width,
            m.height,
            m.x,
            m.y,
            m.scale_factor,
            if m.is_primary { ", Primary" } else { "" }
        ));
    }

    report.push_str("\n--- 脱敏配置摘要 ---\n");
    report.push_str(&format!("主翻译服务商: {} / {}\n", settings.provider_id, settings.api_model));
    report.push_str(&format!("已配置主 Key: {}\n", !settings.api_key_encrypted.is_empty()));
    report.push_str(&format!("场景 Prompt: {}\n", settings.prompt_template_id));
    report.push_str(&format!(
        "VLM 多模态兜底: {} ({} / {}, max_edge={}px, has_key={})\n",
        settings.vlm_enabled,
        settings.vlm_provider_id,
        settings.vlm_model,
        settings.vlm_max_edge_px,
        !settings.vlm_api_key_encrypted.is_empty()
    ));
    report.push_str(&format!("液态玻璃档位: {} (核显自适应={})\n", settings.glass_tier, settings.adaptive_glass));
    report.push_str(&format!("无痕模式: {}\n", settings.incognito_mode));
    report.push_str(&format!("OCR 空闲卸载: {}s\n", settings.ocr_idle_unload_secs));
    report.push_str(&format!("热键冲突警告: {:?}\n", warnings));

    report.push_str("\n--- 截图核心链路耗时统计 (脱敏) ---\n");
    report.push_str(&capture::perf::format_diagnostic_section());

    report.push_str("\n--- 最近脱敏运行日志 (最多 250 行) ---\n");
    report.push_str(&recent_logs);
    report.push('\n');

    fs::write(&report_path, report).map_err(|e| format!("写入诊断报告失败: {e}"))?;
    Ok(report_path.to_string_lossy().into_owned())
}
