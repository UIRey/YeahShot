//! Windows can read an entire tiled desktop with a single SRCCOPY.
//! Uses a validated Win32 monitor topology cache so pixel freeze (`BitBlt`)
//! runs immediately without waiting on DXGI / setupapi monitor enumeration.
//! Rejects ambiguous geometry and retains per-monitor capture as fallback.

use super::{capture_region_win32_gdi, GdiSource, Monitor, RawMonitorCapture};
use parking_lot::Mutex;
use std::sync::OnceLock;
use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, MONITORINFOF_PRIMARY, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MonitorSignature {
    pub handle: isize,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub dpi_x: u32,
    pub is_primary: bool,
}

#[derive(Debug, Clone)]
struct CachedDesktopLayout {
    bounds: (i32, i32, i32, i32),
    signature: Vec<MonitorSignature>,
    screens: Vec<RawMonitorCapture>,
    is_tiled: bool,
}

static LAYOUT_CACHE: OnceLock<Mutex<Option<CachedDesktopLayout>>> = OnceLock::new();

fn layout_cache() -> &'static Mutex<Option<CachedDesktopLayout>> {
    LAYOUT_CACHE.get_or_init(|| Mutex::new(None))
}

pub(crate) fn invalidate_cache() {
    *layout_cache().lock() = None;
}

fn desktop() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

fn query_win32_topology() -> Option<((i32, i32, i32, i32), Vec<MonitorSignature>)> {
    unsafe extern "system" fn enum_mon_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _clip: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let out = &mut *(lparam.0 as *mut Vec<MonitorSignature>);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut info).as_bool() {
            return BOOL(1);
        }
        let r = info.rcMonitor;
        if r.right <= r.left || r.bottom <= r.top {
            return BOOL(1);
        }
        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_err() || dpi_x == 0
        {
            dpi_x = 96;
        }
        let is_primary = (info.dwFlags & MONITORINFOF_PRIMARY) != 0;
        out.push(MonitorSignature {
            handle: hmon.0 as isize,
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
            dpi_x,
            is_primary,
        });
        BOOL(1)
    }

    let bounds = desktop();
    if bounds.2 <= 0 || bounds.3 <= 0 {
        return None;
    }
    let mut sigs: Vec<MonitorSignature> = Vec::with_capacity(4);
    let ok = unsafe {
        EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(enum_mon_proc),
            LPARAM(&mut sigs as *mut Vec<MonitorSignature> as isize),
        )
        .as_bool()
    };
    if !ok || sigs.is_empty() {
        return None;
    }
    sigs.sort_by_key(|s| (s.left, s.top, s.handle));
    Some((bounds, sigs))
}

fn build_screens_from_signature(sigs: &[MonitorSignature]) -> Vec<RawMonitorCapture> {
    sigs.iter()
        .map(|s| RawMonitorCapture {
            x: s.left,
            y: s.top,
            w: (s.right - s.left).max(0) as u32,
            h: (s.bottom - s.top).max(0) as u32,
            scale: (s.dpi_x as f32 / 96.0).max(0.5),
            is_primary: s.is_primary,
            rgba: Vec::new(),
        })
        .collect()
}

fn resolve_cached_layout(
    bounds: (i32, i32, i32, i32),
    sigs: Vec<MonitorSignature>,
) -> (Vec<RawMonitorCapture>, bool, bool) {
    let mut guard = layout_cache().lock();
    if let Some(cached) = guard.as_ref() {
        if cached.bounds == bounds && cached.signature == sigs {
            return (cached.screens.clone(), cached.is_tiled, true);
        }
    }
    let screens = build_screens_from_signature(&sigs);
    let is_tiled = tiles(&screens, bounds);
    *guard = Some(CachedDesktopLayout {
        bounds,
        signature: sigs,
        screens: screens.clone(),
        is_tiled,
    });
    (screens, is_tiled, false)
}

/// Returns `(screens, bounds, cache_hit)` using fast Win32 monitor geometry validation (~20µs).
pub(super) fn cached_screens() -> Option<(Vec<RawMonitorCapture>, (i32, i32, i32, i32), bool)> {
    let (bounds, sigs) = query_win32_topology()?;
    let (screens, _is_tiled, cache_hit) = resolve_cached_layout(bounds, sigs);
    if screens.is_empty() {
        return None;
    }
    Some((screens, bounds, cache_hit))
}

/// Fast path: validates cached monitor topology and immediately freezes virtual-desktop pixels
/// via single `BitBlt(SRCCOPY)` without calling `xcap::Monitor::all()`.
/// Returns `(screens, pixels, monitor_cache_hit, layout_elapsed_us)`.
pub(super) fn capture_cached(
    started: std::time::Instant,
) -> Option<(Vec<RawMonitorCapture>, Vec<u8>, bool, u64)> {
    let (bounds, sigs) = query_win32_topology()?;
    let (screens, is_tiled, cache_hit) = resolve_cached_layout(bounds, sigs.clone());
    let layout_us = started.elapsed().as_micros().min(u64::MAX as u128) as u64;
    if !is_tiled {
        return None;
    }
    let (x, y, w, h) = bounds;
    let pixels = capture_region_win32_gdi(x, y, w as u32, h as u32, GdiSource::Desktop).ok()?;
    // Verify topology did not change mid-BitBlt (hotplug / resolution / DPI / arrangement switch)
    match query_win32_topology() {
        Some((after_bounds, after_sigs)) if after_bounds == bounds && after_sigs == sigs => {
            Some((screens, pixels, cache_hit, layout_us))
        }
        _ => {
            invalidate_cache();
            None
        }
    }
}

