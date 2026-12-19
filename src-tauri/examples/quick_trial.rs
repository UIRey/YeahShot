//! Isolated synthetic early selection and multi-pin measurement. No real
//! capture, hooks, clipboard, activation or application profile.
#![allow(dead_code)]
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};
use yeahshot_lib::{
    capture::CapturedFrame,
    commands::{cancel_capture, AppState},
    layout,
};
#[path = "../src/commands/quick_frame.rs"]
mod early;
mod commands { pub static LIGHT_UI: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); }
#[path = "../src/pin/mod.rs"]
mod pin;
use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
fn show_spanning_overlay(
    _: &tauri::WebviewWindow,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) -> Result<(), String> {
    Ok(())
}
fn run(app: AppHandle) {
    let (tx, rx) = std::sync::mpsc::channel();
    let root = app.clone();
    app.run_on_main_thread(move || unsafe {
        let frame = Arc::new(CapturedFrame {
            selection_cache: Default::default(),
            id: 7,
            origin_x: -20000,
            origin_y: -20000,
            width: 3840,
            height: 1080,
            primary_scale: 1.,
            rgba: vec![255; 3840 * 1080 * 4],
        });
        *root.state::<AppState>().active_frame.write() = Some(frame.clone());
        let start = Instant::now();
        early::start(&root, frame, false);
        let elapsed = start.elapsed();
        let hwnd = FindWindowW(windows::core::w!("YeahShotEarlyFrame"), None).unwrap();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        assert_eq!(pid, std::process::id());
        assert!(early::owns(7));
        SendMessageW(hwnd, WM_LBUTTONDOWN, WPARAM(1), LPARAM(100 | (100 << 16)));
        assert!(early::ready(&root, 7));
        assert!(early::owns(7));
        SendMessageW(hwnd, WM_LBUTTONUP, WPARAM(0), LPARAM(800 | (500 << 16)));
        assert!(!early::owns(7));
        *root.state::<AppState>().active_frame.write() = None;
        println!("PASS native start {:?}, release after mouse up", elapsed);
        tx.send(()).unwrap();
    })
    .unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    println!("stage baseline");
    std::thread::sleep(Duration::from_secs(3));
    for cycle in 0..5 {
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || unsafe {
            let mut pins = vec![];
            for i in 0..10 {
                let p = Arc::new(pin::PinData {
                    id: i.to_string(),
                    kind: pin::PinKind::Image,
                    width: 640,
                    height: 360,
                    rgba: vec![255; 640 * 360 * 4],
                    blocks: vec![],
                    translations: Default::default(),
                    color_info: None,
                    corner_radius: 0,
                    tack: None,
                });
                let weak = Arc::downgrade(&p);
                let h = pin::picture::create(p, Some((-20000, -20000)), false, |_| false).unwrap();
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                pins.push((h.0 as usize, weak))
            }
            assert_eq!(pin::picture::visibility(None), 10);
            tx.send(pins).unwrap()
        })
        .unwrap();
        let pins = rx.recv_timeout(Duration::from_secs(6)).unwrap();
        assert!(app.webview_windows().is_empty());
        println!("stage pins");
        std::thread::sleep(Duration::from_millis(if cycle == 4 { 3000 } else { 150 }));
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || unsafe {
            for (hwnd, weak) in pins {
                DestroyWindow(HWND(hwnd as _)).unwrap();
                assert!(weak.upgrade().is_none())
            }
            assert_eq!(pin::picture::visibility(None), 0);
            tx.send(()).unwrap();
        })
        .unwrap();
        rx.recv_timeout(Duration::from_secs(4)).unwrap();
    }
    println!("stage released");
    std::thread::sleep(Duration::from_secs(3));
    println!("PASS released 50 originals");
    use yeahshot_lib::segment::{segment_text_l1, unload_if_idle};
    let sample = "截图翻译 2026 液态玻璃 快捷键";
    let start = Instant::now();
    let expected = segment_text_l1(sample);
    println!("stage dictionary {:?}", start.elapsed());
    for _ in 0..100 {
        assert_eq!(segment_text_l1(sample), expected);
    }
    std::thread::sleep(Duration::from_secs(2));
    unload_if_idle(Duration::from_secs(1));
    println!("stage unloaded");
    std::thread::sleep(Duration::from_secs(3));
    let start = Instant::now();
    assert_eq!(segment_text_l1(sample), expected);
    println!("PASS reload {:?}", start.elapsed());
}
fn main() {
    let dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    assert!(dir.join("portable.flag").is_file() && !dir.join("data").exists());
    let mut ctx = tauri::generate_context!();
    ctx.config_mut().app.windows.clear();
    tauri::Builder::default()
        .manage(AppState::new())
        .setup(|a| {
            let app = a.handle().clone();
            std::thread::spawn(move || {
                let ok =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(app.clone())));
                app.exit(if ok.is_ok() { 0 } else { 1 });
            });
            Ok(())
        })
        .build(ctx)
        .unwrap()
        .run(|_, event| yeahshot_lib::keep_tray_alive(event))
}
