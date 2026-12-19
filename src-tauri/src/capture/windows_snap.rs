use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedWindow {
    /// Coordinates relative to the virtual-desktop physical top-left origin
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub title: String,
    /// Semantic kind: "viewport" | "panel" | "card" | "window" | "taskbar" | "monitor"
    pub kind: String,
    /// Top-to-bottom Z-order index (0 = foreground window; u32::MAX = monitor backdrop)
    pub z_order: u32,
    /// Detection source: "win32" | "uia" | "visual" | "grid" | "monitor"
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct GlobalWindowRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub title: String,
    pub kind: String,
    pub z_order: u32,
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct TopWindowTarget {
    pub hwnd: isize,
    pub z_order: u32,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub title: String,
    pub class_name: String,
}

impl GlobalWindowRect {
    /// Clips a virtual-desktop physical rect to the virtual-desktop / monitor bounds
    pub fn clip_to_monitor(
        &self,
        monitor_x: i32,
        monitor_y: i32,
        monitor_w: u32,
        monitor_h: u32,
    ) -> Option<DetectedWindow> {
        let m_right = monitor_x + monitor_w as i32;
        let m_bottom = monitor_y + monitor_h as i32;

        let l = self.left.max(monitor_x);
        let t = self.top.max(monitor_y);
        let r = self.right.min(m_right);
        let b = self.bottom.min(m_bottom);

        let w = r - l;
        let h = b - t;
        if w < 24 || h < 24 {
            return None;
        }

        Some(DetectedWindow {
            x: l - monitor_x,
            y: t - monitor_y,
            width: w as u32,
            height: h as u32,
            title: self.title.clone(),
            kind: self.kind.clone(),
            z_order: self.z_order,
            source: self.source.clone(),
        })
    }
}

/// Deduplicates regions belonging to the same Z-order when all 4 edges match within `tol` px,
/// keeping the richer semantic kind (`viewport` > `panel` > `card` > `window` > `taskbar` > `monitor`).
pub fn dedupe_detected_regions(regions: Vec<DetectedWindow>, tol: i32) -> Vec<DetectedWindow> {
    fn kind_rank(kind: &str, source: &str) -> u8 {
        if source == "grid" { return 70; }
        let base = match kind {
            "viewport" => 60,
            "panel" => 45,
            "card" => 35,
            "window" => 25,
            "taskbar" => 20,
            "monitor" => 10,
            _ => 5,
        };
        let src_bonus = match source {
            "uia" => 4,
            "win32" => 3,
            "visual" => 2,
            _ => 0,
        };
        base + src_bonus
    }

    let mut out: Vec<DetectedWindow> = Vec::with_capacity(regions.len());
    for cand in regions {
        let c_right = cand.x + cand.width as i32;
        let c_bottom = cand.y + cand.height as i32;
        let mut merged = false;
        for existing in &mut out {
            if existing.z_order != cand.z_order {
                continue;
            }
            let e_right = existing.x + existing.width as i32;
            let e_bottom = existing.y + existing.height as i32;
            if (existing.x - cand.x).abs() <= tol
                && (existing.y - cand.y).abs() <= tol
                && (e_right - c_right).abs() <= tol
                && (e_bottom - c_bottom).abs() <= tol
            {
                if kind_rank(&cand.kind, &cand.source) > kind_rank(&existing.kind, &existing.source) {
                    *existing = cand.clone();
                }
                merged = true;
                break;
            }
        }
        if !merged {
            out.push(cand);
        }
    }
    out
}

#[cfg(windows)]
fn classify_child_class(class_name: &str) -> Option<(&'static str, &'static str)> {
    match class_name {
        "Chrome_RenderWidgetHostHWND" | "Internet Explorer_Server" | "MozillaContentWindowClass" => {
            Some(("viewport", "网页内容区"))
        }
        "DirectUIHWND" | "SHELLDLL_DefView" | "SysListView32" => Some(("panel", "内容列表区")),
        "SysTreeView32" => Some(("panel", "侧边导航栏")),
        "ReBarWindow32" | "ToolbarWindow32" | "Breadcrumb Parent" => Some(("panel", "工具栏")),
        "Edit" | "RichEditD2DPT" | "RICHEDIT50W" | "Scintilla" => Some(("panel", "编辑区域")),
        "WorkerW" | "Address Band Root" => None,
        _ => None,
    }
}

/// Engine 1: Fast (<2ms) Win32 top-level `EnumWindows` + child `EnumChildWindows` probe.
/// Returns `(all_regions, top_window_targets_for_async_uia)`.
#[cfg(windows)]
pub fn enumerate_visible_windows_fast() -> (Vec<GlobalWindowRect>, Vec<TopWindowTarget>) {
    use std::ffi::c_void;
    use std::mem::size_of;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, EnumWindows, GetClassNameW, GetWindowLongW, GetWindowRect,
        GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE,
        WS_EX_TOOLWINDOW,
    };

    struct EnumCtx {
        self_pid: u32,
        next_z: u32,
        results: Vec<GlobalWindowRect>,
        targets: Vec<TopWindowTarget>,
    }

    struct ChildCtx {
        z_order: u32,
        p_left: i32,
        p_top: i32,
        p_right: i32,
        p_bottom: i32,
        results: Vec<GlobalWindowRect>,
    }

    unsafe extern "system" fn enum_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut ChildCtx);
        if ctx.results.len() >= 24 {
            return BOOL(0);
        }
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut class_buf = [0u16; 128];
        let class_len = GetClassNameW(hwnd, &mut class_buf);
        let class_name = String::from_utf16_lossy(&class_buf[..class_len as usize]);
        let Some((kind, label)) = classify_child_class(&class_name) else {
            return BOOL(1);
        };

        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return BOOL(1);
        }

        let l = rect.left.max(ctx.p_left);
        let t = rect.top.max(ctx.p_top);
        let r = rect.right.min(ctx.p_right);
        let b = rect.bottom.min(ctx.p_bottom);
        let w = r - l;
        let h = b - t;
        let pw = ctx.p_right - ctx.p_left;
        let ph = ctx.p_bottom - ctx.p_top;
        if w < 48 || h < 36 {
            return BOOL(1);
        }
        // Skip child identical to the entire parent window frame (e.g. Chrome's full-frame legacy wrapper)
        if (pw - w).abs() <= 6 && (ph - h).abs() <= 6 {
            return BOOL(1);
        }

        ctx.results.push(GlobalWindowRect {
            left: l,
            top: t,
            right: r,
            bottom: b,
            title: label.to_string(),
            kind: kind.to_string(),
            z_order: ctx.z_order,
            source: "win32".to_string(),
        });
        BOOL(1)
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut EnumCtx);

        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == ctx.self_pid {
            return BOOL(1);
        }

        let mut cloaked: u32 = 0;
        let cloaked_ok = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        )
        .is_ok();
        if cloaked_ok && cloaked != 0 {
            return BOOL(1);
        }

        let mut class_buf = [0u16; 128];
        let class_len = GetClassNameW(hwnd, &mut class_buf);
        let class_name = String::from_utf16_lossy(&class_buf[..class_len as usize]);
        if matches!(
            class_name.as_str(),
            "Progman" | "WorkerW" | "EdgeUiInputTopWndClass" | "DummyDWMListenerWindow"
        ) {
            return BOOL(1);
        }

        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let is_taskbar = class_name == "Shell_TrayWnd" || class_name == "Shell_SecondaryTrayWnd";
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && !is_taskbar {
            return BOOL(1);
        }

        let mut rect = RECT::default();
        let dwm_ok = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .is_ok();
        if !dwm_ok && GetWindowRect(hwnd, &mut rect).is_err() {
            return BOOL(1);
        }

        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width < 24 || height < 24 {
            return BOOL(1);
        }

        let mut title_buf = [0u16; 256];
        let title_len = GetWindowTextW(hwnd, &mut title_buf);
        let mut title = String::from_utf16_lossy(&title_buf[..title_len as usize])
            .trim()
            .to_string();
        if title.is_empty() {
            if is_taskbar {
                title = "任务栏".to_string();
            } else {
                return BOOL(1);
            }
        }

        let z_order = ctx.next_z;
        ctx.next_z += 1;

        ctx.results.push(GlobalWindowRect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
            title: title.clone(),
            kind: if is_taskbar {
                "taskbar".to_string()
            } else {
                "window".to_string()
            },
            z_order,
            source: "win32".to_string(),
        });

        // Probe immediate Win32 child panels & collect top targets for async UIA
        if !is_taskbar && ctx.targets.len() < 6 {
            let mut child_ctx = ChildCtx {
                z_order,
                p_left: rect.left,
                p_top: rect.top,
                p_right: rect.right,
                p_bottom: rect.bottom,
                results: Vec::new(),
            };
            let _ = EnumChildWindows(
                hwnd,
                Some(enum_child_proc),
                LPARAM(&mut child_ctx as *mut ChildCtx as isize),
            );
            ctx.results.extend(child_ctx.results);

            ctx.targets.push(TopWindowTarget {
                hwnd: hwnd.0 as isize,
                z_order,
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
                title,
                class_name,
            });
        }

        BOOL(1)
    }

    let mut ctx = EnumCtx {
        self_pid: std::process::id(),
        next_z: 0,
        results: Vec::with_capacity(64),
        targets: Vec::with_capacity(6),
    };

    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut EnumCtx as isize));
    }

    (ctx.results, ctx.targets)
}

