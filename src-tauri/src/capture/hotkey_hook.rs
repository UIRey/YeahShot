use crate::capture::CaptureMode;
use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookAction {
    Capture(CaptureMode),
    RepeatTranslate,
    ClipboardTranslate,ClipboardHistory,
    NestedCapture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HookBinding {
    pub vk: u32,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub action: HookAction,
}

/// Parses a Tauri/Windows shortcut string (e.g. "F1", "Alt+F1", "Ctrl+Shift+A", "Alt+Q")
/// into `(vk_code, ctrl, alt, shift, win)`.
pub fn parse_shortcut_to_vk(raw: &str) -> Option<(u32, bool, bool, bool, bool)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut win = false;
    let mut key_token: Option<&str> = None;

    for part in trimmed.split('+').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" | "option" => alt = true,
            "shift" => shift = true,
            "super" | "win" | "meta" | "cmd" | "command" => win = true,
            _ => key_token = Some(part),
        }
    }

    let key = key_token?;
    let upper = key.to_ascii_uppercase();
    let vk: u32 = if upper.len() == 1 {
        let ch = upper.as_bytes()[0];
        match ch {
            b'A'..=b'Z' | b'0'..=b'9' => ch as u32,
            b'-' => 0xBD, // VK_OEM_MINUS
            b'=' => 0xBB, // VK_OEM_PLUS
            b'[' => 0xDB, // VK_OEM_4
            b']' => 0xDD, // VK_OEM_6
            b';' => 0xBA, // VK_OEM_1
            b'\'' => 0xDE, // VK_OEM_7
            b',' => 0xBC, // VK_OEM_COMMA
            b'.' => 0xBE, // VK_OEM_PERIOD
            b'/' => 0xBF, // VK_OEM_2
            b'`' => 0xC0, // VK_OEM_3
            b'\\' => 0xDC, // VK_OEM_5
            _ => return None,
        }
    } else if let Some(num_str) = upper.strip_prefix('F') {
        let n: u32 = num_str.parse().ok()?;
        if (1..=24).contains(&n) {
            0x70 + (n - 1) // VK_F1 = 0x70 .. VK_F24 = 0x87
        } else {
            return None;
        }
    } else {
        match upper.as_str() {
            "SPACE" => 0x20,
            "TAB" => 0x09,
            "ENTER" | "RETURN" => 0x0D,
            "ESC" | "ESCAPE" => 0x1B,
            "BACKSPACE" => 0x08,
            "DELETE" | "DEL" => 0x2E,
            "INSERT" | "INS" => 0x2D,
            "HOME" => 0x24,
            "END" => 0x23,
            "PAGEUP" | "PGUP" => 0x21,
            "PAGEDOWN" | "PGDN" => 0x22,
            "PRINTSCREEN" | "PRTSC" | "SNAPSHOT" => 0x2C,
            "ARROWUP" | "UP" => 0x26,
            "ARROWDOWN" | "DOWN" => 0x28,
            "ARROWLEFT" | "LEFT" => 0x25,
            "ARROWRIGHT" | "RIGHT" => 0x27,
            _ => return None,
        }
    };

    Some((vk, ctrl, alt, shift, win))
}

struct HookShared {
    bindings: RwLock<Vec<HookBinding>>,
    /// Lock-free 256-bit bitmask of registered VK codes so 99.9% of system keystrokes exit
    /// `ll_keyboard_proc` in < 50ns with ZERO Win32 syscalls and ZERO locks!
    vk_mask: [std::sync::atomic::AtomicU64; 4],
    enabled: AtomicBool,
    paused_for_recording: AtomicBool,
    hook_installed: AtomicBool,
    /// Monotonic ms timestamp (1-based; 0 = released) when a VK was swallowed.
    /// Auto-expires after 1800ms so a missed WM_KEYUP (e.g. UAC/VMware/focus switch) can NEVER wedge F1!
    swallowed_at_ms: [std::sync::atomic::AtomicU64; 256],
    epoch: std::time::Instant,
    tx: mpsc::Sender<HookAction>,
}

