mod continuous;
pub(crate) use continuous::Continuous;
mod compose;
mod view;
pub(crate) use view::RgbaView;
#[cfg(windows)]
mod direct;
#[cfg(any(test, windows))]
mod pixels;
use compose::RawMonitorCapture;
pub mod hotkey_hook;
pub mod perf;
pub mod visual_regions;
pub mod windows_snap;

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use windows_snap::{DetectedWindow, TopWindowTarget};
use xcap::Monitor;

static NEXT_FRAME_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    Screenshot,
    Translate,
    ColorPicker, Ocr,
}

impl CaptureMode {
    pub fn from_str(s: &str) -> Self {
        match s {
            "translate" => Self::Translate,
            "ocr"=>Self::Ocr,
            "color_picker" => Self::ColorPicker,
            _ => Self::Screenshot,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub id: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
    pub is_primary: bool,
}

/// Monitor region relative to the unified virtual desktop origin `(0, 0)` in physical pixels.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
    pub is_primary: bool,
}

#[derive(Debug)]
pub struct CapturedFrame {
    pub(crate) scan: crate::commands::regions::Scan,
    pub selection_cache: crate::ocr::SelectionCache,
    pub id: u64,
    /// Unified virtual desktop physical top-left origin (can be negative when secondary monitor is left/above)
    pub origin_x: i32,
    pub origin_y: i32,
    /// Total virtual desktop physical width & height
    pub width: u32,
    pub height: u32,
    pub primary_scale: f32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicalRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureReadyPayload {
    pub gif_recording:bool,
    pub id: u64,
    pub mode: CaptureMode,
    pub width: u32,
    pub height: u32,
    pub origin_x: i32,
    pub origin_y: i32,
    pub scale_factor: f32,
    pub cursor_x: i32,
    pub cursor_y: i32,
    pub glass_tier: String,
    pub adaptive_glass: bool,
    pub vlm_enabled: bool,
    pub ai_phrase_align: bool,
    pub nest_depth: u8,
    pub nested_hotkey: String,
    pub prompt_template_id: String,
    pub color_format: String,
    pub target_lang: String,
    pub monitors: Vec<MonitorRegion>,
    pub detected_windows: Vec<DetectedWindow>,
    pub auto_select_rect: Option<PhysicalRect>,
}

#[cfg(windows)]
pub fn get_cursor_physical_pos() -> (i32, i32) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut pt = POINT::default();
    unsafe {
        if GetCursorPos(&mut pt).is_ok() {
            return (pt.x, pt.y);
        }
    }
    (0, 0)
}

#[cfg(not(windows))]
pub fn get_cursor_physical_pos() -> (i32, i32) {
    (0, 0)
}

/// Non-blocking cursor physical position + left mouse button state (`GetCursorPos` + `GetAsyncKeyState`).
/// Reads the cursor physical coordinates and whether any pan-drag mouse button
/// (left, middle, or right) is currently held. Safe on VMware / Remote Desktop with zero global-hook risk.
#[cfg(windows)]
pub fn get_cursor_and_lbutton() -> (i32, i32, bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    let (x, y) = get_cursor_physical_pos();
    let down = unsafe {
        ((GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0)
            || ((GetAsyncKeyState(VK_MBUTTON.0 as i32) as u16 & 0x8000) != 0)
            || ((GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0)
    };
    (x, y, down)
}

#[cfg(not(windows))]
pub fn get_cursor_and_lbutton() -> (i32, i32, bool) {
    (0, 0, false)
}

pub fn invalidate_monitor_cache() {
    #[cfg(windows)]
    direct::invalidate_cache();
}

pub fn list_monitors() -> Result<Vec<MonitorInfo>, String> {
    invalidate_monitor_cache();
    let monitors = Monitor::all().map_err(|e| format!("Failed to enumerate monitors: {e}"))?;
    let mut out = Vec::with_capacity(monitors.len());
    for m in monitors {
        let id = m.id().unwrap_or(0);
        let name = m.name().unwrap_or_else(|_| format!("Monitor {id}"));
        let x = m.x().unwrap_or(0);
        let y = m.y().unwrap_or(0);
        let width = m.width().unwrap_or(0);
        let height = m.height().unwrap_or(0);
        let scale_factor = m.scale_factor().unwrap_or(1.0);
        let is_primary = m.is_primary().unwrap_or(false);
        out.push(MonitorInfo {
            id,
            name,
            x,
            y,
            width,
            height,
            scale_factor,
            is_primary,
        });
    }
    Ok(out)
}

pub struct VirtualDesktopCapture {
    pub single_read: bool,
    pub monitor_cache_hit: bool,
    pub monitor_layout_us: u64,
    pub pixels_frozen_us: u64,
    pub base_windows_us: u64,
    pub frame: Arc<CapturedFrame>,
    pub cursor_x: i32,
    pub cursor_y: i32,
    pub monitors: Vec<MonitorRegion>,
    pub detected_windows: Vec<DetectedWindow>,
    pub top_window_targets: Vec<TopWindowTarget>,
}

fn capture_separately(monitors: &[Monitor]) -> Vec<RawMonitorCapture> {
    let mut raw_list = Vec::with_capacity(monitors.len());
    for (idx, m) in monitors.iter().enumerate() {
        let mx = m.x().unwrap_or(0);
        let my = m.y().unwrap_or(0);
        let scale = m.scale_factor().unwrap_or(1.0);
        let is_primary = m.is_primary().unwrap_or(false);
        match m.capture_image() {
            Ok(img) => {
                let w = img.width();
                let h = img.height();
                raw_list.push(RawMonitorCapture {
                    x: mx,
                    y: my,
                    w,
                    h,
                    scale,
                    is_primary,
                    rgba: img.into_raw(),
                });
            }
            Err(err) => {
                tracing::warn!("Skipping monitor {idx} capture error: {err}");
            }
        }
    }
    raw_list
}

/// Captures EVERY connected monitor and stitches them at their exact physical virtual-desktop
/// coordinates into ONE seamless RGBA frame — eliminating cross-window broadcast glitches,
/// duplicate toolbars, and enabling true cross-monitor drag selection!
///
/// Stage 3 Optimization: Freezes virtual-desktop pixels FIRST using the validated Win32 monitor
/// topology cache, then captures lightweight window bounds synchronously after pixel freeze so
/// transient menus/tooltips/game frames are frozen at hotkey press with <15ms latency.
pub fn capture_virtual_desktop() -> Result<VirtualDesktopCapture, String> {
    let started = std::time::Instant::now();
    let (cx, cy) = get_cursor_physical_pos();

    #[cfg(windows)]
    let fast_desktop = if std::env::var_os("YEAHSHOT_PER_MONITOR").is_none() {
        direct::capture_cached(started)
    } else {
        None
    };
    #[cfg(not(windows))]
    let fast_desktop: Option<(Vec<RawMonitorCapture>, Vec<u8>, bool, u64)> = None;

    let (raw_list, unified, monitor_cache_hit, monitor_layout_us) = match fast_desktop {
        Some((screens, pixels, cache_hit, layout_us)) => {
            (screens, Some(pixels), cache_hit, layout_us)
        }
        None => {
            let monitors =
                Monitor::all().map_err(|e| format!("Failed to enumerate monitors: {e}"))?;
            if monitors.is_empty() {
                return Err("No monitors detected".to_string());
            }
            let layout_us = started.elapsed().as_micros().min(u64::MAX as u128) as u64;
            #[cfg(windows)]
            let desktop = if std::env::var_os("YEAHSHOT_PER_MONITOR").is_none() {
                direct::capture(&monitors)
            } else {
                None
            };
            #[cfg(not(windows))]
            let desktop: Option<(Vec<RawMonitorCapture>, Vec<u8>)> = None;

            match desktop {
                Some((screens, pixels)) => (screens, Some(pixels), false, layout_us),
                None => (capture_separately(&monitors), None, false, layout_us),
            }
        }
    };
    if raw_list.is_empty() {
        return Err("Failed to capture any monitor".to_string());
    }

    let vd_x = raw_list.iter().map(|m| m.x).min().unwrap_or(0);
    let vd_y = raw_list.iter().map(|m| m.y).min().unwrap_or(0);
    let vd_right = raw_list
        .iter()
        .map(|m| m.x + m.w as i32)
        .max()
        .unwrap_or(0);
    let vd_bottom = raw_list
        .iter()
        .map(|m| m.y + m.h as i32)
        .max()
        .unwrap_or(0);

    let vd_w = (vd_right - vd_x).max(1) as u32;
    let vd_h = (vd_bottom - vd_y).max(1) as u32;

    let mut monitor_regions = Vec::with_capacity(raw_list.len());
    let mut primary_scale = 1.0f32;

    for m in &raw_list {
        if m.is_primary {
            primary_scale = m.scale;
        }
        monitor_regions.push(MonitorRegion {
            x: m.x - vd_x,
            y: m.y - vd_y,
            width: m.w,
            height: m.h,
            scale_factor: m.scale,
            is_primary: m.is_primary,
        });
    }

    let single_read = unified.is_some();
    let canvas = unified.unwrap_or_else(|| compose::compose(raw_list, vd_x, vd_y, vd_w, vd_h));
    let pixels_frozen_us = started.elapsed().as_micros().min(u64::MAX as u128) as u64;

    // Synchronously snapshot lightweight top-level & known child window bounds immediately AFTER pixel freeze
    let (global_windows, top_window_targets) = windows_snap::enumerate_visible_windows_fast();
    let mut detected_windows: Vec<DetectedWindow> = global_windows
        .iter()
        .filter_map(|w| w.clip_to_monitor(vd_x, vd_y, vd_w, vd_h))
        .collect();

    // Add full-monitor regions as outermost fallback layer for scroll-wheel hierarchy switching
    for (idx, m) in monitor_regions.iter().enumerate() {
        detected_windows.push(DetectedWindow {
            x: m.x,
            y: m.y,
            width: m.width,
            height: m.height,
            title: if monitor_regions.len() > 1 {
                format!("显示器 {}", idx + 1)
            } else {
                "整个屏幕".to_string()
            },
            kind: "monitor".to_string(),
            z_order: u32::MAX,
            source: "monitor".to_string(),
        });
    }
    detected_windows = windows_snap::dedupe_detected_regions(detected_windows, 6);
    let base_windows_us = started.elapsed().as_micros().min(u64::MAX as u128) as u64;

    let id = NEXT_FRAME_ID.fetch_add(1, Ordering::Relaxed);
    let frame = Arc::new(CapturedFrame {
        scan: Default::default(),
        selection_cache: Default::default(),
        id,
        origin_x: vd_x,
        origin_y: vd_y,
        width: vd_w,
        height: vd_h,
        primary_scale,
        rgba: canvas,
    });

    let rel_cx = (cx - vd_x).clamp(0, vd_w.saturating_sub(1) as i32);
    let rel_cy = (cy - vd_y).clamp(0, vd_h.saturating_sub(1) as i32);

    Ok(VirtualDesktopCapture {
        single_read,
        monitor_cache_hit,
        monitor_layout_us,
        pixels_frozen_us,
        base_windows_us,
        frame,
        cursor_x: rel_cx,
        cursor_y: rel_cy,
        monitors: monitor_regions,
        detected_windows,
        top_window_targets,
    })
}

/// Captures a specific physical desktop region using Win32 `BitBlt(SRCCOPY)` (WITHOUT `CAPTUREBLT`),
/// which intentionally ignores transparent layered overlay frames (like our hollow stitch guide frame).
#[cfg(windows)]
pub fn capture_region_rgba(x: i32, y: i32, width: u32, height: u32) -> Result<Vec<u8>, String> {
    capture_region_win32_gdi(x, y, width, height, GdiSource::Region)
}

#[cfg(not(windows))]
pub fn capture_region_rgba(_x: i32, _y: i32, width: u32, height: u32) -> Result<Vec<u8>, String> {
    Ok(vec![0u8; (width as usize) * (height as usize) * 4])
}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum GdiSource {
    /// Same desktop window DC and unmodified alpha as xcap on modern Windows.
    Desktop,
    Region,
    Layered,
    Backdrop(u32,u32),
}

#[cfg(windows)]
fn capture_region_win32_gdi(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    source: GdiSource,
) -> Result<Vec<u8>, String> {
    capture_gdi_into(x, y, width, height, source, Vec::new())
}

pub(crate) fn capture_gif_region(
    x: i32, y: i32, width: u32, height: u32, spare: Vec<u8>,
) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    { capture_gdi_into(x, y, width, height, GdiSource::Layered, spare) }
    #[cfg(not(windows))]
    {
        drop(spare);
        capture_region_rgba(x, y, width, height)
    }
}

#[cfg(windows)]
pub(crate) fn backdrop_pixels(x:i32,y:i32,width:u32,height:u32)->Result<Vec<u8>,String>{
    capture_gdi_into(x,y,width.div_ceil(4),height.div_ceil(4),GdiSource::Backdrop(width,height),Vec::new())
}

#[cfg(windows)]
fn capture_gdi_into(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    source: GdiSource,
    spare: Vec<u8>,
) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
        DIB_RGB_COLORS, SRCCOPY,
    };

