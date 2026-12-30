//! Modeless, UI-thread-only popup. No WebView or background render loop.
use super::{commands, AppHandle, AppState, Manager, SeqCst, HIDDEN};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::OnceLock,
};
use windows::{
    core::{w, Error, Result},
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::*,
        },
        UI::{
            Controls::WM_MOUSELEAVE,
            HiDpi::*,
            Input::KeyboardAndMouse::{
                GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
                TRACKMOUSEEVENT,
            },
            WindowsAndMessaging::*,
        },
    },
};

const WIDTH: f32 = 304.;
type Rect = D2D_RECT_F;
fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
struct Item {
    action: &'static str,
    label: &'static str,
    icon: &'static str,
    hint: String,
    area: Rect,
}
struct Layout {
    items: Vec<Item>,
    height: f32,
}
impl Layout {
    fn new(k: &crate::storage::HotkeySettings, gif: bool, pins: bool, hidden: bool) -> Self {
        let mut items = Vec::new();
        let mut add = |action, label, icon, hint: &str, area| {
            items.push(Item {
                action,
                label,
                icon,
                hint: hint.to_owned(),
                area,
            })
        };
        add("canvas", "打开主界面", "", "", rect(200., 16., 92., 32.));
        for (i, (a, l, g, h)) in [
            (
                "screenshot",
                "截图",
                "\u{e8c6}",
                k.screenshot_capture.as_str(),
            ),
            (
                "translate",
                "截屏翻译",
                "\u{f2b7}",
                k.translate_capture.as_str(),
            ),
            ("ocr", "提取文字", "\u{e8d2}", "OCR"),
            (
                "workbench",
                "翻译剪贴板",
                "\u{e77f}",
                k.clipboard_translate.as_str(),
            ),
            (
                "color_picker",
                "屏幕取色",
                "\u{ef3c}",
                k.color_picker.as_str(),
            ),
            ("delay", "延时截图", "\u{e916}", "3s"),
        ]
        .iter()
        .enumerate()
        {
            add(
                *a,
                *l,
                *g,
                h,
                rect(
                    12. + (i % 3) as f32 * 95.,
                    64. + (i / 3) as f32 * 82.,
                    90.,
                    76.,
                ),
            );
        }
        for (i, (a, l, g)) in [
            ("history", "历史记录", "\u{e81c}"),
            ("home", "工作台", "\u{e80a}"),
            ("clipboard", "剪贴板", "\u{e8c8}"),
        ]
        .into_iter()
        .enumerate()
        {
            add(a, l, g, "", rect(12. + 95. * i as f32, 232., 90., 34.));
        }
        add(
            "board",
            "画板",
            "\u{e8b9}",
            k.board_toggle.as_str(),
            rect(12., 274., 280., 34.),
        );
        let mut y = 316.;
        if commands::controls::tracing() {
            add("board-restore","恢复画板交互","\u{e7c9}","",rect(12.,y,280.,32.));
            y+=40.;
        }
        if gif {
            add("gif-controls", "找回并暂停", "\u{e7c4}", "", rect(12., y, 137., 32.));
            add("gif", "停止 GIF 录制", "\u{e71a}", "", rect(155., y, 137., 32.));
            y += 40.;
        }
        if pins {
            add(
                "pins",
                if hidden {
                    "显示全部贴图"
                } else {
                    "隐藏全部贴图"
                },
                "\u{e718}",
                "",
                rect(12., y, 137., 32.),
            );
            add(
                "restore",
                "恢复交互",
                "\u{e7c9}",
                "",
                rect(155., y, 137., 32.),
            );
            y += 40.;
        }
        add(
            "private",
            "无痕模式",
            "\u{ed1a}",
            "",
            rect(12., y, 280., 38.),
        );
        y += 48.;
        for (i, (a, l, g)) in [
            ("folder", "截图目录", "\u{e838}"),
            ("general", "偏好设置", "\u{e713}"),
            ("quit", "退出", "\u{e7e8}"),
        ]
        .into_iter()
        .enumerate()
        {
            add(a, l, g, "", rect(12. + 95. * i as f32, y, 90., 32.));
        }
        Self {
            items,
            height: y + 44.,
        }
    }
    fn hit(&self, x: f32, y: f32) -> Option<usize> {
        self.items.iter().position(|i| {
            x >= i.area.left && x < i.area.right && y >= i.area.top && y < i.area.bottom
        })
    }
}