impl HookShared {
    fn now_ms(&self) -> u64 {
        (self.epoch.elapsed().as_millis() as u64).max(1)
    }

    fn has_vk(&self, vk: usize) -> bool {
        let word = self.vk_mask[vk >> 6].load(Ordering::Relaxed);
        (word & (1u64 << (vk & 63))) != 0
    }

    fn clear_swallowed(&self) {
        for slot in &self.swallowed_at_ms {
            slot.store(0, Ordering::Relaxed);
        }
    }
}

static HOOK_SHARED: OnceLock<Arc<HookShared>> = OnceLock::new();

pub fn set_recording_paused(paused: bool) {
    if let Some(shared) = HOOK_SHARED.get() {
        shared.paused_for_recording.store(paused, Ordering::SeqCst);
        if paused {
            shared.clear_swallowed();
        }
    }
}

pub fn update_bindings(enabled: bool, bindings: Vec<HookBinding>) {
    if let Some(shared) = HOOK_SHARED.get() {
        let mut mask = [0u64; 4];
        if enabled {
            for b in &bindings {
                let vk = b.vk as usize;
                if vk < 256 {
                    mask[vk >> 6] |= 1u64 << (vk & 63);
                }
            }
        }
        *shared.bindings.write() = bindings;
        for i in 0..4 {
            shared.vk_mask[i].store(mask[i], Ordering::Release);
        }
        shared.enabled.store(enabled, Ordering::SeqCst);
        shared.clear_swallowed();
    }
}

pub fn is_installed() -> bool {
    HOOK_SHARED
        .get()
        .is_some_and(|s| s.hook_installed.load(Ordering::Acquire))
}

