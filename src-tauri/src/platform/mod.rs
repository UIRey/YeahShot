//! Platform abstraction layer (M0).
//!
//! Isolates OS-specific window visibility, process diagnostics, file-system linking,
//! and directory opening for the Stage 1 call chains so shared business modules stay
//! free of direct Win32 imports.

pub mod coords;

#[cfg(windows)]
mod windows;

use std::fmt;
use std::fs;
use std::path::Path;
use tauri::WebviewWindow;

/// Structured platform error distinguishing capability gaps, missing permissions,
/// user cancellations, and runtime failures (Section 5.2.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformError {
    Unsupported(String),
    PermissionDenied(String),
    Cancelled,
    Runtime(String),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(msg) => write!(f, "当前平台暂不支持：{msg}"),
            Self::PermissionDenied(msg) => write!(f, "缺少系统权限：{msg}"),
            Self::Cancelled => write!(f, "操作已取消"),
            Self::Runtime(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for PlatformError {}

/// Links `src` to `dst` using a filesystem hard link (zero extra disk blocks on NTFS/APFS,
/// OS-managed reference count so deleting the source never breaks the copy), falling back
/// to a full byte copy across volumes or filesystems that forbid hard links.
pub fn link_or_copy_file(src: &Path, dst: &Path) -> Result<(), PlatformError> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| PlatformError::Runtime(format!("创建目标目录失败: {e}")))?;
    }
    if dst.exists() {
        let _ = fs::remove_file(dst);
    }
    if fs::hard_link(src, dst).is_ok() {
        return Ok(());
    }
    fs::copy(src, dst)
        .map(|_| ())
        .map_err(|e| PlatformError::Runtime(format!("复制素材文件失败: {e}")))
}

/// Immediately hides a window without animation delay (used for anti-self-capture).
pub fn hide_window_immediate(win: &WebviewWindow) {
    #[cfg(windows)]
    {
        if windows::hide_window_immediate(win) {
            return;
        }
    }
    let _ = win.hide();
}

/// Shows a window without stealing keyboard focus from the current foreground app or overlay.
pub fn show_window_no_activate(win: &WebviewWindow) {
    #[cfg(windows)]
    {
        if windows::show_window_no_activate(win) {
            return;
        }
    }
    let _ = win.show();
}

/// Returns the current host process working set in MiB for idle/diagnostic telemetry.
pub fn current_process_working_set_mib() -> Option<u64> {
    #[cfg(windows)]
    {
        windows::current_process_working_set_mib()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Opens a local directory in the OS file manager.
pub fn open_directory(dir: &Path) -> Result<(), PlatformError> {
    if !dir.is_dir() {
        return Err(PlatformError::Runtime("目录不存在".to_string()));
    }
    #[cfg(windows)]
    {
        windows::open_directory(dir)
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(dir)
            .spawn()
            .map(|_| ())
            .map_err(|e| PlatformError::Runtime(e.to_string()))
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(dir)
            .spawn()
            .map(|_| ())
            .map_err(|e| PlatformError::Runtime(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_or_copy_keeps_destination_intact_after_source_delete() {
        let dir = std::env::temp_dir().join(format!(
            "ys-platform-link-test-{}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&dir);
        let src = dir.join("src.png");
        let dst = dir.join("dst.png");
        let payload = b"\x89PNG\r\n\x1a\ntest-payload";
        fs::write(&src, payload).unwrap();

        link_or_copy_file(&src, &dst).unwrap();
        // Removing source must never break the board's independent asset copy
        fs::remove_file(&src).unwrap();
        let read_back = fs::read(&dst).unwrap();
        assert_eq!(read_back, payload);

        let _ = fs::remove_dir_all(&dir);
    }
}
