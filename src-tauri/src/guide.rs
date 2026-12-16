use windows::{
    core::{w, Error, Result},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

const KEY: COLORREF = COLORREF(0);
pub(crate) const COLORS: [u32; 4] = [0xf8bd38, 0x5e3ff4, 0x24bffb, 0x99d334];
const CLASS: windows::core::PCWSTR = w!("YeahShot.Guide.v1");
const GAP: i32 = 10;
const THICK: i32 = 7;

fn strips(r: RECT) -> [RECT; 4] {
    let (l, t, b, r) = (r.left - GAP, r.top - GAP, r.bottom + GAP, r.right + GAP);
    [
        RECT {
            left: l,
            top: t,
            right: r,
            bottom: t + THICK,
        },
        RECT {
            left: l,
            top: b - THICK,
            right: r,
            bottom: b,
        },
        RECT {
            left: l,
            top: t + THICK,
            right: l + THICK,
            bottom: b - THICK,
        },
        RECT {
            left: r - THICK,
            top: t + THICK,
            right: r,
            bottom: b - THICK,
        },
    ]
}

unsafe extern "system" fn handler(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CLOSE => LRESULT(0), // owned by the companion HUD
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rect = RECT::default();
            if !dc.is_invalid() && GetClientRect(hwnd, &mut rect).is_ok() {
                let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as usize;
                let side = data & 3;
                let horizontal = side < 2;
                let len = if horizontal { rect.right } else { rect.bottom };
                let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.;
                let line = (2. * scale).round().clamp(2., THICK as f32) as i32;
                let dash = line * 3;
                let end = ((16. * scale).round() as i32 - if horizontal { 0 } else { THICK })
                    .min(len / 2);
                let clear = CreateSolidBrush(KEY);
                let ink = CreateSolidBrush(COLORREF(COLORS[(data >> 2) & 3]));
                FillRect(dc, &rect, clear);
                let segment = |start: i32, stop: i32, thickness: i32| {
                    let offset = if side % 2 == 0 { 0 } else { THICK - thickness };
                    let part = if horizontal {
                        RECT {
                            left: start,
                            right: stop,
                            top: offset,
                            bottom: offset + thickness,
                        }
                    } else {
                        RECT {
                            left: offset,
                            right: offset + thickness,
                            top: start,
                            bottom: stop,
                        }
                    };
                    FillRect(dc, &part, ink);
                };
                let thick = (3. * scale).round().min(THICK as f32) as i32;
                segment(0, end, thick);
                segment(len - end, len, thick);
                let mut x = end + line;
                while x < len - end {
                    segment(x, (x + dash).min(len - end), line);
                    x += dash * 2;
                }
                let _ = DeleteObject(clear);
                let _ = DeleteObject(ink);
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[test]
fn strips_never_cross_the_capture_boundary() {
    for (x, y, w, h) in [(0, 0, 1, 1), (-2100, -980, 3840, 2160), (120, 90, 960, 540)] {
        let area = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        for r in strips(area) {
            assert!(r.right > r.left && r.bottom > r.top);
            assert!(
                r.right <= area.left
                    || r.left >= area.right
                    || r.bottom <= area.top
                    || r.top >= area.bottom
            );
        }
    }
}

pub(crate) struct Guide(pub(crate) Vec<HWND>);
impl Drop for Guide {
    fn drop(&mut self) {
        for hwnd in self.0.drain(..) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}
impl Guide {
    pub(crate) fn create(area: RECT, show: bool) -> Result<Self> {
        static CLASS_READY: std::sync::OnceLock<Result<()>> = std::sync::OnceLock::new();
        CLASS_READY
            .get_or_init(|| {
                unsafe {
                    let class = WNDCLASSW {
                        lpfnWndProc: Some(handler),
                        lpszClassName: CLASS,
                        ..Default::default()
                    };
                    if RegisterClassW(&class) == 0 {
                        return Err(Error::from_win32());
                    }
                }

                Ok(())
            })
            .clone()?;
        let mut guide = Self(Vec::with_capacity(4));
        for (side, r) in strips(area).into_iter().enumerate() {
            unsafe {
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW
                        | WS_EX_NOACTIVATE
                        | WS_EX_LAYERED
                        | WS_EX_TRANSPARENT
                        | WS_EX_TOPMOST,
                    CLASS,
                    w!("YeahShot Guide"),
                    WS_POPUP,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    None,
                    None,
                    None,
                    None,
                )?;
                guide.0.push(hwnd);
                SetLayeredWindowAttributes(hwnd, KEY, 255, LWA_COLORKEY)?;
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, side as isize);
                if show {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
                let mut actual = RECT::default();
                GetWindowRect(hwnd, &mut actual)?;
                if actual != r || SendMessageW(hwnd, WM_NCHITTEST, WPARAM(0), LPARAM(0)).0 != -1 {
                    return Err(Error::new(E_FAIL, "Guide placement or hit test failed"));
                }
            }
        }
        Ok(guide)
    }
    pub(crate) fn paint(&self, phase: usize) {
        for (side, &hwnd) in self.0.iter().enumerate() {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, (phase * 4 + side) as isize);
                let _ = InvalidateRect(hwnd, None, false);
                let _ = UpdateWindow(hwnd);
            }
        }
    }
}
