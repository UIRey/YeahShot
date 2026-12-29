//! Four owned alpha strips with interactive rims. Costs scale with the perimeter and no
//! decoration surface ever covers a captured pixel, even while resizing.
use super::PinData;
use std::rc::Rc;
use std::{cell::RefCell, collections::HashMap, time::Instant};
use windows::{
    core::{w, PCWSTR},
    Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*},
};
const CLASS: PCWSTR = w!("YeahShot.Rim.v2");
const PAD: i32 = 26;
const TOP: i32 = 54;
const BOTTOM: i32 = 38;
const END: u32 = 600;
#[derive(Clone)]
struct Rim {
    frost: Rc<Vec<u8>>,
    owner: HWND,
    edges: [HWND; 4],
    color: Option<u32>,
    start: Instant,
    animated: bool,
    alpha: u8,
    width: i32,
    height: i32,
}
thread_local! {static RIMS:RefCell<HashMap<usize,Rim>>=RefCell::new(HashMap::new());}
fn style(h: HWND) -> Option<Rim> {
    RIMS.with(|m| m.borrow().get(&(h.0 as usize)).cloned())
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
// Premultiplied BGRA for UpdateLayeredWindow.
fn pixel(rgb: u32, a: f32) -> u32 {
    let a = (a.clamp(0., 1.) * 255. + 0.5) as u32;
    let c = |s: u32| (((rgb >> s) & 255) * a + 127) / 255;
    a << 24 | c(16) << 16 | c(8) << 8 | c(0)
}
fn over(dst: u32, src: u32) -> u32 {
    let inv = 255 - (src >> 24);
    let c = |s: u32| ((((dst >> s) & 255) * inv + 127) / 255 + ((src >> s) & 255)).min(255);
    c(24) << 24 | c(16) << 16 | c(8) << 8 | c(0)
}
fn gradient(rgb: u32, k: f32, shine: f32) -> u32 {
    let c = |s: u32| (((rgb >> s) & 255) as f32 * k + shine).clamp(0., 255.) as u32;
    c(16) << 16 | c(8) << 8 | c(0)
}
// Inverse rotation into the pin's local coordinates, with the tip at (0,0).
fn tack(dst: u32, x: f32, y: f32, rgb: u32, t: f32) -> u32 {
    let fly = 1. - smooth((t - 70.) / 360.);
    let spring = ((t - 430.) / 155.).clamp(0., 1.);
    let bounce = (spring * std::f32::consts::PI).sin() * 2.5;
    let x = x + 4. - fly * 24.;
    let y = y + 5. + fly * 17. + bounce;
    let fade = smooth((t - 70.) / 94.);
    let mut p = over(
        dst,
        pixel(
            0,
            fade * 0.36 * smooth(1. - ((x + 4.) / 15.).hypot((y + 6.) / 7.)),
        ),
    );
    let u = 0.9063 * x + 0.4226 * y;
    let v = -0.4226 * x + 0.9063 * y;
    let mut layer = |c, d: f32| {
        p = over(p, pixel(c, fade * (0.5 - d).clamp(0., 1.)));
    };
    // Steel point, flared foot, tapered grip and a raised cap.
    layer(
        if u < 0. { 0x595e64 } else { 0xe1e4e6 },
        (u.abs() - 1.).max(v).max(-v - 9.),
    );
    let ellipse = |cy: f32, rx: f32, ry: f32| ((u / rx).hypot((v - cy) / ry) - 1.) * ry;
    layer(gradient(rgb, 0.5, 0.), ellipse(-9., 10., 5.));
    layer(
        gradient(rgb, 0.89 - u * 0.025, 18.),
        ellipse(-10.6, 10., 5.),
    );
    let waist = 4. + 2.8 * smooth((v + 16.) / 6.);
    let gloss = smooth(1. - (u + 2.).abs() / 2.8);
    layer(
        gradient(rgb, 0.78 - u * 0.048, gloss * 82.),
        (u.abs() - waist).max(v + 10.).max(-v - 24.),
    );
    layer(gradient(rgb, 0.60, 0.), ellipse(-22., 8., 5.6));
    let shine = smooth(1. - (u + 3.).hypot(v + 26.) / 4.);
    layer(
        gradient(rgb, 1. - u * 0.019 - (v + 24.) * 0.024, 20. + 150. * shine),
        ellipse(-24., 8., 5.6),
    );
    p
}
pub(crate) fn update_theme() {
    let windows = RIMS.with(|m| m.borrow().keys().copied().collect::<Vec<_>>());
    for key in windows {
        unsafe { refresh(HWND(key as _), true, false) }
    }
}
fn refract(field: &[u8], u: f32, v: f32, sheen: f32, light: bool) -> u32 {
    let x = u.clamp(0., 1.) * 47.;
    let y = v.clamp(0., 1.) * 31.;
    let channel = |k: usize| {
        let sample = |j: usize| {
            let at = |i: usize| {
                field
                    .get((j.min(31) * 48 + i.min(47)) * 4 + k)
                    .copied()
                    .unwrap_or(120) as f32
            };
            at(x as usize) * (1. - x.fract()) + at(x as usize + 1) * x.fract()
        };
        let tint = if light { 187. } else { 29. };
        let blur = sample(y as usize) * (1. - y.fract()) + sample(y as usize + 1) * y.fract();
        (tint + 0.24 * blur + sheen * 20.).min(255.) as u32
    };
    (channel(0) << 16) | (channel(1) << 8) | channel(2)
}
fn render(
    field: &[u8],
    buf: &mut [u32],
    w: i32,
    h: i32,
    side: usize,
    width: i32,
    color: Option<u32>,
    ms: u32,
) {
    let light = crate::commands::LIGHT_UI.load(std::sync::atomic::Ordering::Relaxed);
    let t = ms as f32;
    let reveal = if color.is_some() {
        smooth(t / 200.)
    } else {
        0.
    };
    let mat = 6. * reveal;
    let width = width as f32;
    for col in 0..w {
        let x = match side {
            2 => col - PAD,
            3 => col + width as i32,
            _ => col - PAD,
        } as f32
            + 0.5;
        let across = (-x).max(x - width);
        let depth = match side {
            0 => 24. * reveal,
            1 => mat,
            _ => 0.,
        };
        let radius = if side == 0 { mat * 1.6 } else { mat };
        for row in 0..h {
            let y = match side {
                0 => row - TOP,
                1 => row,
                _ => 0,
            } as f32
                + 0.5;
            let vertical = match side {
                0 => -y - depth,
                1 => y - depth,
                _ => -100.,
            };
            let dx = across - mat + radius;
            let dy = vertical + radius;
            let d = dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - radius;
            let shadow_offset = match side {
                0 => 6.,
                1 => -4.,
                _ => 0.,
            };
            let fall = (across - mat)
                .max(0.)
                .hypot((vertical + shadow_offset).max(0.));
            // Leave the glass translucent even where the contact shadow starts.
            let coverage = (0.5 - d).clamp(0., 1.);
            let shadow =
                (0.20 * smooth(1. - fall / 18.) + 0.10 * smooth(1. - d / 5.)) * (1. - coverage);
            let mut p = pixel(0, shadow);
            if reveal > 0. && coverage > 0. {
                let sheen = if side == 0 {
                    (-y / 24.).clamp(0., 1.)
                } else {
                    0.
                };
                let lens = (1. - (-d / 24.).clamp(0., 1.)).powi(3);
                let u = if side < 2 { x / width } else { y / h as f32 };
                let warp = u + (u - 0.5) * 0.14 * lens;
                let inset = 0.04 + 0.13 * lens;
                let (a, b) = match side {
                    0 => (warp, inset),
                    1 => (warp, 1. - inset),
                    2 => (inset, warp),
                    _ => (1. - inset, warp),
                };
                let glass = refract(field, a, b, sheen, light);
                p = over(p, pixel(glass, coverage * 0.98));
                let rim = (1. - (d + 0.5).abs()).max(0.);
                p = over(p, pixel(0xffffff, rim * coverage * (0.35 + 0.28 * sheen)));
            }
            if let Some(rgb) = color {
                if side == 0 && (x - width / 2.).abs() < 50. {
                    p = tack(p, x - width / 2., y, rgb, t);
                }
            }
            buf[(row * w + col) as usize] = p;
        }
    }
}
unsafe fn draw(r: &Rim, side: usize, b: RECT, ms: u32) {
    let (w, h) = (b.right - b.left, b.bottom - b.top);
    if w <= 0 || h <= 0 || w > 65536 || h > 65536 {
        return;
    }
    let dc = CreateCompatibleDC(None);
    if dc.is_invalid() {
        return;
    }
    let mut info = BITMAPINFO::default();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    if let Ok(bmp) = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
        if !bits.is_null() {
            render(
                &r.frost,
                std::slice::from_raw_parts_mut(bits.cast::<u32>(), (w * h) as usize),
                w,
                h,
                side,
                r.width,
                r.color,
                ms,
            );
            let old = SelectObject(dc, bmp);
            let blend = BLENDFUNCTION {
                BlendOp: 0,
                BlendFlags: 0,
                SourceConstantAlpha: r.alpha,
                AlphaFormat: 1,
            };
            let _ = UpdateLayeredWindow(
                r.edges[side],
                None,
                Some(&POINT {
                    x: b.left,
                    y: b.top,
                }),
                Some(&SIZE { cx: w, cy: h }),
                dc,
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(dc, old);
        }
        let _ = DeleteObject(bmp);
    }
    let _ = DeleteDC(dc);
}
fn bounds(b: RECT) -> [RECT; 4] {
    let wide = RECT {
        left: b.left - PAD,
        right: b.right + PAD,
        ..b
    };
    [
        RECT {
            top: b.top - TOP,
            bottom: b.top,
            ..wide
        },
        RECT {
            top: b.bottom,
            bottom: b.bottom + BOTTOM,
            ..wide
        },
        RECT {
            left: b.left - PAD,
            right: b.left,
            ..b
        },
        RECT {
            left: b.right,
            right: b.right + PAD,
            ..b
        },
    ]
}
unsafe fn refresh(h: HWND, force: bool, timer: bool) {
    let Some(mut r) = style(h) else { return };
    let mut b = RECT::default();
    if GetWindowRect(r.owner, &mut b).is_err() {
        return;
    }
    let size = (b.right - b.left, b.bottom - b.top);
    let resized = size != (r.width, r.height);
    (r.width, r.height) = size;
    let ms = if r.animated {
        r.start.elapsed().as_millis().min(END as u128) as u32
    } else {
        END
    };
    if r.animated && ms == END {
        let _ = KillTimer(h, 1);
        r.animated = false;
    }
    RIMS.with(|m| m.borrow_mut().insert(h.0 as usize, r.clone()));
    for (i, rect) in bounds(b).into_iter().enumerate() {
        if resized || force || timer && (i == 0 || ms < 240 || ms == END) {
            draw(&r, i, rect, ms);
        } else if !timer {
            let _ = SetWindowPos(
                r.edges[i],
                None,
                rect.left,
                rect.top,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
            );
        }
    }
}
pub(super) unsafe fn place(_: HWND, h: HWND) {
    if !h.is_invalid() {
        refresh(h, false, false)
    }
}
pub(super) unsafe fn opacity(h: HWND, percent: i32) {
    RIMS.with(|m| {
        if let Some(r) = m.borrow_mut().get_mut(&(h.0 as usize)) {
            r.alpha = (percent * 255 / 100) as u8;
        }
    });
    refresh(h, true, false);
}
pub(super) unsafe fn show(h: HWND, on: bool) {
    if let Some(r) = style(h) {
        for edge in r.edges {
            let _ = ShowWindow(edge, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}
pub(super) unsafe fn create(owner: HWND, data: Option<&PinData>) -> HWND {
    let tack = data.and_then(|p| p.tack.as_deref());
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(handler),
        lpszClassName: CLASS,
        ..Default::default()
    });
    let mut edges = [HWND::default(); 4];
    for i in 0..4 {
        let Ok(edge) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            CLASS,
            w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            owner,
            None,
            None,
            None,
        ) else {
            for &old in &edges[..i] {
                let _ = DestroyWindow(old);
            }
            return HWND::default();
        };
        edges[i] = edge;
    }
    let h = edges[0];
    let mut enabled = BOOL(0);
    let _ = SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        Some((&mut enabled as *mut BOOL).cast()),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    );
    let animated =
        enabled.as_bool() && tack.is_some_and(|v| !v.quick) && SetTimer(h, 1, 16, None) != 0;
    let r = Rim {
        frost: Rc::new(data.map(PinData::frost).unwrap_or_default()),
        owner,
        edges,
        color: tack.map(|t| t.rgb),
        start: Instant::now(),
        animated,
        alpha: 255,
        width: 0,
        height: 0,
    };
    RIMS.with(|m| m.borrow_mut().insert(h.0 as usize, r));
    refresh(h, true, false);
    show(h, true);
    h
}
pub(super) unsafe fn pass_through(h:HWND, on:bool) {
    if let Some(r)=style(h) {
        for edge in r.edges {
            let old=GetWindowLongW(edge,GWL_EXSTYLE) as u32;
            let next=if on {old|WS_EX_TRANSPARENT.0} else {old & !WS_EX_TRANSPARENT.0};
            SetWindowLongW(edge,GWL_EXSTYLE,next as i32);
        }
    }
}

