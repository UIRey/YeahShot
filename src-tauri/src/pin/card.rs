//! Optional native color pin. All HWND operations stay on the UI thread.
//! Real BUTTON controls keep names, focus and keyboard activation available.
use super::{
    paint::{fill, px, text},
    ColorPinInfo,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::OnceLock,
};
use windows::{
    core::{w, Error, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};

const CLASS: PCWSTR = w!("YeahShot.ColorCard.v1");
const LABELS: [&str; 4] = ["HEX", "RGB", "HSL", "OKLCH"];
const CLOSE: i32 = 5;
const FEEDBACK: usize = 1;

struct Card {
    values: [String; 4],
    contrast: String,
    bg: COLORREF,
    fg: COLORREF,
    opacity: Cell<i32>,
    tip: Cell<Option<usize>>,
    copy: fn(String) -> bool,
}

// Clone before entering Win32 or clipboard code. Both can dispatch nested messages.
thread_local! {
    static CARDS: RefCell<HashMap<usize, Rc<Card>>> = RefCell::new(HashMap::new());
}
fn color(s: &str) -> Option<COLORREF> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(hex, 16).ok()?;
    Some(COLORREF(rgb.swap_bytes() >> 8))
}

fn layout(width: i32, height: i32, dpi: u32) -> [RECT; 6] {
    let pad = px(10, dpi);
    let gap = px(4, dpi);
    let right = width - pad;
    let top = pad;
    let head = px(26, dpi);
    let rows_top = top + head + gap;
    let footer = height - pad - px(17, dpi);
    let row = |i| rows_top + (footer - rows_top) * i / 3;
    let value = |i| RECT {
        left: pad,
        top: row(i),
        right,
        bottom: row(i + 1) - gap,
    };
    [
        RECT {
            left: pad,
            top,
            // Leave the middle of the header free for dragging.
            right: (pad + px(96, dpi)).min(right - head - gap),
            bottom: top + head,
        },
        value(0),
        value(1),
        value(2),
        RECT {
            left: right - head,
            top,
            right,
            bottom: top + head,
        },
        RECT {
            left: pad,
            top: footer,
            right,
            bottom: height - pad,
        },
    ]
}

unsafe fn arrange(hwnd: HWND) -> Result<()> {
    let mut r = RECT::default();
    GetClientRect(hwnd, &mut r)?;
    let bounds = layout(r.right, r.bottom, GetDpiForWindow(hwnd));
    for (i, b) in bounds[..5].iter().enumerate() {
        MoveWindow(
            GetDlgItem(hwnd, i as i32 + 1)?,
            b.left,
            b.top,
            b.right - b.left,
            b.bottom - b.top,
            true,
        )?;
    }
    let _ = InvalidateRect(hwnd, None, false);
    Ok(())
}

impl Card {
    unsafe fn button(&self, hwnd: HWND, item: &DRAWITEMSTRUCT) {
        let id = item.CtlID as i32;
        if !(1..=CLOSE).contains(&id) {
            return;
        }
        let dpi = GetDpiForWindow(hwnd);
        let mut r = item.rcItem;
        let dc = item.hDC;
        let down = item.itemState.0 & ODS_SELECTED.0 != 0;
        let mix = if down { 4 } else { 8 };
        let channel = |shift: u32| {
            ((self.bg.0 >> shift & 255) * (mix - 1) + (self.fg.0 >> shift & 255)) / mix
        };
        let tint = COLORREF(channel(0) | (channel(8) << 8) | (channel(16) << 16));
        fill(dc, &r, if id == 1 && !down { self.bg } else { tint });
        if item.itemState.0 & ODS_FOCUS.0 != 0 {
            let _ = DrawFocusRect(dc, &r);
        }
        if id == CLOSE {
            text(dc, r, "×", self.fg, px(18, dpi), DT_CENTER);
        } else {
            if id != 1 {
                r.left += px(7, dpi);
                r.right -= px(6, dpi);
                text(dc, r, "⧉", self.fg, px(13, dpi), DT_RIGHT);
                r.right -= px(16, dpi);
            }
            text(
                dc,
                r,
                &self.values[(id - 1) as usize],
                self.fg,
                px(if id == 1 { 17 } else { 11 }, dpi),
                DT_LEFT,
            );
        }
    }

