//! Native opaque image pins. The image owns a separate popup toolbar:
//! zoom and alpha do not resample the controls. Prefer an external dock.
use super::{
    paint::{fill, px, text},
    PinData, PinKind,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::{Arc, OnceLock},
};
use windows::{
    core::{w, Error, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED, WM_MOUSELEAVE},
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
};

const CLASS: PCWSTR = w!("YeahShot.Picture.v1");
const COPY: i32 = 1;
const RESET: i32 = 2;
const GHOST: i32 = 3;
const CLOSE: i32 = 4;
const BUTTONS: [&str; 4] = ["复制", "重置", "穿透", "关闭"];
const TIP: usize = 1;
const CHECK_DOCK: usize = 2;

pub(crate) fn supported(p: &PinData) -> bool {
    matches!(p.kind, PinKind::Image)
        && (1..=32767).contains(&p.width)
        && (1..=32767).contains(&p.height)
        && p.rgba.len() == p.width as usize * p.height as usize * 4
        && p.rgba.chunks_exact(4).all(|v| v[3] == 255)
}

// A 40-byte BITMAPINFOHEADER followed by the three BI_BITFIELDS masks.
// Negative height preserves the top-down row order. This directly describes
// the source RGBA bytes without allocating a separate swapped BGRA surface.
#[repr(C)]
struct RgbaInfo {
    header: BITMAPINFOHEADER,
    masks: [u32; 3],
}
unsafe fn blit(dc: HDC, p: &PinData, width: i32, height: i32) -> bool {
    blit_rgba(dc, p.width, p.height, &p.rgba, width, height)
}
pub(crate) unsafe fn blit_rgba(
    dc: HDC,
    src_w: u32,
    src_h: u32,
    rgba: &[u8],
    width: i32,
    height: i32,
) -> bool {
    if src_w as u64 * src_h as u64 != (rgba.len() / 4) as u64 {
        return false;
    }
    let (w, h) = (src_w as i32, src_h as i32);
    let info = RgbaInfo {
        header: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_BITFIELDS.0,
            ..Default::default()
        },
        masks: [0xff, 0xff00, 0xff0000],
    };
    if (w, h) != (width, height) {
        SetStretchBltMode(dc, HALFTONE);
        let _ = SetBrushOrgEx(dc, 0, 0, None);
    }
    let lines = StretchDIBits(
        dc,
        0,
        0,
        width,
        height,
        0,
        0,
        w,
        h,
        Some(rgba.as_ptr().cast()),
        std::ptr::addr_of!(info).cast(),
        DIB_RGB_COLORS,
        SRCCOPY,
    );
    lines != 0 && lines != GDI_ERROR
}

struct Picture {
    paper:Cell<HWND>,
    sizing:Cell<RECT>,
    data: Arc<PinData>,
    image: HWND,
    dock: HWND,
    copy: fn(&PinData) -> bool,
    alpha: Cell<i32>,
    tracked: Cell<(HWND, bool)>,
    dock_dpi: Cell<u32>,
    tip: Cell<Option<bool>>,
}

// Never keep a map borrow across a Win32 call. Callbacks can be reentrant.
thread_local! {
    static PICTURES:RefCell<HashMap<usize,Rc<Picture>>>=RefCell::new(HashMap::new());
}
fn lookup(h: HWND) -> Option<Rc<Picture>> {
    PICTURES.with(|m| m.borrow().get(&(h.0 as usize)).cloned())
}

pub(crate) fn restore_all() {
    let pins = PICTURES.with(|m| m.borrow().values().cloned().collect::<Vec<_>>());
    for p in pins {
        if lookup(p.image).is_some_and(|current| Rc::ptr_eq(&p, &current)) {
            unsafe {
                p.ghost(false);
            }
        }
    }
}

fn scaled(w: u32, h: u32, zoom: f64) -> (i32, i32) {
    let dimension = |v: u32| ((v as f64 * zoom).round() as i32).clamp(1, 32767);
    (dimension(w), dimension(h))
}

unsafe fn work_area(hwnd: HWND) -> Result<RECT> {
    let mut m = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut m).ok()?;
    Ok(m.rcWork)
}

