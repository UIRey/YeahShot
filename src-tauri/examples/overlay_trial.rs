//! Isolated renderer benchmark. Synthetic by default. --desktop --visible
//! captures both screens in memory and clips output to the test patch.
//! No global hotkeys, clipboard changes, capture files or user history.
//! Build with --features tauri/custom-protocol after npm run build.
use yeahshot_lib::capture::{CaptureMode, CaptureReadyPayload, MonitorRegion};
use std::sync::Arc;
use yeahshot_lib::capture::CapturedFrame;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tauri::{Emitter, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

static PAINTED: AtomicU64 = AtomicU64::new(0);
static READS: AtomicU64 = AtomicU64::new(0);

#[tauri::command]
fn get_pending_capture() -> Option<CaptureReadyPayload> {
    None
}
#[tauri::command]
fn cancel_translation() {}
#[tauri::command]
fn reveal_overlay(session_id: u64) {
    PAINTED.store(session_id, Ordering::Release);
}

static VERIFIED: AtomicU64 = AtomicU64::new(0);
#[tauri::command]
fn verify_pixels(round:u64, mismatches:u32) {
    assert_eq!(mismatches,0);
    assert_eq!(round, VERIFIED.fetch_add(1,Ordering::Relaxed)+1);
}
static FALLBACKS: AtomicU64 = AtomicU64::new(0);
static SHARED: AtomicU64 = AtomicU64::new(0);
struct Fixture{
    bg:Vec<u8>,
    visible:bool,
    current:parking_lot::Mutex<Option<Arc<CapturedFrame>>>,
}
impl Fixture{
    fn frame(&self,id:u64)->Arc<CapturedFrame>{
        if let Some(frame)=self.current.lock().as_ref(){
            assert_eq!(frame.id,id);
            return frame.clone()
        }
        let mut rgba=self.bg.clone();
        self.mark(&mut rgba,id);
        Arc::new(CapturedFrame{rgba,id,width:3840,height:1080,origin_x:0,origin_y:0,primary_scale:1.,selection_cache:Default::default()})
    }
    fn mark(&self,bytes:&mut [u8],id:u64){
        let (w,h)=(3840,1080);
        let visible=self.visible;
            if visible {
                let color = if id%2==0 {[80,110,142,255]} else {[142,110,80,255]};
                for y in (h as usize-160)..h as usize {
                    for (x,px) in bytes[y*w as usize*4..y*w as usize*4+160*4].chunks_exact_mut(4).enumerate() {
                        if self.bg.is_empty(){
                            let warm=(id%2==1)==(x<32);
                            px.copy_from_slice(if warm { &[220,98,30,255] }else{ &[30,98,220,255] });
                        }else{
                            px.copy_from_slice(&color);
                        }
                    }
                }
            }

    }
}
#[tauri::command]
async fn post_capture_frame(window:tauri::WebviewWindow,session_id:u64)->bool{
    #[cfg(windows)]
    {
        use tauri::Manager;
        if std::env::var_os("YEAHSHOT_DISABLE_SHARED_FRAME").is_some(){return false;}
        let frame=window.state::<Arc<Fixture>>().frame(session_id);
        READS.store(session_id,Ordering::Relaxed);
        if yeahshot_lib::shared_frame::send(window,frame).await{
            SHARED.fetch_add(1,Ordering::Relaxed);
            return true;
        }
    }
    false
}
fn main() {
    let mut context = tauri::generate_context!();
    context.config_mut().app.windows.clear();
    context.config_mut().identifier = "com.yeahshot.overlay-trial".into();
    let visible = cfg!(windows) && std::env::args().any(|s| s == "--visible");
    if std::env::args().nth(1).as_deref()==Some("--verify") {
        assert!(visible, "pixel verification needs --verify --visible");
    }
    let desktop=std::env::args().any(|s|s=="--desktop");
    if desktop{assert!(visible && !std::env::args().any(|s|s=="--verify"));}
    let shrink = std::env::args().any(|s| s == "--shrink");
    // Optional idle sampling after every ten hides. Compare the same
    // sequence with and without --shrink, including the next reveal.
    let idle_probe = std::env::args().any(|s| s == "--idle-probe");
    let (w, h) = (3840u32, 1080u32);
    let mut bg = if desktop {Vec::new()}else{vec![255u8; w as usize * h as usize * 4]};
    for (i, pixel) in bg.chunks_exact_mut(4).enumerate() {
        pixel[0] = (i / 123) as u8;
        pixel[1] = (i / 7384) as u8;
        pixel[2] = (i % 557) as u8;
    }
    let bg=Arc::new(Fixture{bg,visible,current:Default::default()});
    let fixture=bg.clone();
    tauri::Builder::default()
        .manage(bg.clone())
        .register_uri_scheme_protocol("capture", move |_, request| {
            assert!(request.uri().path().starts_with("/frame/"));
            let id=request.uri().path().rsplit('/').next().unwrap().parse::<u64>().unwrap();
            READS.store(id, Ordering::Relaxed);
            FALLBACKS.fetch_add(1, Ordering::Relaxed);
            let bytes=match Arc::try_unwrap(bg.frame(id)){Ok(frame)=>frame.rgba,Err(frame)=>frame.rgba.clone()};
            tauri::http::Response::builder()
                .header("Content-Type", "application/octet-stream")
                .header("Access-Control-Allow-Origin", "*")
                .header("Cache-Control", "no-store")
                .body(bytes)
                .unwrap()
        })
        .invoke_handler(tauri::generate_handler![
            verify_pixels,
            post_capture_frame,
            get_pending_capture,
            cancel_translation,
            reveal_overlay
        ])
        .setup(move |app| {
            let overlay =
                WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))
                    // Only for the isolated synthetic window. Run each variant
                    // in a fresh process to avoid shared renderer state.
                    .initialization_script(match std::env::args().nth(1).as_deref() {
                        Some("--verify") => r#"
                            let round=0;
                            const put=CanvasRenderingContext2D.prototype.putImageData;
                            CanvasRenderingContext2D.prototype.putImageData=function(image,...args){
                                if(this.canvas.hasAttribute('data-frame-id')){
                                    ++round;
                                    const data=image.data;
                                    const color=round%2===0?[80,110,142]:[142,110,80];
                                    let mismatches=Number(data.length!==3840*1080*4);
                                    for(let p=0;p<3840*1080;p++){
                                        const marker=p>=3840*920 && p%3840<160;
                                        const i=p*4;
                                        if(data[i]!== (marker?color[0]:((p/123)&255))
                                            || data[i+1]!== (marker?color[1]:((p/7384)&255))
                                            || data[i+2]!== (marker?color[2]:((p%557)&255))
                                            || data[i+3]!==255) mismatches++;
                                    }
                                    window.__TAURI_INTERNALS__.invoke("verify_pixels",{round,mismatches});
                                }
                                return put.call(this,image,...args);
                            };"#,
                        Some("--cpu") => r#"
                            const original = HTMLCanvasElement.prototype.getContext;
                            HTMLCanvasElement.prototype.getContext = function(type, opts) {
                                if(type === '2d' && this.hasAttribute('data-frame-id'))
                                    opts = {...opts, willReadFrequently:true};
                                return original.call(this,type,opts);
                            };"#,
                        Some("--readback") => r#"
                            const put = CanvasRenderingContext2D.prototype.putImageData;
                            CanvasRenderingContext2D.prototype.putImageData = function(...args) {
                                put.apply(this,args);
                                if(this.canvas.hasAttribute('data-frame-id')) this.getImageData(0,0,1,1);
                            };"#,
                        _ => "",
                    })
                    .data_directory(std::env::temp_dir().join("yeahshot-overlay-trial"))
                    .transparent(true)
                    .decorations(false)
                    .shadow(false)
                    .skip_taskbar(true)
                    .visible(false)
                    .focused(false)
                    .focusable(false)
                    .resizable(false)
                    .build()?;
            #[cfg(windows)]
            let x=unsafe {
                use windows::Win32::UI::WindowsAndMessaging::*;
                GetSystemMetrics(SM_CXSCREEN)-64
            };
            #[cfg(not(windows))]
            let x=0;
            if visible {
                overlay.set_always_on_top(true)?;
                overlay.set_position(PhysicalPosition::new(x, -((h as i32)-64)))?;
            } else {
                overlay.set_position(PhysicalPosition::new(-30000,-30000))?;
            }
            overlay.set_ignore_cursor_events(true)?;
            #[cfg(windows)]
            if desktop {
                use windows::Win32::{Foundation::HWND,Graphics::Gdi::*};
                overlay.set_size(PhysicalSize::new(w,h))?;
                unsafe {
                    let clip=CreateRectRgn(0,h as i32-64,64,h as i32);
                    assert!(!clip.is_invalid());
                    assert_ne!(SetWindowRgn(HWND(overlay.hwnd()?.0),clip,false),0);
                }
            }
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let sleep = |ms| std::thread::sleep(Duration::from_millis(ms));
                sleep(2600);
                let rounds = std::env::var("PRISMSHOT_TRIAL_ROUNDS").ok().and_then(|s| s.parse::<u64>().ok()).unwrap_or(if visible {12}else{45});
                for id in 1..=rounds {
                    let t = Instant::now();
                    let shot=desktop.then(||yeahshot_lib::capture::capture_virtual_desktop().unwrap());
                    let capture_us=t.elapsed().as_micros();
                    overlay.set_size(PhysicalSize::new(w, h)).unwrap();
                    let mut payload = CaptureReadyPayload {
                        gif_recording:false,
                        id,
                        mode: CaptureMode::Screenshot,
                        width: w,
                        height: h,
                        origin_x: 0,
                        origin_y: 0,
                        scale_factor: 1.,
                        cursor_x: 450,
                        cursor_y: 360,
                        glass_tier: "L2".into(),
                        adaptive_glass: true,
                        vlm_enabled: false,
                        ai_phrase_align: true,
                        nest_depth: 1,
                        nested_hotkey: "Alt+F1".into(),
                        prompt_template_id: "general".into(),
                        color_format: "HEX".into(),
                        target_lang: "auto".into(),
                        monitors: vec![MonitorRegion {
                            x: 0,
                            y: 0,
                            width: w,
                            height: h,
                            scale_factor: 1.,
                            is_primary: true,
                        }],
                        detected_windows: vec![],
                        auto_select_rect: None,
                    };
                    if let Some(mut vd)=shot{
                        assert_eq!((vd.frame.width,vd.frame.height),(w,h));
                        assert_eq!(vd.frame.id,id);
                        let frame=Arc::get_mut(&mut vd.frame).unwrap();
                        fixture.mark(&mut frame.rgba,id);
                        payload.monitors=vd.monitors;
                        payload.detected_windows=vd.detected_windows;
                        *fixture.current.lock()=Some(vd.frame);
                        println!("capture_us={capture_us} single={}",vd.single_read);
                    }
                    overlay
                        .emit_to("overlay", "capture-ready", &payload)
                        .unwrap();
                    while PAINTED.load(Ordering::Acquire) != id {
                        if t.elapsed() > Duration::from_secs(3) {
                            eprintln!("timeout session={id}");
                            handle.exit(2);
                            return;
                        }
                        sleep(1);
                    }
                    if READS.load(Ordering::Relaxed) != id {
                        eprintln!("protocol miss");
                        handle.exit(3);
                        return;
                    }
                    overlay.show().unwrap();
                    println!("round={id} us={}", t.elapsed().as_micros());
                    #[cfg(windows)]
                    if visible {
                        use windows::Win32::{Graphics::{Dwm::DwmFlush,Gdi::*},Foundation::HWND};
                        let mut checks=Vec::new();
                        let mut first=0;
                        for _ in 0..5 {
                            unsafe {
                                DwmFlush().unwrap();
                                let dc=GetDC(HWND::default());
                                let rgb=GetPixel(dc,x+if desktop{16}else{30},30).0;
                                let neighbor=if desktop{GetPixel(dc,x+48,30).0}else{0};
                                let _=ReleaseDC(HWND::default(),dc);
                                let rb=|v:u32|(v&255) as i32-((v>>16)&255) as i32;
                                let diff=rb(rgb)-rb(neighbor);
                                let threshold=if desktop{100}else{20};
                                if first==0 && diff.abs()>=threshold && (diff>0)==(id%2==1){first=t.elapsed().as_micros();}
                                checks.push(if diff.abs()<threshold {0} else if (diff>0)==(id%2==1) {1} else {-1});
                            }
                        }
                        println!("paint {id} {checks:?} seen_us={first}");
                    }
                    sleep(100);
                    overlay.hide().unwrap();
                    fixture.current.lock().take();
                    overlay.emit_to("overlay", "overlay-hidden", id).unwrap();
                    if shrink {
                        overlay.set_size(PhysicalSize::new(1u32, 1u32)).unwrap();
                    }
                    sleep(110);
                    if idle_probe && id % 10 == 0 {
                        println!("idle_start={id}");
                        sleep(5000);
                        println!("idle_end={id}");
                    }
                }
                if std::env::args().nth(1).as_deref()==Some("--verify"){
                    assert_eq!(VERIFIED.load(Ordering::Relaxed),rounds);
                    println!("verified={} RGBA frames",rounds);
                }
                println!("idle shared={} protocol={}",SHARED.load(Ordering::Relaxed),FALLBACKS.load(Ordering::Relaxed));
                if !visible { sleep(10000); }
                handle.exit(0);
            });
            Ok(())
        })
        .run(context)
        .expect("overlay trial");
}
