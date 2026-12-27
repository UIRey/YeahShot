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
struct ClipCandidate {
    text_ok: bool,
    image_ok: bool,
    hdrop_image: Option<std::path::PathBuf>,
}

fn is_supported_clipboard_image_file(path: &std::path::Path) -> bool {
    let ext_ok = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
            )
        })
        .unwrap_or(false);
    if !ext_ok {
        return false;
    }
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() > 0 && m.len() <= 40 * 1024 * 1024)
        .unwrap_or(false)
}

unsafe fn inspect() -> Option<ClipCandidate> {
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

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
    if IsClipboardFormatAvailable(allow).is_ok() {
        let h = HGLOBAL(GetClipboardData(allow).ok()?.0);
        let len = GlobalSize(h);
        if len < 4 {
            return None;
        }
        let ptr = GlobalLock(h) as *const i32;
        if ptr.is_null() {
            return None;
        }
        let allowed = ptr.read_unaligned() != 0;
        let _ = GlobalUnlock(h);
        if !allowed {
            return None;
        }
    }

    // 1) Check CF_UNICODETEXT (13): require at least one non-whitespace character so rich copies
    //    from Office / Feishu / browsers (which carry blank placeholder text alongside a bitmap)
    //    fall through cleanly to CF_DIBV5 / CF_DIB instead of discarding the image.
    let mut text_ok = false;
    if IsClipboardFormatAvailable(13).is_ok() {
        if let Ok(raw) = GetClipboardData(13) {
            let h = HGLOBAL(raw.0);
            let len = GlobalSize(h);
            if (4..=524290).contains(&len) {
                let ptr = GlobalLock(h) as *const u16;
                if !ptr.is_null() {
                    let units = len / 2;
                    let slice = std::slice::from_raw_parts(ptr, units);
                    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                    text_ok = char::decode_utf16(slice[..end].iter().copied())
                        .flatten()
                        .any(|c| {
                            !c.is_whitespace()
                                && !matches!(
                                    c,
                                    '\u{FFFC}'
                                        | '\u{FEFF}'
                                        | '\u{200B}'
                                        | '\u{200C}'
                                        | '\u{200D}'
                                        | '\u{2060}'
                                )
                        });
                    let _ = GlobalUnlock(h);
                }
            }
        }
    }

    // 2) Check bitmap formats (CF_DIBV5 = 17, CF_DIB = 8) independently so even if text extraction
    //    later rejects blank/oversized text, we can still fall back cleanly to the bitmap image.
    let mut image_ok = false;
    {
        let dib_fmt = if IsClipboardFormatAvailable(17).is_ok() {
            Some(17)
        } else if IsClipboardFormatAvailable(8).is_ok() {
            Some(8)
        } else {
            None
        };
        if let Some(fmt) = dib_fmt {
            if let Ok(raw) = GetClipboardData(fmt) {
                let h = HGLOBAL(raw.0);
                let len = GlobalSize(h);
                if len >= 40 {
                    let ptr = GlobalLock(h) as *const i32;
                    if !ptr.is_null() {
                        if ptr.read_unaligned() >= 40 {
                            let pixels = ptr.add(1).read_unaligned().unsigned_abs() as u64
                                * ptr.add(2).read_unaligned().unsigned_abs() as u64;
                            image_ok = pixels > 0 && pixels <= 32_000_000;
                        }
                        let _ = GlobalUnlock(h);
                    }
                }
            }
        }
    }

    // 3) Fallback: single image/GIF file copied from Explorer via CF_HDROP (15).
    let mut hdrop_image = None;
    if !text_ok && !image_ok && IsClipboardFormatAvailable(15).is_ok() {
        if let Ok(raw) = GetClipboardData(15) {
            let hdrop = HDROP(raw.0 as *mut core::ffi::c_void);
            if DragQueryFileW(hdrop, 0xFFFF_FFFF, None) == 1 {
                let n = DragQueryFileW(hdrop, 0, None);
                if n > 0 && n < 2048 {
                    let mut buf = vec![0u16; (n as usize) + 1];
                    let copied = DragQueryFileW(hdrop, 0, Some(&mut buf));
                    if copied > 0 {
                        let path = std::path::PathBuf::from(String::from_utf16_lossy(
                            &buf[..copied as usize],
                        ));
                        if is_supported_clipboard_image_file(&path) {
                            hdrop_image = Some(path);
                        }
                    }
                }
            }
        }
    }

    if text_ok || image_ok || hdrop_image.is_some() {
        Some(ClipCandidate {
            text_ok,
            image_ok,
            hdrop_image,
        })
    } else {
        None
    }
}
unsafe fn read(app: &AppHandle, hwnd: HWND, seq: u32) -> Option<()> {
    OpenClipboard(hwnd).ok()?;
    let candidate = inspect();
    let _ = CloseClipboard();
    let cand = candidate?;
    if GetClipboardSequenceNumber() != seq {
        return None;
    }
    let (value, img) = {
        let mut text_res: Option<(String, Option<image::RgbaImage>)> = None;
        if cand.text_ok {
            if let Ok(mut clip) = arboard::Clipboard::new() {
                if let Ok(s) = clip.get_text() {
                    if !s.trim().is_empty() && s.len() <= 524288 {
                        text_res = Some((s, None));
                    }
                }
            }
        }
        if let Some(pair) = text_res {
            pair
        } else if cand.image_ok {
            let mut clip = arboard::Clipboard::new().ok()?;
            let im = clip.get_image().ok()?;
            if im.width.checked_mul(im.height)? > 32_000_000 {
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
        } else if let Some(path) = cand.hdrop_image {
            let rgba = image::open(&path).ok()?.to_rgba8();
            if (rgba.width() as u64).checked_mul(rgba.height() as u64)? > 32_000_000 {
                return None;
            }
            (String::new(), Some(rgba))
        } else {
            return None;
        }
    };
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