fn dock_bounds(mut r: RECT, work: RECT, dpi: u32, glass:bool) -> RECT {
    // The decorative edges use physical pixels, the buttons scale with DPI.
    if glass {
        r.top-=40;
        r.bottom+=12;
        r.left-=12;
        r.right+=12;
    }
    let (w, h) = (px(252, dpi), px(32, dpi));
    let mut left = r.left.min(work.right - w).max(work.left);
    let top = if r.top - h >= work.top {
        r.top - h
    } else if r.bottom + h <= work.bottom {
        r.bottom
    } else if r.right + w <= work.right {
        left = r.right;
        work.top.max(r.top)
    } else if r.left - w >= work.left {
        left = r.left - w;
        work.top.max(r.top)
    } else {
        work.top
    };
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn dock_bridge(image:RECT,dock:RECT,p:POINT)->bool{
    if dock.bottom<=image.top || dock.top>=image.bottom {
        let (a,b)=if dock.bottom<=image.top {(dock.bottom,image.top)}else{(image.bottom,dock.top)};
        return (a..b).contains(&p.y) && (dock.left.min(image.left)..dock.right.max(image.right)).contains(&p.x)
    }
    let (a,b)=if dock.right<=image.left{(dock.right,image.left)}else{(image.right,dock.left)};
    (a..b).contains(&p.x)&&(dock.top.min(image.top)..dock.bottom.max(image.bottom)).contains(&p.y)
}

impl Picture {
    unsafe fn arrange(&self) -> Result<()> {
        let mut rect = RECT::default();
        GetWindowRect(self.image, &mut rect)?;
        let dpi = GetDpiForWindow(self.image);
        let r = dock_bounds(rect, work_area(self.image)?, dpi, self.data.tack.is_some());
        SetWindowPos(
            self.dock,
            HWND_TOPMOST,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOACTIVATE,
        )?;
        // Position follows every move, but button geometry changes only with DPI.
        if self.dock_dpi.get() == dpi {
            return Ok(());
        }
        let radius = px(20, dpi);
        let region = CreateRoundRectRgn(
            0,
            0,
            r.right - r.left + 1,
            r.bottom - r.top + 1,
            radius,
            radius,
        );
        if !region.is_invalid() && SetWindowRgn(self.dock, region, true) == 0 {
            let _ = DeleteObject(region);
        }
        for id in 1..=CLOSE {
            let x = px(58 + (id - 1) * 48, dpi);
            MoveWindow(
                GetDlgItem(self.dock, id)?,
                x,
                0,
                px(58 + id * 48, dpi) - x,
                r.bottom - r.top,
                true,
            )?;
        }
        self.dock_dpi.set(dpi);
        let _ = InvalidateRect(self.dock, None, false);
        Ok(())
    }

    unsafe fn ghost(&self, on: bool) {
        let old = GetWindowLongW(self.image, GWL_EXSTYLE) as u32;
        let mask = WS_EX_TRANSPARENT.0;
        let new = if on { old | mask } else { old & !mask };
        if old != new {
            SetWindowLongW(self.image, GWL_EXSTYLE, new as i32);
            let _ = SetWindowPos(
                self.image,
                None,
                0,
                0,
                0,
                0,
                SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            super::paper::pass_through(self.paper.get(), on);
            if on {
                let _ = ShowWindow(self.dock, SW_HIDE);
                self.tracked.set((HWND::default(), false));
            }
        }
    }

    unsafe fn opacity(&self, percent: i32) {
        let percent = percent.clamp(20, 100);
        if SetLayeredWindowAttributes(
            self.image,
            COLORREF(0),
            ((percent * 255 + 50) / 100) as u8,
            LWA_ALPHA,
        )
        .is_ok()
        {
            self.alpha.set(percent);
            super::paper::opacity(self.paper.get(),percent);
        }
    }

    unsafe fn zoom(&self) -> f64 {
        let mut r = RECT::default();
        if GetClientRect(self.image, &mut r).is_err() {
            return 1.;
        }
        r.right as f64 / self.data.width as f64
    }

    unsafe fn resize(&self, zoom: f64) {
        let (w, h) = scaled(self.data.width, self.data.height, zoom);
        let _ = SetWindowPos(
            self.image,
            None,
            0,
            0,
            w,
            h,
            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }

    unsafe fn activate(&self, id: i32) {
        match id {
            COPY => {
                let success = (self.copy)(&self.data);
                if lookup(self.image).is_some_and(|p| std::ptr::eq(p.as_ref(), self)) {
                    self.tip.set(Some(success));
                    SetTimer(self.image, TIP, 900, None);
                    let _ = InvalidateRect(self.dock, None, false);
                    self.show_tools();
                }
            }
            RESET => {
                self.opacity(100);
                self.resize(1.);
            }
            GHOST => self.ghost(true),
            CLOSE => {
                let _ = DestroyWindow(self.image);
            }
            _ => {}
        }
    }

    unsafe fn show_tools(&self) {
        if !IsWindowVisible(self.dock).as_bool()
            && IsWindowVisible(self.image).as_bool()
            && GetWindowLongW(self.image, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 == 0
        {
            let _ = self.arrange();
            let _ = ShowWindow(self.dock, SW_SHOWNOACTIVATE);
        }
    }

    unsafe fn hide_if_outside(&self) {
        let mut p = POINT::default();
        if self.tip.get().is_none() && GetCursorPos(&mut p).is_ok() {
            let hit = WindowFromPoint(p);
            // A transparent mat is click-through. Keep the dock open while the
            // pointer crosses it, then recheck even if no more mouse events arrive.
            let (mut image,mut dock)=(RECT::default(),RECT::default());
            if IsWindowVisible(self.dock).as_bool()
                && GetWindowRect(self.image,&mut image).is_ok()
                && GetWindowRect(self.dock,&mut dock).is_ok()
                && dock_bridge(image,dock,p) {
                let _=SetTimer(self.image,CHECK_DOCK,90,None);
                return;
            }
            if hit != self.image
                && hit != self.dock
                && !IsChild(self.dock, hit).as_bool()
                && !IsChild(self.dock, GetFocus()).as_bool()
            {
                let _ = ShowWindow(self.dock, SW_HIDE);
            }
        }
    }

    unsafe fn key(&self, key: usize) -> bool {
        match key {
            27 => self.activate(CLOSE),
            32 if GetFocus() == self.image => {
                let _ = ShowWindow(self.dock, SW_HIDE);
            }
            67 if GetKeyState(VK_CONTROL.0 as i32) < 0 => self.activate(COPY),
            9 => {
                self.show_tools();
                let current = GetDlgCtrlID(GetFocus());
                let back = GetKeyState(VK_SHIFT.0 as i32) < 0;
                let id = if (1..=CLOSE).contains(&current) {
                    (current - 1 + if back { -1 } else { 1 }).rem_euclid(CLOSE) + 1
                } else if back {
                    CLOSE
                } else {
                    1
                };
                if let Ok(b) = GetDlgItem(self.dock, id) {
                    let _ = SetFocus(b);
                }
            }
            13 if IsChild(self.dock, GetFocus()).as_bool() => {
                self.activate(GetDlgCtrlID(GetFocus()))
            }
            _ => return false,
        }
        true
    }

    unsafe fn mouse(&self, source: HWND, msg: u32, wp: WPARAM) -> bool {
        match msg {
            WM_MOUSEMOVE | WM_NCMOUSEMOVE => {
                let nonclient = msg == WM_NCMOUSEMOVE;
                if self.tracked.get() == (source, nonclient) {
                    return false;
                }
                self.show_tools();
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: if nonclient {
                        TME_LEAVE | TME_NONCLIENT
                    } else {
                        TME_LEAVE
                    },
                    hwndTrack: source,
                    ..Default::default()
                };
                if TrackMouseEvent(&mut track).is_ok() {
                    self.tracked.set((source, nonclient));
                }
                return false;
            }
            WM_MOUSELEAVE | WM_NCMOUSELEAVE => {
                if self.tracked.get() == (source, msg == WM_NCMOUSELEAVE) {
                    self.tracked.set((HWND::default(), false));
                }
                self.hide_if_outside();
                return false;
            }
            WM_MBUTTONDOWN => self.activate(CLOSE),
            WM_MOUSEWHEEL => {
                let delta = (wp.0 >> 16) as i16;
                if wp.0 & 8 != 0 {
                    self.opacity(self.alpha.get() + 8 * delta.signum() as i32);
                } else if delta != 0 {
                    let factor = if delta > 0 { 1.1 } else { 0.91 };
                    self.resize((self.zoom() * factor).clamp(0.25, 4.0));
                }
            }
            _ => return false,
        }
        true
    }
}

// Draw the native dock only when exposed. A cool top highlight and rounded
// region match the capture controls without a permanent renderer per pin.
unsafe fn dock_background(dc: HDC, r: &RECT, pressed: bool) {
    if crate::commands::LIGHT_UI.load(std::sync::atomic::Ordering::Relaxed){
        fill(dc,r,COLORREF(if pressed {0xe1dedb}else{0xfaf9f8}));
        return;
    }
    fill(dc, r, COLORREF(if pressed { 0x545250 } else { 0x242220 }));
    fill(
        dc,
        &RECT {
            bottom: r.top + 1,
            ..*r
        },
        COLORREF(0x837f7d),
    );
    fill(
        dc,
        &RECT {
            top: r.top + 1,
            bottom: r.top + 3,
            ..*r
        },
        COLORREF(0x363433),
    );
    fill(
        dc,
        &RECT {
            top: r.bottom - 1,
            ..*r
        },
        COLORREF(0x484644),
    );
}
unsafe extern "system" fn tools(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    owner: usize,
) -> LRESULT {
    let Some(pin) = lookup(HWND(owner as *mut _)) else {
        return DefSubclassProc(hwnd, msg, wp, lp);
    };
    if (msg == WM_KEYDOWN && pin.key(wp.0)) || pin.mouse(hwnd, msg, wp) {
        return LRESULT(0);
    }
    if id == 0 {
        let dpi = GetDpiForWindow(pin.image);
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r = RECT::default();
                if !dc.is_invalid() && GetClientRect(hwnd, &mut r).is_ok() {
                    dock_background(dc, &r, false);
                    r.right = px(58, dpi);
                    let label = match pin.tip.get() {
                        Some(true) => "已复制".to_owned(),
                        Some(false) => "复制失败".to_owned(),
                        None => format!("{:.0}%", pin.zoom() * 100.),
                    };
                    text(dc, r, &label, COLORREF(if crate::commands::LIGHT_UI.load(std::sync::atomic::Ordering::Relaxed){0x914c00}else{0xf8bd38}), px(12, dpi), DT_CENTER);
                }
                let _ = EndPaint(hwnd, &ps);
                return LRESULT(0);
            }
            WM_DRAWITEM if (1..=CLOSE as usize).contains(&wp.0) && lp.0 != 0 => {
                let item = &*(lp.0 as *const DRAWITEMSTRUCT);
                let down = item.itemState.0 & ODS_SELECTED.0 != 0;
                let dc = item.hDC;
                let r = item.rcItem;
                dock_background(dc, &r, down);
                let fg = match wp.0 as i32 {
                    id if crate::commands::LIGHT_UI.load(std::sync::atomic::Ordering::Relaxed)=>if id==CLOSE{0x3232c4}else{0x302e2c},
                    GHOST => 0x24bffb,
                    CLOSE => 0x9999ff,
                    _ => 0xfcfaf8,
                };
                text(
                    dc,
                    r,
                    BUTTONS[wp.0 - 1],
                    COLORREF(fg),
                    px(12, dpi),
                    DT_CENTER,
                );
                if item.itemState.0 & ODS_FOCUS.0 != 0 {
                    let _ = DrawFocusRect(dc, &r);
                }
                return LRESULT(1);
            }
            WM_COMMAND if wp.0 >> 16 == 0 => {
                pin.activate(wp.0 as i32);
                return LRESULT(0);
            }
            WM_CLOSE => {
                pin.activate(CLOSE);
                return LRESULT(0);
            }
            WM_NCHITTEST => return LRESULT(HTCLIENT as isize),
            _ => {}
        }
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

// Anchor the opposite edge. Corner drags follow the axis with the larger
// relative change, including when the pointer moves towards the anchor.
fn constrain(r: &mut RECT, edge: u32, w: u32, h: u32, initial: RECT) {
    let width = (r.right-r.left).max(1) as f64;
    let height = (r.bottom-r.top).max(1) as f64;
    let dx = (width - (initial.right-initial.left) as f64).abs()/w as f64;
    let dy = (height - (initial.bottom-initial.top) as f64).abs()/h as f64;
    let horizontal = matches!(edge,1|2) || (!matches!(edge,3|6) && dx>=dy);
    let scale = if horizontal {width/w as f64} else {height/h as f64};
    let (nw,nh) = scaled(w,h,scale.min(32767./w.max(h) as f64));
    if matches!(edge,1|4|7) {r.left=r.right-nw} else {r.right=r.left+nw}
    if matches!(edge,3..=5) {r.top=r.bottom-nh} else {r.bottom=r.top+nh}
}

#[test]
fn ratio_and_corner_anchor() {
    let start=RECT{left:-400,top:0,right:-200,bottom:100};
    for edge in 1..=8 {
        let mut r=RECT{left:-500,top:-10,..start};
        constrain(&mut r,edge,200,100,start);
        assert_eq!(r.right-r.left,2*(r.bottom-r.top));
        if edge==4 {assert_eq!((r.right,r.bottom),(-200,100));}
    }
}

unsafe fn border(hwnd: HWND, lp: LPARAM) -> u32 {
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() {
        return HTCLIENT;
    }
    let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
    let edge = px(4, GetDpiForWindow(hwnd))
        .min((r.right - r.left) / 4)
        .min((r.bottom - r.top) / 4);
    match (
        x < r.left + edge,
        x >= r.right - edge,
        y < r.top + edge,
        y >= r.bottom - edge,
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
    }
}

unsafe extern "system" fn handler(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        PICTURES.with(|m| m.borrow_mut().remove(&(hwnd.0 as usize)));
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    // The entire client area is artwork. Do not let Windows paint a sizing
    // frame on reactivation of this WS_THICKFRAME popup.
    if msg == WM_NCACTIVATE { return LRESULT(1); }
    if msg == WM_NCPAINT { return LRESULT(0); }
    if msg == WM_NCCALCSIZE {
        return LRESULT(0);
    }
    let Some(pin) = lookup(hwnd) else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    if (msg == WM_KEYDOWN && pin.key(wp.0)) || pin.mouse(hwnd, msg, wp) {
        return LRESULT(0);
    }
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r = RECT::default();
            if !dc.is_invalid()
                && GetClientRect(hwnd, &mut r).is_ok()
                && r.right > 0
                && r.bottom > 0
            {
                if !blit(dc, &pin.data, r.right, r.bottom) {
                    fill(dc, &r, COLORREF(0x2a170f));
                    text(
                        dc,
                        r,
                        "显示失败，Ctrl+C 复制原图",
                        COLORREF(0xffffff),
                        14,
                        DT_CENTER,
                    );
                }
            }
            let _ = EndPaint(hwnd, &ps);
        }
        WM_ENTERSIZEMOVE => {
            let mut r=RECT::default();
            if GetWindowRect(hwnd,&mut r).is_ok(){pin.sizing.set(r);}
        }
        WM_SIZING if lp.0!=0 && GetAsyncKeyState(VK_MENU.0 as i32)>=0 => {
            constrain(&mut *(lp.0 as *mut RECT),wp.0 as u32,pin.data.width,pin.data.height,pin.sizing.get());
            return LRESULT(1);
        }
        WM_NCHITTEST => return LRESULT(border(hwnd, lp) as isize),
        WM_LBUTTONDOWN => {
            let _ = SetFocus(hwnd);
            let mut p = POINT {
                x: lp.0 as i16 as i32,
                y: (lp.0 >> 16) as i16 as i32,
            };
            if ClientToScreen(hwnd, &mut p).as_bool() {
                let xy = p.x as u16 as usize | ((p.y as u16 as usize) << 16);
                return DefWindowProcW(
                    hwnd,
                    WM_NCLBUTTONDOWN,
                    WPARAM(HTCAPTION as usize),
                    LPARAM(xy as isize),
                );
            }
        }
        WM_TIMER if wp.0 == CHECK_DOCK => {
            let _=KillTimer(hwnd,CHECK_DOCK);
            pin.hide_if_outside();
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIP => {
            let _ = KillTimer(hwnd, TIP);
            pin.tip.set(None);
            let _ = InvalidateRect(pin.dock, None, false);
            pin.hide_if_outside();
        }
        WM_SHOWWINDOW => {
            super::paper::show(pin.paper.get(),wp.0!=0);
            return DefWindowProcW(hwnd,msg,wp,lp);
        }
        WM_SIZE | WM_MOVE | WM_DPICHANGED => {
            super::paper::place(hwnd,pin.paper.get());
            // Zoom is defined in physical pixels, even across monitors.
            if msg == WM_SIZE {
                let _ = InvalidateRect(hwnd, None, false);
            }
            if IsWindowVisible(pin.dock).as_bool() {
                let _ = pin.arrange();
            }
        }
        WM_GETMINMAXINFO if lp.0 != 0 => {
            let limits = &mut *(lp.0 as *mut MINMAXINFO);
            limits.ptMinTrackSize = POINT { x: 1, y: 1 };
            limits.ptMaxTrackSize = POINT { x: 32767, y: 32767 };
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

pub(crate) fn create(
    data: Arc<PinData>,
    origin: Option<(i32, i32)>,
    show: bool,
    copy: fn(&PinData) -> bool,
) -> Result<HWND> {
    if !supported(&data) {
        return Err(Error::from(E_INVALIDARG));
    }
    static READY: OnceLock<Result<()>> = OnceLock::new();
    unsafe {
        READY
            .get_or_init(|| {
                let class = WNDCLASSW {
                    lpfnWndProc: Some(handler),
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_SIZEALL)?,
                    ..Default::default()
                };
                if RegisterClassW(&class) == 0 {
                    return Err(Error::from_win32());
                }
                Ok(())
            })
            .clone()?;
        let (x, y) = origin.unwrap_or((0, 0));
        let image = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            CLASS,
            &HSTRING::from(format!("YeahShot 贴图 {}", data.id)),
            WS_POPUP | WS_THICKFRAME,
            x,
            y,
            64,
            64,
            None,
            None,
            None,
            None,
        )?;
        let init = (|| -> Result<()> {
            SetLayeredWindowAttributes(image, COLORREF(0), 255, LWA_ALPHA)?;
            let dock = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("STATIC"),
                w!("贴图工具栏"),
                WS_POPUP | WS_CLIPCHILDREN,
                0,
                0,
                1,
                1,
                image,
                None,
                None,
                None,
            )?;
            SetWindowSubclass(dock, Some(tools), 0, image.0 as usize).ok()?;
            for (i, name) in [
                "复制原图 (Ctrl+C)",
                "重置大小和透明度",
                "鼠标穿透，可从托盘恢复",
                "关闭贴图 (Esc / 中键)",
            ]
            .iter()
            .enumerate()
            {
                let id = i + 1;
                let button = CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("BUTTON"),
                    &HSTRING::from(*name),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                    0,
                    0,
                    0,
                    0,
                    dock,
                    HMENU(id as *mut _),
                    None,
                    None,
                )?;
                SetWindowSubclass(button, Some(tools), id, image.0 as usize).ok()?;
            }
            let (x, y, w, h) = if origin.is_some() {
                (x, y, data.width as i32, data.height as i32)
            } else {
                let area = work_area(image)?;
                let aw = area.right - area.left;
                let ah = area.bottom - area.top;
                let zoom = (aw.min(960) as f64 / data.width as f64)
                    .min((ah - 64).clamp(1, 720) as f64 / data.height as f64)
                    .min(1.);
                let (w, h) = scaled(data.width, data.height, zoom);
                (area.left + (aw - w) / 2, area.top + (ah - h) / 2, w, h)
            };
            let pin = Rc::new(Picture {
                paper:Cell::new(HWND::default()),
                sizing:Cell::new(RECT::default()),
                data,
                image,
                dock,
                copy,
                alpha: Cell::new(100),
                dock_dpi: Cell::new(0),
                tracked: Cell::new((HWND::default(), false)),
                tip: Cell::new(None),
            });
            PICTURES.with(|m| m.borrow_mut().insert(image.0 as usize, pin.clone()));
            SetWindowPos(
                image,
                None,
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            )?;
            pin.arrange()?;
            if show {
                let _ = ShowWindow(image, SW_SHOW);
                pin.paper.set(super::paper::create(image,Some(&pin.data)));
                let _ = SetFocus(image);
            }
            Ok(())
        })();
        if let Err(e) = init {
            let _ = DestroyWindow(image);
            return Err(e);
        }
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(w: u32, h: u32) -> PinData {
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&[x as u8, y as u8, ((x * 3 + y) % 256) as u8, 255]);
            }
        }
        PinData {
            corner_radius:0, tack:None,
            id: "test".into(),
            kind: PinKind::Image,
            width: w,
            height: h,
            rgba,
            blocks: vec![],
            translations: HashMap::new(),
            color_info: None,
        }
    }

    #[test]
    fn native_eligibility_and_dock() {
        let mut p = fixture(3, 2);
        assert!(supported(&p));
        p.kind = PinKind::Translate;
        assert!(!supported(&p));
        p.kind = PinKind::Image;
        p.rgba[7] = 250;
        assert!(!supported(&p));
        p.rgba[7] = 255;
        p.rgba.pop();
        assert!(!supported(&p));
        p.width = u32::MAX;
        assert!(!supported(&p));
        let work = RECT {
            left: -1920,
            top: -30,
            right: 0,
            bottom: 1050,
        };
        for dpi in [96, 120, 144, 192, 240, 288] {
            for top in [-30, 0, 200, 749] {
                let r = RECT {
                    left: -100,
                    right: -10,
                    top,
                    bottom: top + 300,
                };
                let d = dock_bounds(r, work, dpi,true);
                assert!(d.bottom <= r.top-40 || d.top>=r.bottom+12 || d.left>=r.right+12 || d.right<=r.left-12);
                if d.bottom<=r.top{assert!(dock_bridge(r,d,POINT{x:d.left+5,y:d.bottom+3}));}
                assert!(
                    d.left >= work.left
                        && d.right <= work.right
                        && d.top >= work.top
                        && d.bottom <= work.bottom
                );
                assert!(
                    d.bottom <= r.top
                        || d.top >= r.bottom
                        || d.left >= r.right
                        || d.right <= r.left
                );
            }
        }
    }

    #[test]
    fn exact_gdi_pixels_and_original_ownership() -> Result<()> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            assert!(!dc.is_invalid());
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 127,
                    biHeight: -65,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut ptr = std::ptr::null_mut();
            let bm = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut ptr, None, 0)?;
            let old = SelectObject(dc, bm);
            for (w, h) in [(1, 1), (13, 7), (127, 65)] {
                let p = fixture(w, h);
                assert!(blit(dc, &p, w as i32, h as i32));
                GdiFlush().ok()?;
                let pixels = std::slice::from_raw_parts(ptr as *const u8, 127 * 65 * 4);
                for (i, src) in p.rgba.chunks_exact(4).enumerate() {
                    let j = 4 * (i / w as usize * 127 + i % w as usize);
                    assert_eq!(&pixels[j..j + 3], &[src[2], src[1], src[0]]);
                }
            }
            SelectObject(dc, old);
            DeleteObject(bm).ok()?;
            DeleteDC(dc).ok()?;
        }
        Ok(())
    }

    #[test]
    fn frame_activation_and_outer_hit_testing() -> Result<()> {
        let hwnd = create(Arc::new(fixture(320,180)),Some((-30100,-30200)),false, |_| false)?;
        unsafe {
            let pin = lookup(hwnd).unwrap();
            let rim = super::super::paper::create(hwnd, Some(&pin.data));
            pin.paper.set(rim);
            let mut r = RECT::default();
            GetWindowRect(hwnd, &mut r)?;
            for active in [0,1,0,1] {
                assert_eq!(SendMessageW(hwnd, WM_NCACTIVATE, WPARAM(active), LPARAM(0)).0, 1);
                assert_eq!(SendMessageW(hwnd, WM_NCPAINT, WPARAM(1), LPARAM(0)).0, 0);
                let mut client = RECT::default();
                GetClientRect(hwnd, &mut client)?;
                assert_eq!((client.right, client.bottom), (320, 180));
            }
            for (offset, expected) in [(-12, HTCAPTION), (-23, HTTOP)] {
                let point = (r.left + 100) as u16 as usize
                    | (((r.top + offset) as u16 as usize) << 16);
                assert_eq!(SendMessageW(rim, WM_NCHITTEST, WPARAM(0), LPARAM(point as isize)).0,
                    expected as isize);
            }
            for transparent in [true, false] {
                pin.ghost(transparent);
                let style = GetWindowLongW(rim, GWL_EXSTYLE) as u32;
                assert_eq!(style & WS_EX_TRANSPARENT.0 != 0, transparent);
            }
            DestroyWindow(hwnd)?;
        }
        Ok(())
    }

    #[test]
    fn hidden_zoom_copy_ghost_restore_and_close() -> Result<()> {
        thread_local! {static COPIED:Cell<usize> = const{Cell::new(0)};}
        let p = Arc::new(fixture(317, 123));
        let weak = Arc::downgrade(&p);
        let original = p.rgba.as_ptr() as usize;
        let h = create(p, Some((77, 88)), false, |src| {
            COPIED.with(|v| v.set(src.rgba.as_ptr() as usize));
            true
        })?;
        let pin = lookup(h).unwrap();
        let dock = pin.dock;
        unsafe {
            let mut r = RECT::default();
            GetClientRect(h, &mut r)?;
            assert_eq!((r.right, r.bottom), (317, 123));
            let button = |id| GetDlgItem(dock, id).unwrap();
            let press = |id| {
                SendMessageW(button(id), BM_CLICK, WPARAM(0), LPARAM(0));
            };
            for _ in 0..18 {
                SendMessageW(h, WM_MOUSEWHEEL, WPARAM(120 << 16), LPARAM(0));
            }
            assert_eq!(pin.zoom(), 4.);
            SendMessageW(
                h,
                WM_MOUSEWHEEL,
                WPARAM(((-120i16 as u16 as usize) << 16) | 8),
                LPARAM(0),
            );
            assert_eq!(pin.alpha.get(), 92);
            press(COPY);
            COPIED.with(|value| assert_eq!(value.get(), original));
            assert_eq!(pin.tip.get(), Some(true));
            press(RESET);
            assert_eq!(pin.zoom(), 1.);
            assert_eq!(pin.alpha.get(), 100);
            press(GHOST);
            let ignored = || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0;
            assert!(ignored());
            restore_all();
            assert!(!ignored());
            press(CLOSE);
            assert!(!IsWindow(h).as_bool() && !IsWindow(dock).as_bool());
            assert!(lookup(h).is_none());
            drop(pin);
            assert!(weak.upgrade().is_none());
            for msg in [WM_CLOSE, WM_MBUTTONDOWN, WM_KEYDOWN] {
                let h = create(Arc::new(fixture(41, 80)), None, false, |_| false)?;
                SendMessageW(h, msg, WPARAM(27), LPARAM(0));
                assert!(!IsWindow(h).as_bool());
            }
        }
        Ok(())
    }
}

pub(crate) fn visibility(show: Option<bool>) -> usize {
    PICTURES.with(|m| {
        let images: Vec<_> = m.borrow().values().map(|p| p.image).collect();
        if let Some(show) = show {
            for hwnd in &images {
                unsafe {
                    if !show {
                        if let Some(p) = lookup(*hwnd) {
                            let _ = ShowWindow(p.dock, SW_HIDE);
                        }
                    }
                    let _ = ShowWindow(*hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
                }
            }
        }
        images.len()
    })
}