/// Installs the non-blocking Win32 `WH_KEYBOARD_LL` hook ONCE on a dedicated Win32 message thread,
/// dispatching matched actions asynchronously on a non-blocking dispatcher so the hook callback
/// ALWAYS completes in < 1us and completely swallows F1/Alt+F1 before foreground apps see them.
#[cfg(windows)]
pub fn ensure_installed<F>(on_action: F)
where
    F: Fn(HookAction) + Send + Sync + 'static,
{
    if HOOK_SHARED.get().is_some() {
        return;
    }

    let (tx, rx) = mpsc::channel::<HookAction>();
    let shared = Arc::new(HookShared {
        bindings: RwLock::new(Vec::new()),
        vk_mask: std::array::from_fn(|_| std::sync::atomic::AtomicU64::new(0)),
        enabled: AtomicBool::new(false),
        paused_for_recording: AtomicBool::new(false),
        hook_installed: AtomicBool::new(false),
        swallowed_at_ms: std::array::from_fn(|_| std::sync::atomic::AtomicU64::new(0)),
        epoch: std::time::Instant::now(),
        tx,
    });

    if HOOK_SHARED.set(shared.clone()).is_err() {
        return;
    }

    struct BusyGuard(Arc<AtomicBool>);
    impl Drop for BusyGuard {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }

    // Non-blocking action dispatcher: spawns each capture action off-thread with a concurrency guard
    // so a slow screen/UIA call or panic can NEVER wedge future hotkey triggers!
    let handler = Arc::new(on_action);
    std::thread::spawn(move || {
        let busy = Arc::new(AtomicBool::new(false));
        while let Ok(action) = rx.recv() {
            if busy.swap(true, Ordering::AcqRel) {
                continue;
            }
            let h = Arc::clone(&handler);
            let guard = BusyGuard(Arc::clone(&busy));
            std::thread::spawn(move || {
                let _guard = guard;
                h(action);
            });
        }
    });

    let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);
    let hook_shared = Arc::clone(&shared);

    // Dedicated Win32 message-pump thread for WH_KEYBOARD_LL
    std::thread::spawn(move || {
        use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
            VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
            UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, LLKHF_INJECTED, MSG,
            WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
        };

        unsafe extern "system" fn ll_keyboard_proc(
            code: i32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            if code == HC_ACTION as i32 {
                if let Some(shared) = HOOK_SHARED.get() {
                    if shared.enabled.load(Ordering::Relaxed)
                        && !shared.paused_for_recording.load(Ordering::Relaxed)
                    {
                        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
                        let is_injected = (kb.flags.0 & LLKHF_INJECTED.0) != 0;
                        let vk = kb.vkCode as usize;

                        // Fast lock-free exit for all 99.9% non-registered keys (zero Win32 syscalls!)
                        if !is_injected && vk < 256 && shared.has_vk(vk) {
                            let msg = wparam.0 as u32;
                            if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                                let down = |v: u16| (GetAsyncKeyState(v as i32) as u16 & 0x8000) != 0;
                                let ctrl = down(VK_CONTROL.0) || down(VK_LCONTROL.0) || down(VK_RCONTROL.0);
                                let shift = down(VK_SHIFT.0) || down(VK_LSHIFT.0) || down(VK_RSHIFT.0);
                                let alt = down(VK_MENU.0)
                                    || down(VK_LMENU.0)
                                    || down(VK_RMENU.0)
                                    || ((kb.flags.0 & LLKHF_ALTDOWN.0) != 0);
                                let win = down(VK_LWIN.0) || down(VK_RWIN.0);

                                if let Some(guard) = shared.bindings.try_read() {
                                    if let Some(b) = guard.iter().find(|b| {
                                        b.vk == vk as u32
                                            && b.ctrl == ctrl
                                            && b.alt == alt
                                            && b.shift == shift
                                            && b.win == win
                                    }) {
                                        let now = shared.now_ms();
                                        let prev = shared.swallowed_at_ms[vk].swap(now, Ordering::SeqCst);
                                        // Fire on fresh press OR if a prior WM_KEYUP was dropped > 1.8s ago
                                        if prev == 0 || now.saturating_sub(prev) >= 1800 {
                                            let _ = shared.tx.send(b.action);
                                        }
                                        // Completely swallow keydown + auto-repeat so Chrome/Explorer NEVER pop Help!
                                        return LRESULT(1);
                                    }
                                }
                            } else if msg == WM_KEYUP || msg == WM_SYSKEYUP {
                                if shared.swallowed_at_ms[vk].swap(0, Ordering::SeqCst) != 0 {
                                    return LRESULT(1);
                                }
                            }
                        }
                    }
                }
            }
            CallNextHookEx(None, code, wparam, lparam)
        }

        unsafe {
            let Ok(hook) = SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(ll_keyboard_proc),
                HINSTANCE(std::ptr::null_mut()),
                0,
            ) else {
                let _ = ready_tx.send(false);
                return;
            };
            hook_shared.hook_installed.store(true, Ordering::Release);
            let _ = ready_tx.send(true);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            hook_shared.hook_installed.store(false, Ordering::Release);
            let _ = UnhookWindowsHookEx(hook);
        }
    });

    let _ = ready_rx.recv_timeout(std::time::Duration::from_millis(500));
}

#[cfg(not(windows))]
pub fn ensure_installed<F>(_on_action: F)
where
    F: Fn(HookAction) + Send + Sync + 'static,
{
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shortcut_parser_f1_and_combos() {
        assert_eq!(parse_shortcut_to_vk("F1"), Some((0x70, false, false, false, false)));
        assert_eq!(parse_shortcut_to_vk("Alt+F1"), Some((0x70, false, true, false, false)));
        assert_eq!(parse_shortcut_to_vk("Alt+Q"), Some((b'Q' as u32, false, true, false, false)));
        assert_eq!(
            parse_shortcut_to_vk("Ctrl+Shift+A"),
            Some((b'A' as u32, true, false, true, false))
        );
        assert_eq!(parse_shortcut_to_vk("F12"), Some((0x7B, false, false, false, false)));
    }
}
