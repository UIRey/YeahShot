//! Offline WebView2 integration test. Run from a fresh portable test directory.
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use yeahshot_lib::{
    capture::{CapturedFrame, PhysicalRect},
    commands::{self, text_task, AppState},
    ocr, segment,
};
static PASS: AtomicU64 = AtomicU64::new(0);
#[tauri::command]
fn observed(round: u64, plain: String, value: String) {
    let expected = format!("YeahShot {round}{round}{round}{round}{round}");
    println!("round={round} expected={expected:?} dom_plain={plain:?} dom_droplets={value:?}");
    if plain.trim() == expected {
        PASS.store(round, Ordering::Release);
    }
}
fn main() {
    if ocr::serve_if_worker() {
        return;
    }
    let dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    assert!(dir.join("portable.flag").exists() && !dir.join("data").exists());
    let img = image::open(dir.join("fixture.png")).unwrap().to_rgba8();
    let (width, height) = img.dimensions();
    let mut context = tauri::generate_context!();
    context.config_mut().identifier = "com.yeahshot.text-trial".into();
    context.config_mut().app.windows.clear();
    let state = AppState::new();
    state.settings.write().incognito_mode = true;
    tauri::Builder::default().manage(state).invoke_handler(tauri::generate_handler![
 observed,text_task::pending_text,text_task::ack_text,text_task::finish_text,text_task::spans,text_task::text_image,text_task::recheck_text,commands::ocr_selection
 ]).setup(move|app|{
 let w=WebviewWindowBuilder::new(app,"text-float",WebviewUrl::App("text_float.html".into()))
 .data_directory(dir.join("web")).visible(false).focused(false).focusable(false).skip_taskbar(true).build()?;
 w.set_position(tauri::PhysicalPosition::new(-30000,-30000))?;
 let handle=app.handle().clone();
 std::thread::spawn(move||{
 let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{
 let state=handle.state::<AppState>();
 for round in 1..=5 {
 let raw_rgba=image::open(dir.join(format!("fixture{round}.png"))).unwrap().into_rgba8().into_raw();
 if let Ok(raw_ocr)=ocr::recognize_rgba(&raw_rgba,width,height){
   println!("round={round} ocr_engine={} raw_lines={:?}",raw_ocr.engine_name,raw_ocr.lines.iter().map(|l|(&l.text,l.x.round() as i32,l.width.round() as i32)).collect::<Vec<_>>());
 }
 let frame=Arc::new(CapturedFrame{selection_cache:Default::default(),id:round,origin_x:0,origin_y:0,width,height,primary_scale:1.,rgba:raw_rgba});
 let weak=Arc::downgrade(&frame);
 *state.active_frame.write()=Some(frame);
 let started=Instant::now();
 tauri::async_runtime::block_on(text_task::start_text_task(handle.clone(),round,None,None,PhysicalRect{x:0,y:0,width,height},false)).unwrap();
 println!("handoff_ms={}",started.elapsed().as_millis());
 assert!(weak.upgrade().is_none());
 w.eval(format!(r#"(()=>{{
 const until=Date.now()+18000;
 let stage=0;
 let plain='';
 const button=name=>[...document.querySelectorAll('button')].find(b=>b.textContent===name&&!b.disabled);

 function check(){{
 const el=document.querySelector(".rsBody");
 const error=document.querySelector(".rsError");
 if(el&&el.innerText.includes("{round}")){{
   if(stage===0&&button('分词')){{plain=el.innerText;stage=1;button('分词').click();document.querySelector('[title="截图"]').click()}}
   else if(stage===1&&document.querySelectorAll('.rsWord').length>=2&&document.querySelector('.rsImage img')?.naturalWidth==={width}){{
     const tier=document.querySelector('main')?.dataset.tier;
     const tint=getComputedStyle(document.querySelector('.rsBody')).backgroundColor;
     if(tier && tint.startsWith('rgba')){{
       window.__TAURI_INTERNALS__.invoke('observed',{{round:{round},plain,value:el.innerText+' '+tier+' '+tint}});return;
     }}
   }}
 }}
 if(error||Date.now()>until){{window.__TAURI_INTERNALS__.invoke('observed',{{round:{round},plain,value:error?.innerText||"failed native rendering"}});return}}
 setTimeout(check,30)
 }}check()
 }})()"#)).unwrap();
 while PASS.load(Ordering::Acquire)!=round{assert!(started.elapsed()<Duration::from_secs(22),"OCR timeout");std::thread::sleep(Duration::from_millis(15))}
 println!("ready_ms={} spans={:?}",started.elapsed().as_millis(),segment::spans(&format!("YeahShot  {round}{round}{round}{round}{round}")));
 }
 assert!(state.history.query(None,"",false,10).0.is_empty());
 println!("passed native handoff, frame release, OCR, private history");
 }));
 let _ = w.destroy();
 std::thread::sleep(Duration::from_millis(120));
 handle.exit(if result.is_ok(){0}else{1})
 });
 Ok(())
 }).run(context).unwrap()
}
