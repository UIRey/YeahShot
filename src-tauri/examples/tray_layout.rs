//! Exercise the actual embedded tray page without registering hotkeys or reading clipboard data.
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::time::{Duration, Instant};
use tauri::{Emitter, WebviewUrl, WebviewWindowBuilder};
static MODE: AtomicU32 = AtomicU32::new(0);
static HEIGHT: AtomicU32 = AtomicU32::new(0);
#[tauri::command]
fn panel_action() -> serde_json::Value {
    let mode = MODE.load(SeqCst);
    serde_json::json!({"keys":{"screenshotCapture":"Alt+F1","translateCapture":"Alt+Q","colorPicker":"Alt+C","clipboardTranslate":"Alt+V"},"private":false,"gif":mode&1!=0,"pins":mode&2!=0,"hidden":false})
}
#[tauri::command]
fn tray_height(height: u32) {
    HEIGHT.store(height, SeqCst)
}
fn main() {
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = "com.yeahshot.tray-layout-test".into();
    context.config_mut().app.windows.clear();
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![panel_action, tray_height])
        .setup(|app| {
            let w =
                WebviewWindowBuilder::new(app, "tray-menu", WebviewUrl::App("tray.html".into()))
                    .decorations(false)
                    .transparent(true)
                    .resizable(false)
                    .skip_taskbar(true)
                    .visible(false)
                    .inner_size(296., 378.)
                    .build()?;
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let pass = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut previous = 0;
                    for mode in [0, 1, 3, 2, 0] {
                        MODE.store(mode, SeqCst);
                        let start = Instant::now();
                        w.emit("tray-menu-state", ()).unwrap();
                        loop {
                            let height = HEIGHT.load(SeqCst);
                            if height != previous && height > 0 {
                                println!(
                                    "mode {mode} height {height} measured in {:?}",
                                    start.elapsed()
                                );
                                assert!((340..=390).contains(&(height - 42 * mode.count_ones())));
                                assert!(!w.is_visible().unwrap());
                                w.set_size(tauri::LogicalSize::new(296., height as f64))
                                    .unwrap();
                                previous = height;
                                break;
                            }
                            assert!(
                                start.elapsed() < Duration::from_secs(6),
                                "missing layout message"
                            );
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    }
                    println!("PASS hidden tray sizing")
                }));
                handle.exit(if pass.is_ok() { 0 } else { 1 })
            });
            Ok(())
        })
        .build(context)
        .unwrap()
        .run(|_, _| {});
}
