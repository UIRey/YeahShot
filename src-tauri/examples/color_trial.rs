//! Isolated comparison with a pre-existing WebView. Never registers shortcuts,
//! captures a screen, opens history or touches the clipboard. Hidden by default.
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    trial::run();
}

#[cfg(windows)]
#[path = "../src/pin/card.rs"]
mod card;
#[cfg(windows)]
#[path = "../src/pin/paint.rs"]
mod paint;
#[cfg(windows)]
use yeahshot_lib::pin::{ColorPinInfo, PinData, PinKind};
#[cfg(windows)]
#[path = "../src/pin/picture.rs"]
mod picture;

#[cfg(windows)]
mod trial {
    use super::*;
    use yeahshot_lib::pin::PinMetaDto;
    use std::sync::Arc;
    use std::{
        thread::sleep,
        time::{Duration, Instant},
    };
    use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
    use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};

    fn info() -> ColorPinInfo {
        ColorPinInfo {
            hex: "#135B83".into(),
            rgb: "rgb(19, 91, 131)".into(),
            hsl: "hsl(201, 75%, 29%)".into(),
            oklch: "oklch(45.01% 0.097 237.98)".into(),
            contrast_white: "7.37:1".into(),
            contrast_black: "2.85:1".into(),
            text_color: "#F8FAFC".into(),
        }
    }
    const W: u32 = 641;
    const H: u32 = 360;
    fn fixture(id: String) -> Arc<PinData> {
        let mut rgba = Vec::with_capacity((W * H * 4) as usize);
        for y in 0..H {
            for x in 0..W {
                let r = (x * 255 / (W - 1)) as u8;
                let g = (y * 255 / (H - 1)) as u8;
                let b = if (x / 32 + y / 32) % 2 == 0 { 230 } else { 140 };
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
        Arc::new(PinData {
            id,
            kind: PinKind::Image,
            width: W,
            height: H,
            rgba,
            blocks: vec![],
            translations: Default::default(),
            color_info: None,
        })
    }
    type Store = parking_lot::RwLock<std::collections::HashMap<String, Arc<PinData>>>;
    #[tauri::command]
    fn get_pin_data(window: tauri::WebviewWindow) -> PinMetaDto {
        println!("loaded {}", window.label());
        if let Some(pin) = window.state::<Store>().read().get(window.label()) {
            return pin.to_dto();
        }
        PinMetaDto {
            id: window.label().into(),
            kind: PinKind::Color,
            width: 248,
            height: 156,
            blocks: vec![],
            translations: Default::default(),
            color_info: Some(info()),
        }
    }
    pub fn run() {
        let image = std::env::args().any(|s| s == "--image");
        let web = std::env::args().any(|s| s == "--web");
        let show = std::env::args().any(|s| s == "--show");
        let stress = std::env::args().any(|s| s == "--stress");
        let mut context = tauri::generate_context!();
        context.config_mut().app.windows.clear();
        context.config_mut().identifier = "com.yeahshot.color-trial".into();
        thread_local! {static PINS:std::cell::RefCell<Vec<HWND>>=const{std::cell::RefCell::new(Vec::new())};}
        tauri::Builder::default()
            .manage(Store::default())
            .register_uri_scheme_protocol("capture", |ctx, request| {
                let id = request
                    .uri()
                    .path()
                    .strip_prefix("/pin/")
                    .unwrap_or_default();
                let state = ctx.app_handle().state::<Store>();
                let pin = state.read().get(id).cloned().unwrap();
                println!("served {} {}", id, pin.rgba.len());
                tauri::http::Response::builder()
                    .header("Content-Type", "application/octet-stream")
                    .header("Access-Control-Allow-Origin", "*")
                    .header("Cache-Control", "no-store")
                    .body(pin.rgba.clone())
                    .unwrap()
            })
            .invoke_handler(tauri::generate_handler![get_pin_data])
            .setup(move |app| {
                let profile = std::env::temp_dir().join("yeahshot-color-trial");
                WebviewWindowBuilder::new(app, "warm", WebviewUrl::App("stitch_frame.html".into()))
                    .visible(false)
                    .focused(false)
                    .data_directory(profile.clone())
                    .build()?;
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    for (a, b) in [(0, 0), (0, 1), (1, 5), (5, 0)] {
                        let app = handle.clone();
                        let profile = profile.clone();
                        let (tx, rx) = std::sync::mpsc::channel();
                        handle
                            .run_on_main_thread(move || {
                                let mut sources = (a..b)
                                    .map(|i| {
                                        if image {
                                            Some(fixture(format!("pin-{i}")))
                                        } else {
                                            None
                                        }
                                    })
                                    .collect::<Vec<_>>()
                                    .into_iter();
                                let begin = Instant::now();
                                if stress && a == 0 && b == 1 {
                                    for _ in 0..500 {
                                        let h = if image {
                                            picture::create(
                                                fixture("stress".into()),
                                                Some((40, 40)),
                                                false,
                                                |_| true,
                                            )
                                            .unwrap()
                                        } else {
                                            card::create(info(), 40, 40, false, |_| true).unwrap()
                                        };
                                        unsafe {
                                            DestroyWindow(h).unwrap();
                                        }
                                    }
                                    println!("500 cycles {:?}", begin.elapsed());
                                }
                                for i in a..b {
                                    let data = sources.next().unwrap();
                                    let x = 64 + 24 * i;
                                    if web {
                                        if let Some(data) = data {
                                            app.state::<Store>()
                                                .write()
                                                .insert(data.id.clone(), data);
                                        }
                                        let win = WebviewWindowBuilder::new(
                                            &app,
                                            format!("pin-{i}"),
                                            WebviewUrl::App("pin.html".into()),
                                        )
                                        .data_directory(profile.clone())
                                        .transparent(true)
                                        .decorations(false)
                                        .shadow(!image)
                                        .always_on_top(true)
                                        .skip_taskbar(true)
                                        .focused(false)
                                        .focusable(false)
                                        .visible(false)
                                        .inner_size(248., 156.)
                                        .build()
                                        .unwrap();
                                        if image {
                                            win.set_size(tauri::PhysicalSize::new(W, H + 42))
                                                .unwrap();
                                        }
                                        win.set_position(tauri::PhysicalPosition::new(
                                            x,
                                            if image { x - 42 } else { x },
                                        ))
                                        .unwrap();
                                        if show {
                                            win.show().unwrap();
                                        }
                                    } else {
                                        let h = if let Some(data) = data {
                                            picture::create(data, Some((x, x)), false, |_| true)
                                                .unwrap()
                                        } else {
                                            card::create(info(), x, x, false, |_| true).unwrap()
                                        };
                                        if show {
                                            unsafe {
                                                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                                                if image {
                                                    use windows::Win32::Graphics::Gdi::*;
                                                    let _ = UpdateWindow(h);
                                                    let dc = GetDC(h);
                                                    let sample =
                                                        GetPixel(dc, W as i32 - 2, H as i32 - 2);
                                                    ReleaseDC(h, dc);
                                                    println!(
                                                        "native {} pixel_match={}",
                                                        i,
                                                        sample.0 == 0xe6fefe
                                                    );
                                                }
                                            }
                                        }
                                        PINS.with(|pins| pins.borrow_mut().push(h));
                                    }
                                }
                                if a > b {
                                    if image {
                                        picture::restore_all();
                                        app.state::<Store>().write().clear();
                                    }
                                    if web {
                                        for i in 0..a {
                                            app.get_webview_window(&format!("pin-{i}"))
                                                .unwrap()
                                                .destroy()
                                                .unwrap();
                                        }
                                    } else {
                                        let handles = PINS.with(|pins| pins.take());
                                        for h in handles {
                                            unsafe {
                                                DestroyWindow(h).unwrap();
                                            }
                                        }
                                    }
                                }
                                println!(
                                    "stage {a}-{b} web={web} show={show} setup_us={}",
                                    begin.elapsed().as_micros()
                                );
                                tx.send(()).unwrap();
                            })
                            .unwrap();
                        rx.recv().unwrap();
                        sleep(Duration::from_secs(3));
                    }
                    handle.exit(0);
                });
                Ok(())
            })
            .run(context)
            .unwrap();
    }
}
