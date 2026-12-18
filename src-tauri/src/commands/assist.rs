//! Target only the client under the selection. Never move the real pointer.
use super::*;
use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    UI::{
        Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
        WindowsAndMessaging::*,
    },
};

fn validate(win: &tauri::WebviewWindow, state: &AppState) -> Result<(), String> {
    if state.active_stitch_hud_label.read().as_deref() != Some(win.label()) {
        return Err("拼接已结束".into());
    }
    Ok(())
}

#[tauri::command]
pub fn stitch_quality(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    hd: bool,
) -> Result<(), String> {
    validate(&window, &state)?;
    let mut lock = state.stitch.write();
    lock.as_mut().ok_or("拼接已结束")?.hd = hd;
    Ok(())
}
#[tauri::command]
pub fn stitch_detail(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    x: f64,
    y: f64,
) -> Result<tauri::ipc::Response, String> {
    validate(&window, &state)?;
    let (pixels, w, h) = state
        .stitch
        .read()
        .as_ref()
        .ok_or("拼接已结束")?
        .detail(x, y);
    let png = encode_rgba_to_png_bytes(&pixels, w, h).ok_or("预览失败")?;
    Ok(tauri::ipc::Response::new(png))
}

fn pack(x: i32, y: i32) -> LPARAM {
    LPARAM(((x as u16 as u32) | ((y as u16 as u32) << 16)) as isize)
}
fn stamp() -> u32 {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe {
        let _ = GetLastInputInfo(&mut info);
    }
    info.dwTime
}
fn delta(dir: &str, w: i32, h: i32) -> Result<(i32, i32), String> {
    let x = w * 52 / 100;
    let y = h * 52 / 100;
    match dir {
        "left" => Ok((x, 0)),
        "right" => Ok((-x, 0)),
        "up" => Ok((0, y)),
        "down" => Ok((0, -y)),
        _ => Err("方向无效".into()),
    }
}

#[tauri::command]
pub async fn stitch_step(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    direction: String,
    first: bool,
    detents: u32,
) -> Result<u64, String> {
    validate(&window, &state)?;
    let (x, y, w, h, mode, version, previous) = {
        let lock = state.stitch.read();
        let s = lock.as_ref().ok_or("拼接已结束")?;
        if s.paused {
            return Err("已暂停".into());
        }
        (
            s.region_x,
            s.region_y,
            s.region_w as i32,
            s.region_h as i32,
            s.mode,
            s.preview_version,
            s.assist_target,
        )
    };
    if w < 80 || h < 80 {
        return Err("选区太小，请手动移动".into());
    }
    let scroll = mode == StitchMode::Scroll1d;
    let (dx, dy) = if scroll {
        (0, 0)
    } else {
        delta(&direction, w, h)?
    };
    let tick = stamp();
    let mut path = None;
    for offset in [0, -1, 1] {
        let sx = x + w / 2 - dx / 2 + if dx == 0 { offset * w / 4 } else { 0 };
        let sy = y + h / 2 - dy / 2 + if dy == 0 { offset * h / 4 } else { 0 };
        let hwnd = unsafe { WindowFromPoint(POINT { x: sx, y: sy }) };
        // WebView children can be in a different process. Reject the whole HUD.
        let mut pid = 0;
        let mut client = windows::Win32::Foundation::RECT::default();
        let mut origin = POINT { x: sx, y: sy };
        unsafe {
            GetWindowThreadProcessId(GetAncestor(hwnd, GA_ROOT), Some(&mut pid));
            if pid == 0
                || pid == std::process::id()
                || GetClientRect(hwnd, &mut client).is_err()
                || !ScreenToClient(hwnd, &mut origin).as_bool()
            {
                continue;
            }
        }
        if (0..=12).all(|n| {
            let (ox, oy) = (dx * n / 12, dy * n / 12);
            (0..client.right).contains(&(origin.x + ox))
                && (0..client.bottom).contains(&(origin.y + oy))
                && unsafe {
                    WindowFromPoint(POINT {
                        x: sx + ox,
                        y: sy + oy,
                    })
                } == hwnd
        }) {
            path = Some((hwnd.0 as usize, sx, sy));
            break;
        }
    }
    let (id, sx, sy) = path.ok_or("请移开遮挡窗口或手动移动画布")?;
    if !first && (previous.0 != id || (scroll && tick != previous.1)) {
        return Err("检测到操作或窗口变化，已停止".into());
    }
    let mut point = POINT { x: sx, y: sy };
    {
        let target = HWND(id as _);
        if scroll {
            let wheel = -(detents.clamp(1, 4) as i32) * 120;
            unsafe {
                PostMessageW(
                    target,
                    WM_MOUSEWHEEL,
                    WPARAM((wheel as u16 as usize) << 16),
                    pack(sx, sy),
                )
            }
            .map_err(|_| "请手动滚动")?;
        } else {
            if !unsafe { ScreenToClient(target, &mut point) }.as_bool() {
                return Err("请手动拖动画布".into());
            }
            unsafe { PostMessageW(target, WM_LBUTTONDOWN, WPARAM(1), pack(point.x, point.y)) }
                .map_err(|_| "请手动拖动画布")?;
        }
    }
    if !scroll {
        let mut last = pack(point.x, point.y);
        let mut completed = false;
        for n in 1..=12 {
            tokio::time::sleep(std::time::Duration::from_millis(12)).await;
            if validate(&window, &state).is_err()
                || state.stitch.read().as_ref().is_none_or(|s| s.paused)
            {
                break;
            }
            last = pack(point.x + dx * n / 12, point.y + dy * n / 12);
            if unsafe { PostMessageW(HWND(id as _), WM_MOUSEMOVE, WPARAM(1), last) }.is_err() {
                break;
            }
            completed = n == 12;
        }
        unsafe { PostMessageW(HWND(id as _), WM_LBUTTONUP, WPARAM(0), last) }
            .map_err(|_| "画布已关闭")?;
        if !completed {
            return Err("已停止".into());
        }
    }
    validate(&window, &state)?;
    if let Some(s) = state.stitch.write().as_mut() {
        s.assist_target = (id, tick);
    }
    Ok(version)
}
#[test]
fn step_keeps_overlap() {
    assert_eq!(delta("right", 1000, 500).unwrap(), (-520, 0));
    assert_eq!(delta("up", 1000, 500).unwrap(), (0, 260));
    assert!(delta("click", 100, 100).is_err());
    assert_eq!(pack(-1, -2).0 as u32, 0xfffeffff);
}
