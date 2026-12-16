//! Shared drawing primitives for native pins.
use windows::{
    core::w,
    Win32::{Foundation::*, Graphics::Gdi::*},
};

pub(super) fn px(n: i32, dpi: u32) -> i32 {
    (n * dpi as i32 + 48) / 96
}

pub(super) unsafe fn fill(dc: HDC, r: &RECT, color: COLORREF) {
    let brush = CreateSolidBrush(color);
    if !brush.is_invalid() {
        FillRect(dc, r, brush);
        let _ = DeleteObject(brush);
    }
}

pub(super) unsafe fn text(
    dc: HDC,
    mut r: RECT,
    s: &str,
    fg: COLORREF,
    size: i32,
    align: DRAW_TEXT_FORMAT,
) {
    let font = CreateFontW(
        -size,
        0,
        0,
        0,
        500,
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        0,
        0,
        0,
        0,
        w!("Microsoft YaHei UI"),
    );
    if font.is_invalid() {
        return;
    }
    let old = SelectObject(dc, font);
    let prev = SetTextColor(dc, fg);
    let mode = SetBkMode(dc, TRANSPARENT);
    let mut label: Vec<u16> = s.encode_utf16().collect();
    DrawTextW(
        dc,
        &mut label,
        &mut r,
        DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | align,
    );
    SetBkMode(dc, BACKGROUND_MODE(mode as u32));
    SetTextColor(dc, prev);
    SelectObject(dc, old);
    let _ = DeleteObject(font);
}