    unsafe fn paint(&self, hwnd: HWND) {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rect = RECT::default();
        if !dc.is_invalid() && GetClientRect(hwnd, &mut rect).is_ok() {
            let dpi = GetDpiForWindow(hwnd);
            fill(dc, &rect, self.bg);
            let mut left = layout(rect.right, rect.bottom, dpi)[5];
            let mut right = left;
            right.left = right.right - px(88, dpi);
            left.right = right.left - px(2, dpi);
            text(dc, left, &self.contrast, self.fg, px(10, dpi), DT_LEFT);
            let hint = match self.tip.get() {
                Some(i) if i < 4 => format!("{} 已复制", LABELS[i]),
                Some(_) => "复制失败".into(),
                None => "Ctrl+滚轮调透明".into(),
            };
            text(dc, right, &hint, self.fg, px(10, dpi), DT_RIGHT);
        }
        let _ = EndPaint(hwnd, &ps);
    }

    unsafe fn activate(&self, hwnd: HWND, id: i32) {
        if id == CLOSE {
            let _ = DestroyWindow(hwnd);
            return;
        }
        if !(1..CLOSE).contains(&id) {
            return;
        }
        let i = (id - 1) as usize;
        let success = (self.copy)(self.values[i].clone());
        // The clipboard owner may have pumped messages and closed this card.
        if CARDS.with(|m| {
            m.borrow()
                .get(&(hwnd.0 as usize))
                .is_some_and(|v| std::ptr::eq(v.as_ref(), self))
        }) {
            self.tip.set(Some(if success { i } else { 4 }));
            SetTimer(hwnd, FEEDBACK, 900, None);
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

unsafe extern "system" fn child(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_MBUTTONDOWN || (msg == WM_KEYDOWN && matches!(wp.0, 9 | 13 | 27 | 67)) {
        if let Ok(parent) = GetParent(hwnd) {
            return SendMessageW(parent, msg, wp, lp);
        }
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

unsafe extern "system" fn handler(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        CARDS.with(|m| m.borrow_mut().remove(&(hwnd.0 as usize)));
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let Some(card) = CARDS.with(|m| m.borrow().get(&(hwnd.0 as usize)).cloned()) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    let dpi = GetDpiForWindow(hwnd);
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => card.paint(hwnd),
        WM_DRAWITEM if (1..=CLOSE as usize).contains(&wp.0) && lp.0 != 0 => {
            card.button(hwnd, &*(lp.0 as *const DRAWITEMSTRUCT));
            return LRESULT(1);
        }
        WM_COMMAND if wp.0 >> 16 == 0 => card.activate(hwnd, wp.0 as i32),
        WM_TIMER if wp.0 == FEEDBACK => {
            let _ = KillTimer(hwnd, FEEDBACK);
            card.tip.set(None);
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_MBUTTONDOWN | WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
        }
        WM_LBUTTONDOWN => {
            let mut p = POINT {
                x: lp.0 as i16 as i32,
                y: (lp.0 >> 16) as i16 as i32,
            };
            if ClientToScreen(hwnd, &mut p).as_bool() {
                let screen = (p.x as u16 as usize) | ((p.y as u16 as usize) << 16);
                return DefWindowProcW(
                    hwnd,
                    WM_NCLBUTTONDOWN,
                    WPARAM(HTCAPTION as usize),
                    LPARAM(screen as isize),
                );
            }
        }
        WM_MOUSEWHEEL if wp.0 & 8 != 0 => {
            let step = ((wp.0 >> 16) as i16).signum() as i32;
            let next = (card.opacity.get() + 8 * step).clamp(20, 100);
            if SetLayeredWindowAttributes(
                hwnd,
                COLORREF(0),
                ((next * 255 + 50) / 100) as u8,
                LWA_ALPHA,
            )
            .is_ok()
            {
                card.opacity.set(next);
            }
        }
        WM_KEYDOWN => {
            let current = GetDlgCtrlID(GetFocus());
            match wp.0 {
                27 => {
                    let _ = DestroyWindow(hwnd);
                }
                67 if GetKeyState(VK_CONTROL.0 as i32) < 0 => card.activate(hwnd, 1),
                13 => card.activate(hwnd, current),
                9 => {
                    let back = GetKeyState(VK_SHIFT.0 as i32) < 0;
                    let next = if !(1..=CLOSE).contains(&current) {
                        if back {
                            CLOSE
                        } else {
                            1
                        }
                    } else {
                        (current - 1 + if back { -1 } else { 1 }).rem_euclid(CLOSE) + 1
                    };
                    if let Ok(button) = GetDlgItem(hwnd, next) {
                        let _ = SetFocus(button);
                    }
                }
                _ => return DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
        WM_NCHITTEST => {
            let mut p = POINT {
                x: lp.0 as i16 as i32,
                y: (lp.0 >> 16) as i16 as i32,
            };
            let mut r = RECT::default();
            if ScreenToClient(hwnd, &mut p).as_bool() && GetClientRect(hwnd, &mut r).is_ok() {
                let edge = px(5, dpi);
                let hit = match (
                    p.x < edge,
                    p.x >= r.right - edge,
                    p.y < edge,
                    p.y >= r.bottom - edge,
                ) {
                    (true, _, true, _) => HTTOPLEFT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => HTCLIENT,
                };
                return LRESULT(hit as isize);
            }
        }
        WM_GETMINMAXINFO if lp.0 != 0 => {
            let m = &mut *(lp.0 as *mut MINMAXINFO);
            m.ptMinTrackSize = POINT {
                x: px(248, dpi),
                y: px(156, dpi),
            };
        }
        WM_SIZE if wp.0 != SIZE_MINIMIZED as usize => {
            let _ = arrange(hwnd);
        }
        WM_DPICHANGED if lp.0 != 0 => {
            let r = *(lp.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = arrange(hwnd);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

/// On failure, remove every partially built control before the caller falls back.
pub(crate) fn create(
    info: ColorPinInfo,
    x: i32,
    y: i32,
    show: bool,
    copy: fn(String) -> bool,
) -> Result<HWND> {
    let bg = color(&info.hex).ok_or_else(|| Error::from(E_INVALIDARG))?;
    let fg = color(&info.text_color).ok_or_else(|| Error::from(E_INVALIDARG))?;
    let card = Rc::new(Card {
        bg,
        fg,
        copy,
        values: [info.hex, info.rgb, info.hsl, info.oklch],
        contrast: format!(
            "白底 {}   黑底 {}",
            info.contrast_white, info.contrast_black
        ),
        opacity: Cell::new(100),
        tip: Cell::new(None),
    });
    static READY: OnceLock<Result<()>> = OnceLock::new();
    unsafe {
        READY
            .get_or_init(|| {
                let class = WNDCLASSW {
                    lpfnWndProc: Some(handler),
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW)?,
                    ..Default::default()
                };
                if RegisterClassW(&class) == 0 {
                    return Err(Error::from_win32());
                }
                Ok(())
            })
            .clone()?;
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            CLASS,
            &HSTRING::from(format!("YeahShot 色卡 {}", card.values[0])),
            WS_POPUP | WS_CLIPCHILDREN,
            x,
            y,
            248,
            156,
            None,
            None,
            None,
            None,
        )?;
        CARDS.with(|m| m.borrow_mut().insert(hwnd.0 as usize, card.clone()));
        let init = (|| -> Result<()> {
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
            for id in 1..=CLOSE {
                let name = if id == CLOSE {
                    "关闭色卡 (Esc / 中键)".to_owned()
                } else {
                    let i = (id - 1) as usize;
                    format!("复制 {} {}", LABELS[i], card.values[i])
                };
                let b = CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("BUTTON"),
                    &HSTRING::from(name),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                    0,
                    0,
                    0,
                    0,
                    hwnd,
                    HMENU(id as usize as *mut _),
                    None,
                    None,
                )?;
                SetWindowSubclass(b, Some(child), 1, 0).ok()?;
            }
            let dpi = GetDpiForWindow(hwnd);
            let (mut left, mut top) = (x, y);
            let (width, height) = (px(248, dpi), px(156, dpi));
            let mut mon = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mon)
                .as_bool()
            {
                let r = mon.rcWork;
                left = left.min(r.right - width).max(r.left);
                top = top.min(r.bottom - height).max(r.top);
            }
            SetWindowPos(
                hwnd,
                None,
                left,
                top,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )?;
            arrange(hwnd)?;
            if show {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetFocus(hwnd);
            }
            Ok(())
        })();
        if let Err(e) = init {
            let _ = DestroyWindow(hwnd);
            return Err(e);
        }
        Ok(hwnd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ColorPinInfo {
        ColorPinInfo {
            hex: "#1964FA".into(),
            text_color: "#F8FAFC".into(),
            rgb: "rgb(25, 100, 250)".into(),
            hsl: "hsl(220, 96%, 54%)".into(),
            oklch: "oklch(0.560 0.233 261.4)".into(),
            contrast_white: "4.95:1".into(),
            contrast_black: "4.24:1".into(),
        }
    }

    #[test]
    fn color_and_dpi_layout() {
        assert_eq!(color("#1964FA"), Some(COLORREF(0xfa6419)));
        for bad in ["", "1964FA", "#ffg102", "#fff", "#00112233"] {
            assert!(color(bad).is_none());
        }
        for dpi in [96, 120, 144, 168, 192, 240, 288, 384] {
            let (w, h) = (px(248, dpi), px(156, dpi));
            let items = layout(w, h, dpi);
            assert!(items[4].left - items[0].right >= px(96, dpi));
            for (i, a) in items.iter().enumerate() {
                assert!(a.left >= 0 && a.top >= 0 && a.right <= w && a.bottom <= h);
                assert!(a.right > a.left && a.bottom > a.top);
                for b in &items[..i] {
                    assert!(
                        a.right <= b.left
                            || b.right <= a.left
                            || a.bottom <= b.top
                            || b.bottom <= a.top
                    );
                }
            }
        }
    }

    #[test]
    fn hidden_buttons_copy_exact_values_and_destroy_independently() -> Result<()> {
        thread_local! {static COPIED:RefCell<Vec<String>>=const{RefCell::new(Vec::new())};}
        let input = sample();
        let first = create(input.clone(), -100, -100, false, |value| {
            COPIED.with(|c| c.borrow_mut().push(value));
            true
        })?;
        let second = create(input.clone(), 0, 0, false, |_| false)?;
        unsafe {
            let mut bounds = RECT::default();
            GetWindowRect(first, &mut bounds)?;
            let dpi = GetDpiForWindow(first);
            let screen = |x: i32, y: i32| {
                LPARAM(
                    ((bounds.left + px(x, dpi)) as u16 as usize
                        | (((bounds.top + px(y, dpi)) as u16 as usize) << 16))
                        as isize,
                )
            };
            for (x, y, hit) in [
                (1, 1, HTTOPLEFT),
                (247, 155, HTBOTTOMRIGHT),
                (132, 22, HTCLIENT),
            ] {
                assert_eq!(
                    SendMessageW(first, WM_NCHITTEST, WPARAM(0), screen(x, y)).0,
                    hit as isize
                );
            }
            let origin = POINT {
                x: px(150, dpi),
                y: px(22, dpi),
            };
            assert_eq!(ChildWindowFromPoint(first, origin), first);
            for i in 1..CLOSE {
                let b = GetDlgItem(first, i)?;
                assert!(GetWindowTextLengthW(b) > 3);
                SendMessageW(b, BM_CLICK, WPARAM(0), LPARAM(0));
            }
            COPIED.with(|v| {
                assert_eq!(
                    &*v.borrow(),
                    &[input.hex, input.rgb, input.hsl, input.oklch]
                )
            });
            let card = CARDS.with(|m| m.borrow()[&(first.0 as usize)].clone());
            assert_eq!(card.tip.get(), Some(3));
            SendMessageW(first, WM_TIMER, WPARAM(FEEDBACK), LPARAM(0));
            assert_eq!(card.tip.get(), None);
            for (delta, expected) in [(-120i16, 20), (120, 100)] {
                for _ in 0..12 {
                    SendMessageW(
                        first,
                        WM_MOUSEWHEEL,
                        WPARAM(((delta as u16 as usize) << 16) | 8),
                        LPARAM(0),
                    );
                }
                assert_eq!(card.opacity.get(), expected);
            }
            SendMessageW(GetDlgItem(second, 1)?, BM_CLICK, WPARAM(0), LPARAM(0));
            CARDS.with(|m| assert_eq!(m.borrow()[&(second.0 as usize)].tip.get(), Some(4)));
            SendMessageW(GetDlgItem(first, 2)?, WM_KEYDOWN, WPARAM(27), LPARAM(0));
            assert!(!IsWindow(first).as_bool() && IsWindow(second).as_bool());
            SendMessageW(GetDlgItem(second, CLOSE)?, BM_CLICK, WPARAM(0), LPARAM(0));
            assert!(!IsWindow(second).as_bool());
            for msg in [WM_MBUTTONDOWN, WM_CLOSE] {
                let h = create(sample(), 0, 0, false, |_| false)?;
                SendMessageW(h, msg, WPARAM(0), LPARAM(0));
                assert!(!IsWindow(h).as_bool());
            }
        }
        CARDS.with(|m| assert!(m.borrow().is_empty()));
        Ok(())
    }
}

pub(crate) fn visibility(show:Option<bool>)->usize{
    let ids=CARDS.with(|m|m.borrow().keys().copied().collect::<Vec<_>>());
    if let Some(show)=show{
        for id in &ids{unsafe{let _=ShowWindow(HWND(*id as _),if show{SW_SHOWNOACTIVATE}else{SW_HIDE});}}
    }
    ids.len()
}
