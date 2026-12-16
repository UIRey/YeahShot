use super::*;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::core::w;
use windows::Win32::{
    Foundation::*,
    System::{DataExchange::*, Memory::*},
    UI::WindowsAndMessaging::*,
};
static OWN: AtomicU32 = AtomicU32::new(0);
pub fn mark_own() {
    OWN.store(unsafe { GetClipboardSequenceNumber() }, Ordering::Release)
}
fn enabled(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    let s = state.settings.read();
    s.clipboard_history_enabled && !s.incognito_mode
}
pub fn start(app: AppHandle) {
    std::thread::spawn(move || unsafe {
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            None,
            None,
        ) else {
            return;
        };
        if AddClipboardFormatListener(hwnd).is_err() {
            return;
        }
        let mut msg = MSG::default();
        let mut seq = 0;
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            match msg.message {
                WM_CLIPBOARDUPDATE => {
                    let _ = KillTimer(hwnd, 1);
                    if enabled(&app) {
                        seq = GetClipboardSequenceNumber();
                        SetTimer(hwnd, 1, 120, None);
                    }
                }
                WM_TIMER if msg.wParam.0 == 1 => {
                    let _ = KillTimer(hwnd, 1);
                    if enabled(&app)
                        && seq != OWN.load(Ordering::Acquire)
                        && seq == GetClipboardSequenceNumber()
                    {
                        read(&app, hwnd, seq);
                    }
                }
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
    });
}
unsafe fn inspect() -> Option<bool> {
    for name in [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("Clipboard Viewer Ignore"),
    ] {
        if IsClipboardFormatAvailable(RegisterClipboardFormatW(name)).is_ok() {
            return None;
        }
    }
    let allow = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
    let mut pid = 0;
    if let Ok(owner) = GetClipboardOwner() {
        GetWindowThreadProcessId(owner, Some(&mut pid));
        if pid == std::process::id() {
            return None;
        }
    }
    let text = IsClipboardFormatAvailable(13).is_ok();
    let format = if text {
        13
    } else if IsClipboardFormatAvailable(17).is_ok() {
        17
    } else {
        8
    };
    for fmt in [allow, format] {
        if fmt == allow && IsClipboardFormatAvailable(allow).is_err() {
            continue;
        }
        let h = HGLOBAL(GetClipboardData(fmt).ok()?.0);
        let len = GlobalSize(h);
        if len < 4 || fmt == 13 && len > 524290 {
            return None;
        }
        let ptr = GlobalLock(h) as *const i32;
        if ptr.is_null() {
            return None;
        }
        let valid = if fmt == allow {
            ptr.read_unaligned() != 0
        } else if text {
            true
        } else if len >= 40 && ptr.read_unaligned() >= 40 {
            let pixels = ptr.add(1).read_unaligned().unsigned_abs() as u64
                * ptr.add(2).read_unaligned().unsigned_abs() as u64;
            pixels > 0 && pixels <= 32000000
        } else {
            false
        };
        let _ = GlobalUnlock(h);
        if !valid {
            return None;
        }
    }
    Some(text)
}
unsafe fn read(app: &AppHandle, hwnd: HWND, seq: u32) -> Option<()> {
    OpenClipboard(hwnd).ok()?;
    let ok = inspect();
    let _ = CloseClipboard();
    let text = ok?;
    if GetClipboardSequenceNumber() != seq {
        return None;
    }
    let mut clip = arboard::Clipboard::new().ok()?;
    let (value, img) = if text {
        let s = clip.get_text().ok()?;
        if s.trim().is_empty() || s.len() > 524288 {
            return None;
        }
        (s, None)
    } else {
        let im = clip.get_image().ok()?;
        if im.width.checked_mul(im.height)? > 32000000 {
            return None;
        }
        (
            String::new(),
            Some(image::RgbaImage::from_raw(
                im.width as u32,
                im.height as u32,
                im.bytes.into_owned(),
            )?),
        )
    };
    drop(clip);
    if seq != GetClipboardSequenceNumber() || seq == OWN.load(Ordering::Acquire) {
        return None;
    }
    let state = app.state::<AppState>();
    let s = state.settings.read();
    if s.incognito_mode || !s.clipboard_history_enabled {
        return None;
    }
    store::insert(value, img, s.clipboard_limit, s.clipboard_mb).ok()?;
    drop(s);
    let _ = app.emit("clipboard-entry-updated", ());
    Some(())
}