fn rim_hit(r:RECT,x:i32,y:i32)->u32 {
    if x<r.left-6 || x>=r.right+6 || y<r.top-24 || y>=r.bottom+6 {return HTTRANSPARENT as u32}
    let corner=10.min((r.right-r.left)/4);
    let left=x<r.left+corner;
    let right=x>=r.right-corner;
    if y<r.top-18 || (y<r.top+8 && (x<r.left || x>=r.right)) {
        if left {HTTOPLEFT} else if right {HTTOPRIGHT} else {HTTOP}
    } else if y<r.top { HTCAPTION }
    else if y>=r.bottom-8 {
        if left {HTBOTTOMLEFT} else if right {HTBOTTOMRIGHT} else {HTBOTTOM}
    } else if x<r.left {HTLEFT} else {HTRIGHT}
}
#[test]
fn rim_hit_regions() {
    let r=RECT{left:0,top:0,right:200,bottom:100};
    for (x,y,hit) in [(80,-10,HTCAPTION),(80,-24,HTTOP),(-6,45,HTLEFT),
        (205,101,HTBOTTOMRIGHT),(12,105,HTBOTTOM),(206,60,HTTRANSPARENT as u32)] {
        assert_eq!(rim_hit(r,x,y),hit);
    }
}
unsafe extern "system" fn handler(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            refresh(h, false, true);
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            RIMS.with(|m| m.borrow_mut().remove(&(h.0 as usize)));
        }
        WM_NCHITTEST => {
            let mut r=RECT::default();
            if let Ok(owner)=GetWindow(h,GW_OWNER) {
                if GetWindowRect(owner,&mut r).is_ok() {
                    return LRESULT(rim_hit(r,lp.0 as i16 as i32,(lp.0>>16) as i16 as i32) as i32 as isize);
                }
            }
            return LRESULT(HTTRANSPARENT as isize);
        }
        WM_NCLBUTTONDOWN | WM_NCMOUSEMOVE | WM_MOUSEWHEEL => {
            if let Ok(owner)=GetWindow(h,GW_OWNER) {
                if msg==WM_NCLBUTTONDOWN {let _=SetForegroundWindow(owner);}
                return SendMessageW(owner,msg,wp,lp);
            }
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

#[test]
fn decoration_is_exterior_and_has_translucent_shadow() {
    let b = RECT {
        left: -420,
        top: 100,
        right: -20,
        bottom: 350,
    };
    for edge in bounds(b) {
        assert!(
            edge.bottom <= b.top
                || edge.top >= b.bottom
                || edge.left >= b.right
                || edge.right <= b.left
        );
    }
    let w = 400 + 2 * PAD;
    let mut buf = vec![0; (w * BOTTOM) as usize];
    render(&[], &mut buf, w, BOTTOM, 1, 400, Some(0x3b82f6), END);
    let alpha = |x: i32, y: i32| buf[((x + PAD) + y * w) as usize] >> 24;
    assert!((235..255).contains(&alpha(80, 3)));
    assert!((1..80).contains(&alpha(380, 9)));
    assert_eq!(alpha(80, BOTTOM - 1), 0);
    for x in 1..400 {
        for y in 0..BOTTOM {
            assert_eq!(alpha(x, y), alpha(1, y));
        }
    }
    let mut top = vec![0; (w * TOP) as usize];
    render(&[], &mut top, w, TOP, 0, 400, Some(0x3b82f6), END);
    let sample = |x, y| top[((x + PAD) + (TOP - y) * w) as usize];
    assert!((235..255).contains(&(sample(40, 23) >> 24)));
    assert_ne!(sample(200, 14), sample(40, 14));
    assert_eq!(sample(206, 28) >> 24, 255);
}

#[test]
fn native_strips_follow_an_offscreen_owner() {
    unsafe {
        let owner = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            -30100,
            -30200,
            320,
            180,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let rim = create(owner, None);
        let edges = style(rim).unwrap().edges;
        for (x, y, width, height) in [
            (-30100, -30200, 320, 180),
            (-30400, -30500, 370, 210),
            (-30700, -30900, 370, 210),
        ] {
            SetWindowPos(
                owner,
                None,
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
            .unwrap();
            place(owner, rim);
            let mut actual = RECT::default();
            GetWindowRect(owner, &mut actual).unwrap();
            for (edge, expected) in edges.into_iter().zip(bounds(actual)) {
                let mut outer = RECT::default();
                GetWindowRect(edge, &mut outer).unwrap();
                assert_eq!(outer, expected);
            }
        }
        DestroyWindow(owner).unwrap();
        assert!(style(rim).is_none());
    }
}

#[test]
fn frost_stays_opaque_and_tracks_source_color() {
    let source = vec![220, 80, 24, 255].repeat(48 * 32);
    let tint = refract(&source, 0.2, 0.5, 0., false);
    assert!(tint >> 16 > (tint & 255));
    let mut top = vec![0u32; (400 * TOP) as usize];
    render(
        &source,
        &mut top,
        400,
        TOP,
        0,
        400 - 2 * PAD,
        Some(0x3b82f6),
        END,
    );
    assert!(top[((TOP - 8) * 400 + 80) as usize] >> 24 >= 248);
}