/// Shallow UIA probe. Check the deadline between calls. An individual
/// accessibility provider may take longer than the traversal budget.
pub fn probe_uia_regions(
    targets: &[TopWindowTarget], vd_x:i32, vd_y:i32, vd_w:u32, vd_h:u32,
) -> Vec<DetectedWindow> {
    probe_uia_regions_while(targets, vd_x, vd_y, vd_w, vd_h, &|| true)
}

#[cfg(windows)]
pub(crate) fn probe_uia_regions_while(
    targets: &[TopWindowTarget],
    vd_x: i32,
    vd_y: i32,
    vd_w: u32,
    vd_h: u32,
    active: &dyn Fn() -> bool,
) -> Vec<DetectedWindow> {
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, UIA_CustomControlTypeId,
        UIA_DataGridControlTypeId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
        UIA_GroupControlTypeId, UIA_ImageControlTypeId, UIA_ListControlTypeId,
        UIA_PaneControlTypeId, UIA_TabControlTypeId, UIA_ToolBarControlTypeId,
        UIA_TreeControlTypeId,
    };

    if targets.is_empty() || !active() {
        return Vec::new();
    }

    let deadline = Instant::now() + Duration::from_millis(85);
    let mut raw_found: Vec<GlobalWindowRect> = Vec::with_capacity(64);

    unsafe {
        let com_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = com_hr.is_ok();

        let uia_res: windows::core::Result<IUIAutomation> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER);

        if let Ok(uia) = uia_res {
            if let Ok(walker) = uia.ControlViewWalker() {
                // Probe at most the top 3 visible foreground windows within the 85ms total budget
                for target in targets.iter().take(3) {
                    if !active() || Instant::now() >= deadline {
                        break;
                    }
                    let Ok(root) = uia.ElementFromHandle(HWND(target.hwnd as *mut c_void)) else {
                        continue;
                    };

                    let pw = (target.right - target.left).max(1);
                    let ph = (target.bottom - target.top).max(1);

                    // Shallow BFS (depth <= 6) prioritizing structural panes & browser Document viewports
                    let mut queue: VecDeque<(IUIAutomationElement, u8, bool)> = VecDeque::new();
                    queue.push_back((root, 0, false));
                    let mut visited: usize = 0;

                    while let Some((el, depth, inside_doc)) = queue.pop_front() {
                        if !active() || Instant::now() >= deadline || visited >= 140 {
                            break;
                        }
                        visited += 1;

                        let mut is_document = false;
                        if depth > 0 {
                            if let Ok(offscreen) = el.CurrentIsOffscreen() {
                                if offscreen.as_bool() {
                                    continue;
                                }
                            }
                            if let (Ok(ctrl), Ok(rect)) =
                                (el.CurrentControlType(), el.CurrentBoundingRectangle())
                            {
                                let l = rect.left.max(target.left);
                                let t = rect.top.max(target.top);
                                let r = rect.right.min(target.right);
                                let b = rect.bottom.min(target.bottom);
                                let w = r - l;
                                let h = b - t;

                                if w >= 48 && h >= 28 {
                                    let same_as_parent =
                                        (pw - w).abs() <= 6 && (ph - h).abs() <= 6;

                                    if ctrl == UIA_DocumentControlTypeId {
                                        is_document = true;
                                        raw_found.push(GlobalWindowRect {
                                            left: l,
                                            top: t,
                                            right: r,
                                            bottom: b,
                                            title: "网页内容区".to_string(),
                                            kind: "viewport".to_string(),
                                            z_order: target.z_order,
                                            source: "uia".to_string(),
                                        });
                                    } else if !same_as_parent {
                                        let semantic = if ctrl == UIA_ToolBarControlTypeId {
                                            Some(("panel", "工具栏"))
                                        } else if ctrl == UIA_TabControlTypeId {
                                            Some(("panel", "标签栏"))
                                        } else if ctrl == UIA_TreeControlTypeId {
                                            Some(("panel", "侧边导航栏"))
                                        } else if ctrl == UIA_ListControlTypeId
                                            || ctrl == UIA_DataGridControlTypeId
                                        {
                                            Some(("panel", "列表区域"))
                                        } else if ctrl == UIA_EditControlTypeId && h >= 28 && w >= 100
                                        {
                                            Some(("panel", "输入 / 编辑区"))
                                        } else if ctrl == UIA_ImageControlTypeId && w >= 64 && h >= 48
                                        {
                                            Some(("card", "图片区域"))
                                        } else if ctrl == UIA_PaneControlTypeId
                                            && w >= 120
                                            && h >= 80
                                        {
                                            Some(("panel", "窗口分栏"))
                                        } else if (ctrl == UIA_GroupControlTypeId
                                            || ctrl == UIA_CustomControlTypeId)
                                            && inside_doc
                                            && w >= 90
                                            && h >= 64
                                            && w < (pw * 92) / 100
                                            && h < (ph * 92) / 100
                                        {
                                            Some(("card", "页面模块"))
                                        } else {
                                            None
                                        };

                                        if let Some((kind, default_lbl)) = semantic {
                                            let el_name = el
                                                .CurrentName()
                                                .ok()
                                                .map(|s| s.to_string().trim().to_string())
                                                .unwrap_or_default();
                                            let display_title = if !el_name.is_empty()
                                                && el_name.chars().count() <= 18
                                            {
                                                el_name
                                            } else {
                                                default_lbl.to_string()
                                            };

                                            raw_found.push(GlobalWindowRect {
                                                left: l,
                                                top: t,
                                                right: r,
                                                bottom: b,
                                                title: display_title,
                                                kind: kind.to_string(),
                                                z_order: target.z_order,
                                                source: "uia".to_string(),
                                            });
                                        }
                                    }
                                }
                            }
                        }

                        // Stop crawling deep DOM trees inside Document (max 2 levels inside Document, max 6 outside)
                        let max_depth = if inside_doc || is_document {
                            (depth + 2).min(6)
                        } else {
                            6
                        };
                        if depth >= max_depth {
                            continue;
                        }
                        if inside_doc && depth >= 5 {
                            continue;
                        }

                        if !active() || Instant::now() >= deadline { break; }
                        if let Ok(mut child) = walker.GetFirstChildElement(&el) {
                            let mut siblings = 0usize;
                            while siblings < 20 && active() && Instant::now() < deadline {
                                queue.push_back((child.clone(), depth + 1, inside_doc || is_document));
                                siblings += 1;
                                match walker.GetNextSiblingElement(&child) {
                                    Ok(next) => child = next,
                                    Err(_) => break,
                                }
                            }
                        }
                    }
                }
            }
        }

        if should_uninit {
            CoUninitialize();
        }
    }

    if !active() { return Vec::new(); }
    let clipped: Vec<DetectedWindow> = raw_found
        .iter()
        .filter_map(|w| w.clip_to_monitor(vd_x, vd_y, vd_w, vd_h))
        .collect();
    dedupe_detected_regions(clipped, 6)
}

#[cfg(not(windows))]
pub fn enumerate_visible_windows_fast() -> (Vec<GlobalWindowRect>, Vec<TopWindowTarget>) {
    (Vec::new(), Vec::new())
}

#[cfg(not(windows))]
pub(crate) fn probe_uia_regions_while(
    _targets: &[TopWindowTarget],
    _vd_x: i32,
    _vd_y: i32,
    _vd_w: u32,
    _vd_h: u32,
    _active: &dyn Fn() -> bool,
) -> Vec<DetectedWindow> {
    Vec::new()
}
