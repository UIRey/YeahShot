//! Standalone, opt-in Win32 guide. Run with --show for a short visible trial.
//! The production WebView guide stays in place until mixed-DPI and capture
//! tests pass. Each surface is a thin strip, never the entire desktop.
#[cfg(windows)]
#[path = "../src/guide.rs"]
mod guide;
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    native::trial()
}

#[cfg(windows)]
mod native {
    use super::guide::{Guide, COLORS};
    use std::time::{Duration, Instant};
    use windows::{
        core::Result,
        Win32::{
            Foundation::*,
            Graphics::Gdi::*,
            UI::{HiDpi::*, WindowsAndMessaging::*},
        },
    };
    /// Compare marginal guide cost in separate runs with one pre-existing
    /// WebView. No YeahShot settings, hotkey hooks, OCR or capture are loaded.
    fn compare(web: bool) {
        use tauri::{PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};
        thread_local! { static GUIDE: std::cell::RefCell<Option<Guide>> = const {std::cell::RefCell::new(None)}; }
        let mut context = tauri::generate_context!();
        context.config_mut().app.windows.clear();
        context.config_mut().identifier = "com.yeahshot.guide-trial".into();
        tauri::Builder::default()
            .setup(move |app| {
                let url = WebviewUrl::App("stitch_frame.html".into());
                let profile = std::env::temp_dir().join("yeahshot-guide-trial");
                WebviewWindowBuilder::new(app, "warm", url.clone())
                    .data_directory(profile.clone())
                    .visible(false)
                    .focused(false)
                    .build()?;
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(3));
                    let ui = handle.clone();
                    handle
                        .run_on_main_thread(move || {
                            let t = Instant::now();
                            if web {
                                let w = WebviewWindowBuilder::new(&ui, "sample", url)
                                    .data_directory(profile)
                                    .decorations(false)
                                    .shadow(false)
                                    .transparent(true)
                                    .always_on_top(true)
                                    .skip_taskbar(true)
                                    .focusable(false)
                                    .focused(false)
                                    .visible(false)
                                    .resizable(false)
                                    .build()
                                    .unwrap();
                                w.set_position(PhysicalPosition::new(90, 90)).unwrap();
                                w.set_size(PhysicalSize::new(1300u32, 740u32)).unwrap();
                                w.set_ignore_cursor_events(true).unwrap();
                                w.show().unwrap();
                            } else {
                                let g = Guide::create(
                                    RECT {
                                        left: 100,
                                        top: 100,
                                        right: 1380,
                                        bottom: 820,
                                    },
                                    true,
                                )
                                .unwrap();
                                g.paint(0);
                                GUIDE.with(|s| s.replace(Some(g)));
                            }
                            println!("ready web={web} create_and_show={:?}", t.elapsed());
                        })
                        .unwrap();
                    std::thread::sleep(Duration::from_secs(3));
                    handle.exit(0);
                });
                Ok(())
            })
            .run(context)
            .expect("guide trial");
    }

    pub fn trial() -> Result<()> {
        let show = std::env::args().any(|a| a == "--show");
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        if let Some(case) = std::env::args().find(|a| a == "--web" || a == "--native") {
            compare(case == "--web");
            return Ok(());
        }
        let t = Instant::now();
        for i in 0..100 {
            let x = if i % 2 == 0 { 100 } else { -2100 };
            let g = Guide::create(
                RECT {
                    left: x,
                    top: 70,
                    right: x + 1920,
                    bottom: 1150,
                },
                false,
            )?;
            g.paint(i % 4);
        }
        println!(
            "100 hidden create/geometry/hit-test/destroy cycles {:?}",
            t.elapsed()
        );
        if show {
            // Supply a uniform test image. Only compare the RGB bytes of the
            // designated rectangle in memory and never persist desktop pixels.
            let target = unsafe {
                let hwnd = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    windows::core::w!("STATIC"),
                    windows::core::w!(""),
                    WS_POPUP | WINDOW_STYLE(4),
                    120,
                    100,
                    640,
                    400,
                    None,
                    None,
                    None,
                    None,
                )?;
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let _ = UpdateWindow(hwnd);
                windows::Win32::Graphics::Dwm::DwmFlush()?;
                hwnd
            };
            let reference =
                yeahshot_lib::capture::capture_region_rgba(120, 100, 640, 400).unwrap();
            assert!(reference.chunks_exact(4).all(|p| p[..3] == reference[..3]));
            let g = Guide::create(
                RECT {
                    left: 120,
                    top: 100,
                    right: 760,
                    bottom: 500,
                },
                true,
            )?;
            for phase in 0..4 {
                g.paint(phase);
                unsafe {
                    let top = g.0[0];
                    let dc = GetDC(top);
                    let actual = GetPixel(dc, 1, 1);
                    let _ = ReleaseDC(top, dc);
                    assert_eq!(actual.0, COLORS[phase]);
                    let hit = WindowFromPoint(POINT { x: 111, y: 91 });
                    assert!(!g.0.contains(&hit));
                    windows::Win32::Graphics::Dwm::DwmFlush()?;
                    let pixels =
                        yeahshot_lib::capture::capture_region_rgba(120, 100, 640, 400).unwrap();
                    assert!(reference == pixels, "border bleed in phase {phase}");
                    println!("phase {phase} color, hit test and captured pixels passed");
                }
                let t = Instant::now();
                while t.elapsed() < Duration::from_millis(250) {
                    unsafe {
                        let mut msg = MSG::default();
                        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                            let _ = DispatchMessageW(&msg);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(8));
                }
            }
            unsafe {
                DestroyWindow(target)?;
            }
        }

        Ok(())
    }
}