struct Buffer {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    size: SIZE,
}
impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp);
            let _ = DeleteDC(self.dc);
        }
    }
}
impl Buffer {
    unsafe fn new(size: SIZE) -> Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err(Error::from_win32());
        }
        let mut bits = std::ptr::null_mut();
        let bmp = match CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) => b,
            Err(e) => {
                let _ = DeleteDC(dc);
                return Err(e);
            }
        };
        let old = SelectObject(dc, bmp);
        let buffer = Self {
            dc,
            bmp,
            old,
            bits: bits.cast(),
            size,
        };
        if bits.is_null() || old.is_invalid() {
            return Err(Error::from_win32());
        }
        Ok(buffer)
    }
    // Only the four small corner regions need masking.
    unsafe fn round(&self, r: f32) {
        let w = self.size.cx as usize;
        let h = self.size.cy as usize;
        for y in 0..r.ceil() as usize {
            for x in 0..r.ceil() as usize {
                let a = (r + 0.5 - (r - x as f32 - 0.5).hypot(r - y as f32 - 0.5)).clamp(0., 1.);
                if a >= 1. {
                    continue;
                }
                for j in [y, h - 1 - y] {
                    for i in [x, w - 1 - x] {
                        let p = self.bits.add((j * w + i) * 4);
                        for k in 0..4 {
                            *p.add(k) = (*p.add(k) as f32 * a) as u8;
                        }
                    }
                }
            }
        }
    }
}
fn color(c: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((c >> 16) & 255) as f32 / 255.,
        g: ((c >> 8) & 255) as f32 / 255.,
        b: (c & 255) as f32 / 255.,
        a,
    }
}
fn format() -> D2D1_PIXEL_FORMAT {
    D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
    }
}
unsafe fn bitmap(rt: &ID2D1RenderTarget, mut img: image::RgbaImage) -> Result<ID2D1Bitmap> {
    for p in img.pixels_mut() {
        p.0.swap(0, 2);
        for k in 0..3 {
            p[k] = (p[k] as u16 * p[3] as u16 / 255) as u8
        }
    }
    rt.CreateBitmap(
        D2D_SIZE_U {
            width: img.width(),
            height: img.height(),
        },
        Some(img.as_ptr().cast()),
        img.width() * 4,
        &D2D1_BITMAP_PROPERTIES {
            pixelFormat: format(),
            dpiX: 96.,
            dpiY: 96.,
        },
    )
}
struct Canvas {
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    fonts: Vec<IDWriteTextFormat>,
    logo: ID2D1Bitmap,
    glass: Option<ID2D1Bitmap>,
    buf: Buffer,
    scale: f32,
    light: bool,
}
impl Canvas {
    unsafe fn new(
        size: SIZE,
        scale: f32,
        light: bool,
        bg: Option<image::RgbaImage>,
    ) -> Result<Self> {
        let buf = Buffer::new(size)?;
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let rt = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: format(),
            dpiX: 96. * scale,
            dpiY: 96. * scale,
            ..Default::default()
        })?;
        rt.BindDC(
            buf.dc,
            &RECT {
                left: 0,
                top: 0,
                right: size.cx,
                bottom: size.cy,
            },
        )?;
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let brush = rt.CreateSolidColorBrush(&color(0, 1.), None)?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut fonts = Vec::new();
        for (i, size) in [12., 11., 16., 19., 14., 10.].into_iter().enumerate() {
            let family = match i {
                2 => w!("Segoe UI"),
                3 | 4 => w!("Segoe MDL2 Assets"),
                _ => w!("Microsoft YaHei UI"),
            };
            let font = dw.CreateTextFormat(
                family,
                None,
                if i == 2 {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_NORMAL
                },
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )?;
            font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            font.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            fonts.push(font);
        }
        let logo = bitmap(
            &rt,
            image::load_from_memory(if light {
                include_bytes!("../../icons/128x128-light.png")
            } else {
                include_bytes!("../../icons/128x128.png")
            })
            .expect("bundled icon")
            .into_rgba8(),
        )?;
        let glass = bg.and_then(|b| bitmap(&rt, image::imageops::blur(&b, 5. * scale)).ok());
        Ok(Self {
            rt,
            brush,
            fonts,
            logo,
            glass,
            buf,
            scale,
            light,
        })
    }
    unsafe fn text(&self, t: &str, font: usize, r: Rect, c: u32, center: bool) {
        let f = &self.fonts[font];
        let _ = f.SetTextAlignment(if center {
            DWRITE_TEXT_ALIGNMENT_CENTER
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        });
        self.brush.SetColor(&color(c, 1.));
        self.rt.DrawText(
            &t.encode_utf16().collect::<Vec<_>>(),
            f,
            &r,
            &self.brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    unsafe fn pill(&self, r: Rect, radius: f32, c: u32, a: f32, border: f32) {
        let shape = D2D1_ROUNDED_RECT {
            rect: r,
            radiusX: radius,
            radiusY: radius,
        };
        self.brush.SetColor(&color(c, a));
        self.rt.FillRoundedRectangle(&shape, &self.brush);
        if border > 0. {
            self.brush.SetColor(&color(c, border));
            self.rt.DrawRoundedRectangle(&shape, &self.brush, 1., None);
        }
    }

    unsafe fn draw(
        &self,
        layout: &Layout,
        hot: Option<usize>,
        down: Option<usize>,
        private: bool,
    ) -> Result<()> {
        let (bg, fg, muted, sky, red) = if self.light {
            (0xf9fafb, 0x191c1f, 0x55595f, 0x00699e, 0xb92339)
        } else {
            (0x202123, 0xf3f4f6, 0xaaadb2, 0x7ddcff, 0xff96a5)
        };
        let full = rect(0., 0., WIDTH, layout.height);
        self.rt.BeginDraw();
        self.rt.Clear(Some(&color(bg, 1.)));
        if let Some(b) = &self.glass {
            self.rt.DrawBitmap(
                b,
                Some(&full),
                if self.light { 0.12 } else { 0.11 },
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        self.pill(
            rect(0.5, 0.5, WIDTH - 1., layout.height - 1.),
            16.,
            fg,
            0.,
            0.17,
        );
        self.rt.DrawBitmap(
            &self.logo,
            Some(&rect(13., 15., 35., 35.)),
            1.,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
        self.text("YeahShot", 2, rect(56., 12., 140., 21.), fg, false);
        self.text(
            if private {
                "无痕模式 · 不留记录"
            } else {
                "就绪"
            },
            1,
            rect(56., 33., 140., 18.),
            if private { sky } else { muted },
            false,
        );
        for (i, item) in layout.items.iter().enumerate() {
            let r = item.area;
            let x = r.left;
            let y = r.top;
            let h = r.bottom - y;
            let focused = hot == Some(i);
            let danger = item.action == "gif" || item.action == "quit" && focused;
            let accent = if danger { red } else { sky };
            let highlighted = focused || i == 0 || danger;
            let a = if focused && hot == down {
                0.32
            } else if focused {
                0.20
            } else if i == 0 {
                0.14
            } else if item.action == "private" {
                0.0
            } else if self.light {
                0.04
            } else {
                0.065
            };
            self.pill(
                r,
                10.,
                if highlighted { accent } else { fg },
                a,
                if highlighted { 0.5 } else { 0.105 },
            );
            let ink = if highlighted { accent } else { fg };
            if i == 0 {
                self.text(item.label, 0, r, ink, true);
            } else if i <= 6 {
                self.text(item.icon, 3, rect(x, y + 6., 90., 24.), sky, true);
                self.text(item.label, 0, rect(x, y + 31., 90., 20.), fg, true);
                self.text(
                    &item.hint,
                    if item.hint.len() > 11 { 5 } else { 1 },
                    rect(x + 2., y + 51., 86., 18.),
                    muted,
                    true,
                );
            } else if item.action == "board" {
                self.text(item.icon, 4, rect(x + 12., y, 20., h), sky, true);
                self.text(item.label, 0, rect(x + 38., y, 110., h), ink, false);
                if !item.hint.is_empty() {
                    self.text(&item.hint, 1, rect(x + 160., y, 108., h), muted, false);
                }
            } else if item.action == "private" {
                self.text(item.icon, 4, rect(x + 5., y, 22., h), ink, true);
                self.text(item.label, 0, rect(x + 32., y, 120., h), ink, false);
                self.pill(
                    rect(246., y + 9., 38., 20.),
                    10.,
                    if private { 0x039de0 } else { fg },
                    if private { 1. } else { 0.25 },
                    0.,
                );
                self.pill(
                    rect(if private { 266. } else { 248. }, y + 11., 16., 16.),
                    8.,
                    0xffffff,
                    1.,
                    0.,
                );
            } else {
                let text_width = item.label.chars().count() as f32 * 12.;
                let start = (x + r.right - text_width - 20.) / 2.;
                self.text(item.icon, 4, rect(start, y, 17., h), ink, true);
                self.text(
                    item.label,
                    0,
                    rect(start + 19., y, text_width + 3., h),
                    ink,
                    true,
                );
            }
        }
        self.rt.EndDraw(None, None)?;
        self.buf.round(16. * self.scale);
        Ok(())
    }
    unsafe fn present(&self, hwnd: HWND, pos: POINT) -> Result<()> {
        let blend = BLENDFUNCTION {
            BlendOp: 0,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: 1,
        };
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&pos),
            Some(&self.buf.size),
            self.buf.dc,
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    }
}
struct Menu {
    hwnd: HWND,
    pos: POINT,
    canvas: Canvas,
    layout: Layout,
    hot: Cell<Option<usize>>,
    pressed: Cell<Option<usize>>,
    private: Cell<bool>,
    action: Box<dyn Fn(&'static str)>,
}
thread_local! {static CURRENT:RefCell<Option<Rc<Menu>>>=const{RefCell::new(None)};}
impl Menu {
    unsafe fn paint(&self) -> Result<()> {
        self.canvas.draw(
            &self.layout,
            self.hot.get(),
            self.pressed.get(),
            self.private.get(),
        )?;
        self.canvas.present(self.hwnd, self.pos)
    }
    unsafe fn activate(&self, index: usize) {
        let action = self.layout.items[index].action;
        if action == "private" {
            self.private.set(!self.private.get());
            let _ = self.paint();
        } else {
            let _ = DestroyWindow(self.hwnd);
        }
        (self.action)(action)
    }
}
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(m) = CURRENT
        .with(|c| c.borrow().clone())
        .filter(|m| m.hwnd == hwnd)
    else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    let hit = || {
        m.layout.hit(
            lp.0 as i16 as f32 / m.canvas.scale,
            (lp.0 >> 16) as i16 as f32 / m.canvas.scale,
        )
    };
    match msg {
        WM_NCDESTROY => {
            CURRENT.with(|c| c.borrow_mut().take());
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_CLOSE | WM_RBUTTONUP | WM_DISPLAYCHANGE | WM_DPICHANGED => {
            let _ = DestroyWindow(hwnd);
        }
        WM_KILLFOCUS => {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                ..Default::default()
            };
            let _ = TrackMouseEvent(&mut track);
            let next = hit();
            if m.hot.replace(next) != next {
                let _ = m.paint();
            }
        }
        WM_MOUSELEAVE => {
            if m.hot.take().is_some() {
                let _ = m.paint();
            }
        }
        WM_LBUTTONDOWN => {
            let i = hit();
            m.hot.set(i);
            m.pressed.set(i);
            if i.is_some() {
                let _ = SetCapture(hwnd);
            }
            let _ = m.paint();
        }
        WM_CAPTURECHANGED => {
            if m.pressed.take().is_some() {
                let _ = m.paint();
            }
        }
        WM_LBUTTONUP => {
            if let Some(i) = m.pressed.take() {
                let _ = ReleaseCapture();
                if hit() == Some(i) {
                    m.activate(i)
                } else {
                    let _ = m.paint();
                }
            }
        }
        WM_KEYDOWN => {
            let key = wp.0;
            match key {
                27 => {
                    let _ = DestroyWindow(hwnd);
                }
                13 | 32 => {
                    if lp.0 & (1 << 30) == 0 {
                        if let Some(i) = m.hot.get() {
                            m.activate(i)
                        }
                    }
                }
                9 | 37..=40 => {
                    let n = m.layout.items.len();
                    let backward = key == 37 || key == 38 || key == 9 && GetKeyState(16) < 0;
                    let next = match m.hot.get() {
                        None => {
                            if backward {
                                n - 1
                            } else {
                                0
                            }
                        }
                        Some(i) => {
                            if backward {
                                (i + n - 1) % n
                            } else {
                                (i + 1) % n
                            }
                        }
                    };
                    m.hot.set(Some(next));
                    let _ = m.paint();
                }
                _ => return DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

unsafe fn create(
    pos: POINT,
    canvas: Canvas,
    layout: Layout,
    private: bool,
    action: Box<dyn Fn(&'static str)>,
) -> Result<HWND> {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    let class = w!("YeahShotNativeTray");
    if !REGISTERED.get_or_init(|| {
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            ..Default::default()
        }) != 0
    }) {
        return Err(Error::from_win32());
    }
    let size = canvas.buf.size;
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW,
        class,
        w!("YeahShot"),
        WS_POPUP,
        pos.x,
        pos.y,
        size.cx,
        size.cy,
        None,
        None,
        None,
        None,
    )?;
    let menu = Rc::new(Menu {
        hwnd,
        pos,
        layout,
        canvas,
        private: Cell::new(private),
        hot: Cell::new(None),
        pressed: Cell::new(None),
        action,
    });
    if let Err(e) = menu.paint() {
        let _ = DestroyWindow(hwnd);
        return Err(e);
    }
    CURRENT.with(|c| *c.borrow_mut() = Some(menu));
    Ok(hwnd)
}

pub(crate) fn light_theme() -> bool {
    match std::fs::read_to_string(crate::storage::app_data_root().join("tray-theme")).as_deref() {
        Ok("light") => true,
        Ok("dark") => false,
        _ => windows_registry::CURRENT_USER
            .open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            .and_then(|k| k.get_u32("AppsUseLightTheme"))
            .map(|v| v != 0)
            .unwrap_or_else(|_| commands::LIGHT_UI.load(SeqCst)),
    }
}

pub(super) fn refresh_private(value: bool) {
    if let Some(m) = CURRENT.with(|c| c.borrow().clone()) {
        if m.private.replace(value) != value {
            unsafe {
                let _ = m.paint();
            }
        }
    }
}

pub(super) fn show(app: &AppHandle) -> Result<()> {
    let state = app.state::<AppState>();
    let pins = crate::pin::picture::visibility(None) + crate::pin::card::visibility(None) > 0
        || !state.pins.read().is_empty();
    let (keys, private) = {
        let s = state.settings.read();
        (s.hotkeys.clone(), s.incognito_mode)
    };
    let layout = Layout::new(
        &keys,
        commands::gif_active(&state),
        pins,
        HIDDEN.load(SeqCst),
    );
    unsafe {
        if let Some(prev) = CURRENT.with(|c| c.borrow().clone()) {
            let _ = DestroyWindow(prev.hwnd);
        }
        let mut pt = POINT::default();
        GetCursorPos(&mut pt)?;
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(monitor, &mut info).ok()?;
        let area = info.rcWork;
        let (mut dpi, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        let scale = (dpi as f32 / 96.)
            .clamp(1., 5.)
            .min((area.right - area.left) as f32 / WIDTH)
            .min((area.bottom - area.top) as f32 / layout.height);
        if scale < 0.5 {
            return Err(Error::from_win32());
        }
        let size = SIZE {
            cx: (WIDTH * scale).round() as i32,
            cy: (layout.height * scale).round() as i32,
        };
        let gap = (8. * scale) as i32;
        let top = if pt.y - gap - size.cy >= area.top {
            pt.y - gap - size.cy
        } else {
            pt.y + gap
        };
        let pos = POINT {
            x: (pt.x - size.cx / 2).clamp(area.left, area.right - size.cx),
            y: top.clamp(area.top, area.bottom - size.cy),
        };
        let bg = if *state.runtime_glass_tier.read() == "L2" {
            let (w, h) = (size.cx as u32, size.cy as u32);
            crate::capture::backdrop_pixels(pos.x, pos.y, w, h)
                .ok()
                .and_then(|v| image::RgbaImage::from_raw(w.div_ceil(4), h.div_ceil(4), v))
        } else {
            None
        };
        let canvas = Canvas::new(size, scale, light_theme(), bg)?;
        let a = app.clone();
        let hwnd = create(
            pos,
            canvas,
            layout,
            private,
            Box::new(move |key| super::run_action(&a, key)),
        )?;
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn draw_and_route() {
        unsafe {
            for (light, scale, extras) in [
                (false, 1., false),
                (true, 1.5, false),
                (false, 2., true),
                (true, 1.25, true),
            ] {
                let l = Layout::new(&Default::default(), extras, extras, false);
                assert_eq!(l.items.len(), if extras { 19 } else { 15 });
                assert_eq!(l.items.iter().any(|i|i.action=="gif-controls"), extras);
                assert_eq!(l.items.iter().any(|i|i.action=="gif"), extras);
                assert_eq!(l.hit(0., 0.), None);
                let private_y = l
                    .items
                    .iter()
                    .find(|i| i.action == "private")
                    .unwrap()
                    .area
                    .top
                    + 10.;
                for (i, t) in l.items.iter().enumerate() {
                    assert_eq!(l.hit(t.area.left + 5., t.area.top + 5.), Some(i))
                }
                let size = SIZE {
                    cx: (WIDTH * scale) as i32,
                    cy: (l.height * scale) as i32,
                };
                let c = Canvas::new(
                    size,
                    scale,
                    light,
                    Some(image::RgbaImage::from_pixel(
                        80,
                        120,
                        image::Rgba([60, 130, 210, 255]),
                    )),
                )
                .unwrap();
                let events = Rc::new(RefCell::new(vec![]));
                let e = events.clone();
                let hwnd = create(
                    POINT {
                        x: -20000,
                        y: -20000,
                    },
                    c,
                    l,
                    false,
                    Box::new(move |key| e.borrow_mut().push(key)),
                )
                .unwrap();
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                assert!(IsWindowVisible(hwnd).as_bool());
                let click = |x: f32, y: f32| {
                    let lp = LPARAM(((y * scale) as isize) << 16 | (x * scale) as isize);
                    for msg in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
                        SendMessageW(hwnd, msg, WPARAM(0), lp);
                    }
                };
                if extras {
                    click(40., private_y);
                    assert_eq!(*events.borrow(), vec!["private"]);
                }
                SendMessageW(hwnd, WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
                CURRENT.with(|m| {
                    let m = m.borrow();
                    let c = &m.as_ref().unwrap().canvas;
                    let mut pixels =
                        std::slice::from_raw_parts(c.buf.bits, (size.cx * size.cy * 4) as usize)
                            .to_vec();
                    for p in pixels.chunks_exact_mut(4) {
                        p.swap(0, 2);
                    }
                    assert_eq!(pixels[3], 0);
                    if let Ok(path) = std::env::var("YS_TRAY_PREVIEW") {
                        image::save_buffer(
                            format!("{path}-{light}-{extras}.png"),
                            &pixels,
                            size.cx as u32,
                            size.cy as u32,
                            image::ColorType::Rgba8,
                        )
                        .unwrap();
                    }
                });
                if extras {
                    click(30., 90.);
                    assert_eq!(*events.borrow(), vec!["private", "screenshot"]);
                } else if light {
                    SendMessageW(hwnd, WM_KEYDOWN, WPARAM(27), LPARAM(0));
                    assert!(events.borrow().is_empty());
                } else {
                    for key in [9, 9, 13] {
                        SendMessageW(hwnd, WM_KEYDOWN, WPARAM(key), LPARAM(0));
                    }
                    assert_eq!(*events.borrow(), vec!["screenshot"]);
                }
                assert!(CURRENT.with(|m| m.borrow().is_none()));
            }
        }
    }
}