    use windows::Win32::Graphics::Gdi::GetWindowDC;
    use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

    let byte_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|&n| n > 0 && n <= i32::MAX as usize)
        .ok_or_else(|| "Invalid GDI capture dimensions".to_string())?;

    unsafe {
        let (owner, screen_dc) = if source == GdiSource::Desktop {
            let hwnd = GetDesktopWindow();
            (hwnd, GetWindowDC(hwnd))
        } else {
            (HWND::default(), GetDC(HWND::default()))
        };
        if screen_dc.is_invalid() {
            return Err("GetDC(desktop) failed".to_string());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_invalid() {
            let _ = ReleaseDC(owner, screen_dc);
            return Err("CreateCompatibleDC failed".to_string());
        }
        let bmp = CreateCompatibleBitmap(screen_dc, width as i32, height as i32);
        if bmp.is_invalid() {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(owner, screen_dc);
            return Err("CreateCompatibleBitmap failed".to_string());
        }

        let old_obj = SelectObject(mem_dc, bmp);
        if old_obj.is_invalid() {
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(owner, screen_dc);
            return Err("Selecting capture bitmap failed".into());
        }
        let rop = if source == GdiSource::Layered {
            SRCCOPY | CAPTUREBLT
        } else {
            SRCCOPY
        };

        let blit_res = if let GdiSource::Backdrop(sw,sh)=source {
            use windows::Win32::Graphics::Gdi::{StretchBlt,SetStretchBltMode,COLORONCOLOR};
            SetStretchBltMode(mem_dc,COLORONCOLOR);
            StretchBlt(mem_dc,0,0,width as i32,height as i32,screen_dc,x,y,sw as i32,sh as i32,SRCCOPY).ok()
        }else{BitBlt(
            mem_dc,
            0,
            0,
            width as i32,
            height as i32,
            screen_dc,
            x,
            y,
            rop,
        )};

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        // GetDIBits requires the bitmap to be deselected.
        let restored = SelectObject(mem_dc, old_obj);
        // 32-bit BI_RGB has no row padding. A partial read is rejected
        // below, so no bytes of a prior frame can escape on failure.
        let mut buf = if spare.len() == byte_len { spare } else { vec![0u8; byte_len] };

        let lines = if blit_res.is_ok() && !restored.is_invalid() {
            GetDIBits(
                mem_dc,
                bmp,
                0,
                height,
                Some(buf.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(owner, screen_dc);

        if lines != height as i32 {
            return Err("Win32 BitBlt/GetDIBits failed".to_string());
        }

        if source == GdiSource::Desktop {
            pixels::convert::<false>(&mut buf);
        } else {
            pixels::convert::<true>(&mut buf);
        }
        Ok(buf)
    }
}

/// Captures the ENTIRE virtual desktop INCLUDING transparent layered windows (`WS_EX_LAYERED`,
/// such as YeahShot's own translation/Big Bang/annotation overlay!) for nested `Alt+F1` capture.
pub fn capture_virtual_desktop_including_layered() -> Result<VirtualDesktopCapture, String> {
    let (cx, cy) = get_cursor_physical_pos();
    let mut vd_x = i32::MAX;
    let mut vd_y = i32::MAX;
    let mut vd_right = i32::MIN;
    let mut vd_bottom = i32::MIN;
    let mut primary_scale = 1.0f32;
    let mut raw_mons = Vec::new();
    let mut cache_hit = false;

    #[cfg(windows)]
    if let Some((cached, _bounds, hit)) = direct::cached_screens() {
        cache_hit = hit;
        for m in cached {
            if m.w == 0 || m.h == 0 {
                continue;
            }
            if m.is_primary {
                primary_scale = m.scale;
            }
            vd_x = vd_x.min(m.x);
            vd_y = vd_y.min(m.y);
            vd_right = vd_right.max(m.x + m.w as i32);
            vd_bottom = vd_bottom.max(m.y + m.h as i32);
            raw_mons.push((m.x, m.y, m.w, m.h, m.scale, m.is_primary));
        }
    }

    if raw_mons.is_empty() {
        let monitors = Monitor::all().map_err(|e| format!("Failed to enumerate monitors: {e}"))?;
        if monitors.is_empty() {
            return Err("No monitors detected".to_string());
        }
        for m in &monitors {
            let mx = m.x().unwrap_or(0);
            let my = m.y().unwrap_or(0);
            let mw = m.width().unwrap_or(0);
            let mh = m.height().unwrap_or(0);
            if mw == 0 || mh == 0 {
                continue;
            }
            let scale = m.scale_factor().unwrap_or(1.0);
            let is_primary = m.is_primary().unwrap_or(false);
            if is_primary {
                primary_scale = scale;
            }
            vd_x = vd_x.min(mx);
            vd_y = vd_y.min(my);
            vd_right = vd_right.max(mx + mw as i32);
            vd_bottom = vd_bottom.max(my + mh as i32);
            raw_mons.push((mx, my, mw, mh, scale, is_primary));
        }
    }

    if raw_mons.is_empty() {
        return Err("No valid monitors for nested capture".to_string());
    }
    let _ = cache_hit;

    let vd_w = (vd_right - vd_x).max(1) as u32;
    let vd_h = (vd_bottom - vd_y).max(1) as u32;

    #[cfg(windows)]
    let rgba = capture_region_win32_gdi(vd_x, vd_y, vd_w, vd_h, GdiSource::Layered)?;
    #[cfg(not(windows))]
    let rgba = capture_virtual_desktop()?.frame.rgba.clone();

    let monitor_regions: Vec<MonitorRegion> = raw_mons
        .into_iter()
        .map(|(mx, my, mw, mh, scale, is_primary)| MonitorRegion {
            x: mx - vd_x,
            y: my - vd_y,
            width: mw,
            height: mh,
            scale_factor: scale,
            is_primary,
        })
        .collect();

    let id = NEXT_FRAME_ID.fetch_add(1, Ordering::Relaxed);
    let frame = Arc::new(CapturedFrame {
        scan: Default::default(),
        selection_cache: Default::default(),
        id,
        origin_x: vd_x,
        origin_y: vd_y,
        width: vd_w,
        height: vd_h,
        primary_scale,
        rgba,
    });

    let rel_cx = (cx - vd_x).clamp(0, vd_w.saturating_sub(1) as i32);
    let rel_cy = (cy - vd_y).clamp(0, vd_h.saturating_sub(1) as i32);

    let nested_regions: Vec<DetectedWindow> = monitor_regions
        .iter()
        .enumerate()
        .map(|(idx, m)| DetectedWindow {
            x: m.x,
            y: m.y,
            width: m.width,
            height: m.height,
            title: if monitor_regions.len() > 1 {
                format!("显示器 {}", idx + 1)
            } else {
                "整个屏幕".to_string()
            },
            kind: "monitor".to_string(),
            z_order: u32::MAX,
            source: "monitor".to_string(),
        })
        .collect();

    Ok(VirtualDesktopCapture {
        single_read: cfg!(windows),
        monitor_cache_hit: false,
        monitor_layout_us: 0,
        pixels_frozen_us: 0,
        base_windows_us: 0,
        frame,
        cursor_x: rel_cx,
        cursor_y: rel_cy,
        monitors: monitor_regions,
        detected_windows: nested_regions,
        top_window_targets: Vec::new(),
    })
}

/// Crops an exact physical rectangle from the unified virtual-desktop RGBA frame.
pub fn crop_rgba(
    frame: &CapturedFrame,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let view = RgbaView::new(&frame.rgba, frame.width, frame.height)?.crop([x, y, width, height])?;
    let (cw, ch) = view.dimensions();
    Ok((cw, ch, view.packed().into_owned()))
}
