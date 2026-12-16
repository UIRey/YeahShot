//! Off-screen WebView2 test in a fresh portable directory. No tray, hotkeys or real user data.
use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};
use tauri::Manager;
use yeahshot_lib::{
    commands::{self, AppState},
    storage::SettingsDto,
};
static CALLS: AtomicU32 = AtomicU32::new(0);
static DOM: AtomicU32 = AtomicU32::new(0);
#[tauri::command]
async fn get_settings(state: tauri::State<'_, AppState>) -> Result<SettingsDto, String> {
    let n = CALLS.fetch_add(1, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(180)).await;
    if n == 1 {
        return Err("synthetic failure".into());
    }
    Ok(commands::get_settings(state))
}
#[tauri::command]
fn report(value: u32) {
    DOM.store(value, Ordering::SeqCst);
}
fn wait(f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(6), "timeout");
        std::thread::sleep(Duration::from_millis(10))
    }
}
fn main() {
    let dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    assert!(dir.join("portable.flag").exists() && !dir.join("data").exists());
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = "com.yeahshot.settings-trial".into();
    for cfg in &mut context.config_mut().app.windows {
        assert!(!cfg.visible);
        cfg.center = false;
        cfg.x = Some(-20000.);
        cfg.y = Some(-20000.);
        cfg.focusable = false;
        cfg.skip_taskbar = true;
    }
    tauri::Builder::default().manage(AppState::new())
 .invoke_handler(tauri::generate_handler![commands::settings_ready,get_settings,commands::get_hotkey_warnings,commands::get_runtime_glass_status,commands::take_workbench_trigger,report])
 .setup(|app|{
 let handle=app.handle().clone();
 commands::settings_watchdog(&handle);
 std::thread::spawn(move||{
 let passed=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
 for round in 0..2 {
 let start=Instant::now();
 if round==1{commands::present_settings(&handle);commands::present_settings(&handle)}
 wait(||handle.get_webview_window("settings").is_some());
 let w=handle.get_webview_window("settings").unwrap();
 assert!(!w.is_visible().unwrap());
 wait(||w.is_visible().unwrap());
 println!("shown after {}ms",start.elapsed().as_millis());
 assert!(start.elapsed()>=Duration::from_millis(150));
 w.eval(r#"window.__TAURI_INTERNALS__.invoke("report",{value:getComputedStyle(document.body).backgroundColor.startsWith('rgb(7, 11, 20')?(document.querySelector("textarea")?1:document.body.innerText.includes("重试")?2:9):8})"#).unwrap();
 wait(||DOM.load(Ordering::SeqCst)>0);
 assert_eq!(DOM.swap(0,Ordering::SeqCst),round+1);
 if round==1{
 w.eval(r#"Array.from(document.querySelectorAll("button")).find(b=>b.innerText==="重试").click()"#).unwrap();
 wait(||{w.eval(r#"if(document.querySelector("textarea"))window.__TAURI_INTERNALS__.invoke("report",{value:3})"#).unwrap();DOM.load(Ordering::SeqCst)==3});
 }
 w.hide().unwrap();
 if round==0{
 std::thread::sleep(Duration::from_millis(1550));
 assert!(!w.is_visible().unwrap());
 commands::present_settings(&handle);
 assert!(w.is_visible().unwrap());
 w.destroy().unwrap();wait(||handle.get_webview_window("settings").is_none());
 }
 }
 println!("PASS startup, failed secondary query, warm reopen, recreate, retry, no delayed reveal");
 }));
 handle.exit(if passed.is_ok(){0}else{1});
 });
 Ok(())
 }).build(context).unwrap().run(|_,e|yeahshot_lib::keep_tray_alive(e));
}
