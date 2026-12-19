//! Early Win32 selection on a cold start. The editor still owns all final
//! rendering. No extra desktop allocation or polling while the pointer rests.
use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::OnceLock,
};
use windows::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
            WindowsAndMessaging::*,
        },
    },
};

static OWNER: AtomicU64 = AtomicU64::new(0);
thread_local! {static CURRENT:RefCell<Option<Rc<Surface>>>=const{RefCell::new(None)};}
struct Surface {
    app: AppHandle,
    frame: Arc<CapturedFrame>,
    hwnd: HWND,
    anchor: Cell<Option<POINT>>,
    end: Cell<Option<POINT>>,
    ready: Cell<bool>,
    finished: Cell<bool>,
}
fn current() -> Option<Rc<Surface>> {
    CURRENT.with(|c| c.borrow().clone())
}
pub fn owns(id: u64) -> bool {
    id != 0 && OWNER.load(Ordering::Acquire) == id
}

fn bounds(a: POINT, b: POINT) -> RECT {
    RECT {
        left: a.x.min(b.x),
        top: a.y.min(b.y),
        right: a.x.max(b.x),
        bottom: a.y.max(b.y),
    }
}
impl Surface {
    fn live(&self) -> bool {
        self.app
            .state::<AppState>()
            .active_frame
            .read()
            .as_ref()
            .is_some_and(|f| f.id == self.frame.id)
    }
    unsafe fn close(&self) {
        if !owns(self.frame.id) {
            return;
        }
        OWNER.store(0, Ordering::Release);
        CURRENT.with(|c| c.borrow_mut().take());
        let _ = DestroyWindow(self.hwnd);
    }
    unsafe fn cancel(&self) {
        let id = self.frame.id;
        self.close();
        cancel_capture(self.app.clone(), self.app.state(), id);
    }
    unsafe fn handoff(&self) {
        if !owns(self.frame.id)
            || !self.ready.get()
            || self.anchor.get().is_some() && !self.finished.get()
        {
            return;
        }
        if !self.live() {
            self.close();
            return;
        }
        let f = &self.frame;
        if let Some(win) = self.app.get_webview_window("overlay") {
            if let (Some(a), Some(b)) = (self.anchor.get(), self.end.get()) {
                let r = bounds(a, b);
                let _ = win.emit_to(
                    "overlay",
                    "early-selection",
                    (f.id, r.left, r.top, r.right - r.left, r.bottom - r.top),
                );
            }
            let _ = show_spanning_overlay(&win, f.origin_x, f.origin_y, f.width, f.height);
        }
        self.close();
    }
    unsafe fn update(&self, p: POINT) {
        let Some(a) = self.anchor.get() else { return };
        let old = bounds(a, self.end.replace(Some(p)).unwrap_or(a));
        let next = bounds(a, p);
        // Coalesce motion in WM_PAINT and include the previous size label.
        let dirty = RECT {
            left: old.left.min(next.left).min((self.frame.width as i32 - 126).max(0)) - 3,
            top: old.top.min(next.top) - 28,
            right: old.right.max(next.right) + 130,
            bottom: old.bottom.max(next.bottom) + 28,
        };
        let _ = InvalidateRect(self.hwnd, Some(&dirty), false);
    }
}