fn tiles(screens: &[RawMonitorCapture], (x, y, w, h): (i32, i32, i32, i32)) -> bool {
    if w <= 0 || h <= 0 || x.checked_add(w).is_none() || y.checked_add(h).is_none() {
        return false;
    }
    let mut remaining = w as i64 * h as i64;
    for (i, s) in screens.iter().enumerate() {
        let r = s.x as i64 + s.w as i64;
        let b = s.y as i64 + s.h as i64;
        if s.w == 0
            || s.h == 0
            || s.x < x
            || s.y < y
            || r > i64::from(x + w)
            || b > i64::from(y + h)
        {
            return false;
        }
        for p in &screens[..i] {
            if i64::from(p.x) < r
                && i64::from(p.y) < b
                && i64::from(s.x) < p.x as i64 + p.w as i64
                && i64::from(s.y) < p.y as i64 + p.h as i64
            {
                return false;
            }
        }
        remaining -= s.w as i64 * s.h as i64;
    }
    remaining == 0
}

pub(super) fn capture(monitors: &[Monitor]) -> Option<(Vec<RawMonitorCapture>, Vec<u8>)> {
    let bounds = desktop();
    let mut screens = Vec::with_capacity(monitors.len());
    for m in monitors {
        screens.push(RawMonitorCapture {
            x: m.x().ok()?,
            y: m.y().ok()?,
            w: m.width().ok()?,
            h: m.height().ok()?,
            scale: m.scale_factor().ok()?,
            is_primary: m.is_primary().ok()?,
            rgba: Vec::new(),
        });
    }
    if !tiles(&screens, bounds) {
        return None;
    }
    let (x, y, w, h) = bounds;
    let pixels = capture_region_win32_gdi(x, y, w as u32, h as u32, GdiSource::Desktop).ok()?;
    if desktop() != bounds {
        invalidate_cache();
        return None;
    }
    Some((screens, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn screen(x: i32, y: i32, w: u32, h: u32) -> RawMonitorCapture {
        RawMonitorCapture {
            x,
            y,
            w,
            h,
            is_primary: false,
            scale: 1.,
            rgba: vec![],
        }
    }
    #[test]
    fn contiguous_tiles_only() {
        let b = (-4, -2, 8, 4);
        assert!(tiles(&[screen(-4, -2, 8, 4)], b));
        assert!(tiles(
            &[
                screen(0, 0, 4, 2),
                screen(-4, -2, 4, 4),
                screen(0, -2, 4, 2)
            ],
            b
        ));
        assert!(!tiles(&[screen(-4, -2, 4, 4), screen(-1, -2, 4, 4)], b));
        assert!(!tiles(&[screen(-4, -2, 4, 4), screen(0, -2, 3, 4)], b));
        assert!(!tiles(&[screen(-4, -2, 4, 4), screen(1, -2, 4, 4)], b));
        assert!(!tiles(&[screen(-4, -2, u32::MAX, 4)], b));
        assert!(!tiles(&[], (i32::MAX, 0, 3, 3)));
        assert!(!tiles(&[screen(0, 0, 0, 4)], (0, 0, 0, 4)));
    }

    #[test]
    fn monitor_cache_hits_and_invalidates_on_any_topology_change() {
        invalidate_cache();
        let bounds1 = (0, 0, 1920, 1080);
        let sig1 = vec![MonitorSignature {
            handle: 101,
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
            dpi_x: 96,
            is_primary: true,
        }];
        let (s1, tiled1, hit1) = resolve_cached_layout(bounds1, sig1.clone());
        assert!(!hit1);
        assert!(tiled1);
        assert_eq!(s1[0].scale, 1.0);

        // Identical topology -> cache hit
        let (_, _, hit2) = resolve_cached_layout(bounds1, sig1.clone());
        assert!(hit2);

        // DPI change (100% -> 150%) -> cache miss & updated scale
        let mut sig_dpi = sig1.clone();
        sig_dpi[0].dpi_x = 144;
        let (s_dpi, _, hit_dpi) = resolve_cached_layout(bounds1, sig_dpi);
        assert!(!hit_dpi);
        assert_eq!(s_dpi[0].scale, 1.5);

        // Resolution change -> cache miss
        let bounds_4k = (0, 0, 3840, 2160);
        let sig_4k = vec![MonitorSignature {
            handle: 101,
            left: 0,
            top: 0,
            right: 3840,
            bottom: 2160,
            dpi_x: 144,
            is_primary: true,
        }];
        let (s_4k, tiled_4k, hit_4k) = resolve_cached_layout(bounds_4k, sig_4k.clone());
        assert!(!hit_4k);
        assert!(tiled_4k);
        assert_eq!(s_4k[0].w, 3840);

        // Secondary monitor connected / arrangement change -> cache miss
        let bounds_dual = (-1920, 0, 5760, 2160);
        let mut sig_dual = sig_4k;
        sig_dual.insert(
            0,
            MonitorSignature {
                handle: 202,
                left: -1920,
                top: 0,
                right: 0,
                bottom: 1080,
                dpi_x: 96,
                is_primary: false,
            },
        );
        let (s_dual, tiled_dual, hit_dual) = resolve_cached_layout(bounds_dual, sig_dual);
        assert!(!hit_dual);
        assert!(!tiled_dual); // L-shaped dual screen correctly flags non-tiled -> safe per-monitor fallback!
        assert_eq!(s_dual.len(), 2);

        invalidate_cache();
    }
}
