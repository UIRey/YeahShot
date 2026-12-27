use super::PlatformError;
use std::path::Path;
use tauri::WebviewWindow;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::{
    ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
    Threading::GetCurrentProcess,
};
use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOWNOACTIVATE};

pub fn hide_window_immediate(win: &WebviewWindow) -> bool {
    if let Ok(hwnd) = win.hwnd() {
        unsafe {
            let _ = ShowWindow(HWND(hwnd.0), SW_HIDE);
        }
        return true;
    }
    false
}

pub fn show_window_no_activate(win: &WebviewWindow) -> bool {
    if let Ok(hwnd) = win.hwnd() {
        unsafe {
            let _ = ShowWindow(HWND(hwnd.0), SW_SHOWNOACTIVATE);
        }
        return true;
    }
    false
}

pub fn current_process_working_set_mib() -> Option<u64> {
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let bytes = std::mem::size_of_val(&counters) as u32;
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, bytes) };
    if ok.as_bool() {
        Some((counters.WorkingSetSize / 1_048_576) as u64)
    } else {
        None
    }
}

pub fn open_directory(dir: &Path) -> Result<(), PlatformError> {
    std::process::Command::new("explorer.exe")
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| PlatformError::Runtime(format!("无法打开目录: {e}")))
}