// Tint the display DC only. The immutable RGBA frame is shared with OCR and export.
unsafe fn paint_mask(dc: HDC, w: i32, h: i32, selection: Option<RECT>) {
    let src = CreateCompatibleDC(dc);
    if !src.is_invalid() {
        let pixel = CreateCompatibleBitmap(dc, 1, 1);
        if !pixel.is_invalid() {
            let old = SelectObject(src, pixel);
            let _ = SetPixelV(src, 0, 0, COLORREF(0x170602));
            let saved = SaveDC(dc);
            if saved != 0 {
                if let Some(r) = selection {
                    ExcludeClipRect(dc, r.left, r.top, r.right, r.bottom);
                }
                let _ = AlphaBlend(
                    dc,
                    0,
                    0,
                    w,
                    h,
                    src,
                    0,
                    0,
                    1,
                    1,
                    BLENDFUNCTION {
                        SourceConstantAlpha: 92,
                        ..Default::default()
                    },
                );
                let _ = RestoreDC(dc, saved);
            }
            SelectObject(src, old);
            let _ = DeleteObject(pixel);
        }
        let _ = DeleteDC(src);
    }
    let mut r = selection.unwrap_or(RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    });
    let brush = CreateSolidBrush(COLORREF(0xf8bd38));
    if !brush.is_invalid() {
        FrameRect(dc, &r, brush);
        if selection.is_some() {
            let _ = InflateRect(&mut r, 1, 1);
            FrameRect(dc, &r, brush);
        }
        let _ = DeleteObject(brush);
    }
    if let Some(r) = selection {
        let mut text = format!(" {} × {} ", r.right - r.left, r.bottom - r.top)
            .encode_utf16()
            .collect::<Vec<_>>();
        let x = r.left.min((w - 126).max(0));
        let y = if r.top >= 25 { r.top - 25 } else { r.top + 2 };
        let mut label = RECT {
            left: x,
            top: y,
            right: x + 124,
            bottom: y + 22,
        };
        SetBkColor(dc, COLORREF(0x201306));
        SetTextColor(dc, COLORREF(0xffffff));
        DrawTextW(
            dc,
            &mut text,
            &mut label,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(s) = current().filter(|s| s.hwnd == hwnd) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    let f = &s.frame;
    let point = || POINT {
        x: (lp.0 as i16 as i32).clamp(0, f.width as i32),
        y: ((lp.0 >> 16) as i16 as i32).clamp(0, f.height as i32),
    };
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            if !dc.is_invalid() {
                crate::pin::picture::blit_rgba(
                    dc,
                    f.width,
                    f.height,
                    &f.rgba,
                    f.width as i32,
                    f.height as i32,
                );
                let selection = s.anchor.get().zip(s.end.get()).map(|(a, b)| bounds(a, b));
                paint_mask(dc, f.width as i32, f.height as i32, selection);
            }
            let _ = EndPaint(hwnd, &ps);
        }
        WM_LBUTTONDOWN if s.anchor.get().is_none() => {
            s.anchor.set(Some(point()));
            if GetForegroundWindow() == hwnd {
                SetCapture(hwnd);
            }
        }
        WM_MOUSEMOVE if !s.finished.get() => s.update(point()),
        WM_LBUTTONUP if s.anchor.get().is_some() && !s.finished.get() => {
            s.update(point());
            s.finished.set(true);
            if windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            s.handoff();
        }
        WM_CAPTURECHANGED if !s.finished.get() => {
            s.anchor.set(None);
            s.end.set(None);
            let _ = InvalidateRect(hwnd, None, false);
            s.handoff();
        }
        WM_KEYDOWN if wp.0 == 27 => s.cancel(),
        WM_RBUTTONUP | WM_CLOSE => s.cancel(),
        WM_TIMER if wp.0 == 1 => {
            let _ = KillTimer(hwnd, 1);
            if !s.ready.get() {
                s.cancel()
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}
pub fn begin(app: &AppHandle, frame: Arc<CapturedFrame>) {
    start(app, frame, true)
}
pub(super) fn start(app: &AppHandle, frame: Arc<CapturedFrame>, activate: bool) {
    if frame.width > 32767 || frame.height > 32767 {
        return;
    }
    let app2 = app.clone();
    let _ = app.run_on_main_thread(move || unsafe {
        if !app2
            .state::<AppState>()
            .active_frame
            .read()
            .as_ref()
            .is_some_and(|f| f.id == frame.id)
        {
            return;
        }
        static CLASS: OnceLock<bool> = OnceLock::new();
        if !*CLASS.get_or_init(|| {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                lpszClassName: w!("YeahShotEarlyFrame"),
                hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
                ..Default::default()
            }) != 0
        }) {
            return;
        }
        if let Some(prev) = current() {
            prev.close()
        }
        let (ox, oy, fw, fh) = (
            frame.origin_x,
            frame.origin_y,
            frame.width as i32,
            frame.height as i32,
        );
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("YeahShotEarlyFrame"),
            w!("YeahShot"),
            WS_POPUP,
            ox,
            oy,
            fw,
            fh,
            None,
            None,
            None,
            None,
        ) else {
            return;
        };
        OWNER.store(frame.id, Ordering::Release);
        CURRENT.with(|c| {
            *c.borrow_mut() = Some(Rc::new(Surface {
                app: app2,
                frame,
                hwnd,
                anchor: Cell::new(None),
                end: Cell::new(None),
                ready: Cell::new(false),
                finished: Cell::new(false),
            }))
        });
        if SetTimer(hwnd, 1, 6000, None) == 0 {
            if let Some(s) = current() {
                s.close()
            }
            return;
        }
        let _ = ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
        if activate {
            let fg = GetForegroundWindow();
            let cur_tid = windows::Win32::System::Threading::GetCurrentThreadId();
            let fg_tid = if !fg.0.is_null() {
                GetWindowThreadProcessId(fg, None)
            } else {
                0
            };
            let attached = fg_tid != 0
                && fg_tid != cur_tid
                && windows::Win32::System::Threading::AttachThreadInput(cur_tid, fg_tid, true)
                    .as_bool();
            let _ = BringWindowToTop(hwnd);
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                ox,
                oy,
                fw,
                fh,
                SWP_SHOWWINDOW | SWP_NOSENDCHANGING,
            );
            let _ = SetForegroundWindow(hwnd);
            if attached {
                let _ =
                    windows::Win32::System::Threading::AttachThreadInput(cur_tid, fg_tid, false);
            }
        }
        let _ = UpdateWindow(hwnd);
    });
}
pub fn ready(app: &AppHandle, id: u64) -> bool {
    owns(id)
        && app
            .run_on_main_thread(move || {
                if let Some(s) = current().filter(|s| s.frame.id == id) {
                    s.ready.set(true);
                    unsafe { s.handoff() }
                }
            })
            .is_ok()
}
pub fn stop(app: &AppHandle, id: u64) {
    if owns(id) {
        let _ = app.run_on_main_thread(move || {
            if let Some(s) = current().filter(|s| s.frame.id == id) {
                unsafe { s.close() }
            }
        });
    }
}
#[test]
fn reverse_drag() {
    let r = bounds(POINT { x: 90, y: 160 }, POINT { x: 4, y: 12 });
    assert_eq!((r.left, r.top, r.right, r.bottom), (4, 12, 90, 160));
}

#[test]
fn dim_only_outside_selection() {
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, 200, 180);
        let old = SelectObject(dc, bmp);
        let _ = PatBlt(dc, 0, 0, 200, 180, WHITENESS);
        paint_mask(dc, 200, 180, None);
        let dim = GetPixel(dc, 100, 100).0;
        let _ = PatBlt(dc, 0, 0, 200, 180, WHITENESS);
        paint_mask(
            dc,
            200,
            180,
            Some(RECT {
                left: 50,
                top: 50,
                right: 150,
                bottom: 150,
            }),
        );
        let inside = GetPixel(dc, 100, 100).0;
        let outside = GetPixel(dc, 30, 100).0;
        SelectObject(dc, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        assert!((145..185).contains(&(dim & 255)));
        assert_eq!(inside, 0xffffff);
        assert_eq!(outside, dim);
    }
}
