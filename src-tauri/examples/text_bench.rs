//! Isolated offscreen WebView2 benchmark:
//! - 10 cold creates (handoff_ms + ocr_ready_ms)
//! - 10 warm reuses (handoff_ms + ocr_ready_ms)
//! - 20 create/destroy cycles + 30s settle memory telemetry (Private Commit & Working Set)
//! Run from a fresh portable temp directory via tests/nativeTextBench.ps1.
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
    ocr,
};

static READY_MARK: AtomicU64 = AtomicU64::new(0);

#[tauri::command]
fn bench_ready(seq: u64, text: String) {
    if text.trim().starts_with("YeahShot") {
        READY_MARK.store(seq, Ordering::Release);
    }
}

fn percentile(sorted: &[u128], p: f64) -> u128 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = (((sorted.len() - 1) as f64) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

#[cfg(windows)]
fn process_memory_mb(_pid: u32) -> (f64, f64) {
    #[repr(C)]
    #[derive(Default)]
    struct PmcEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, ppsmem_counters: *mut PmcEx, cb: u32) -> i32;
    }
    unsafe {
        let mut pmc = PmcEx {
            cb: std::mem::size_of::<PmcEx>() as u32,
            ..Default::default()
        };
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) == 0 {
            return (0.0, 0.0);
        }
        (
            pmc.private_usage as f64 / (1024.0 * 1024.0),
            pmc.working_set_size as f64 / (1024.0 * 1024.0),
        )
    }
}

#[cfg(not(windows))]
fn process_memory_mb(_pid: u32) -> (f64, f64) {
    (0.0, 0.0)
}

fn wait_ready(w: &tauri::WebviewWindow, seq: u64, expected_digit: u64, started: Instant) -> u128 {
    w.eval(format!(
        r#"(()=>{{
            const until = Date.now() + 18000;
            function poll(){{
                const el = document.querySelector('.rsBody');
                if (el && el.innerText.includes('YeahShot') && el.innerText.includes('{expected_digit}')) {{
                    window.__TAURI_INTERNALS__.invoke('bench_ready', {{ seq: {seq}, text: el.innerText }});
                    return;
                }}
                if (Date.now() > until) return;
                setTimeout(poll, 15);
            }}
            poll();
        }})()"#
    ))
    .unwrap();
    while READY_MARK.load(Ordering::Acquire) != seq {
        assert!(started.elapsed() < Duration::from_secs(20), "bench_ready timeout on seq={seq}");
        std::thread::sleep(Duration::from_millis(8));
    }
    started.elapsed().as_millis()
}

fn main() {
    if ocr::serve_if_worker() {
        return;
    }
    let dir = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    assert!(dir.join("portable.flag").exists());
    let img = image::open(dir.join("fixture1.png")).unwrap().to_rgba8();
    let (width, height) = img.dimensions();
    let raw_bytes = img.into_raw();

    let mut context = tauri::generate_context!();
    context.config_mut().identifier = "com.yeahshot.text-bench".into();
    context.config_mut().app.windows.clear();
    let state = AppState::new();
    state.settings.write().incognito_mode = true;

    tauri::Builder::default()
        .manage(state)
        .on_window_event(yeahshot_lib::handle_window_event)
        .invoke_handler(tauri::generate_handler![
            bench_ready,
            text_task::pending_text,
            text_task::ack_text,
            text_task::finish_text,
            text_task::spans,
            text_task::text_image,
            text_task::recheck_text,
            commands::ocr_selection
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let h_exit = handle.clone();
            let dir_c = dir.clone();
            let raw_c = raw_bytes.clone();
            std::thread::spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                    let state = handle.state::<AppState>();
                    let pid = std::process::id();
                    let (base_priv, base_ws) = process_memory_mb(pid);
                    println!(
                        "MEM stage=baseline host_priv_mb={base_priv:.2} host_ws_mb={base_ws:.2} windows={} active_frame={}",
                        handle.webview_windows().len(),
                        state.active_frame.read().is_some()
                    );

                    // Phase A: 10 cold creates (offscreen window created fresh per round, destroyed after ready)
                    let mut cold_handoff = Vec::new();
                    let mut cold_ready = Vec::new();
                    let mut seq = 0u64;
                    for i in 1..=10u64 {
                        seq += 1;
                        let frame = Arc::new(CapturedFrame {
                            selection_cache: Default::default(),
                            id: seq,
                            origin_x: 0,
                            origin_y: 0,
                            width,
                            height,
                            primary_scale: 1.,
                            rgba: raw_c.clone(),
                        });
                        let weak = Arc::downgrade(&frame);
                        *state.active_frame.write() = Some(frame);
                        let started = Instant::now();
                        let w = WebviewWindowBuilder::new(
                            &handle,
                            "text-float",
                            WebviewUrl::App("text_float.html".into()),
                        )
                        .data_directory(dir_c.join("web"))
                        .visible(false)
                        .focused(false)
                        .focusable(false)
                        .skip_taskbar(true)
                        .build()
                        .unwrap();
                        let _ = w.set_position(tauri::PhysicalPosition::new(-30000, -30000));
                        tauri::async_runtime::block_on(text_task::start_text_task(
                            handle.clone(),
                            seq,
                            None,
                            None,
                            PhysicalRect { x: 0, y: 0, width, height },
                            false,
                        ))
                        .unwrap();
                        let h_ms = started.elapsed().as_millis();
                        assert!(weak.upgrade().is_none(), "fullscreen frame leaked on cold round {i}");
                        let r_ms = wait_ready(&w, seq, 1, started);
                        cold_handoff.push(h_ms);
                        cold_ready.push(r_ms);
                        let _ = w.destroy();
                        // Wait until window is unregistered before next cold create
                        let wait_dead = Instant::now();
                        while handle.get_webview_window("text-float").is_some()
                            && wait_dead.elapsed() < Duration::from_secs(3)
                        {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        std::thread::sleep(Duration::from_millis(40));
                    }

                    // Phase B: 10 warm reuses (single offscreen window kept alive across 10 tasks)
                    let mut warm_handoff = Vec::new();
                    let mut warm_ready = Vec::new();
                    let w = WebviewWindowBuilder::new(
                        &handle,
                        "text-float",
                        WebviewUrl::App("text_float.html".into()),
                    )
                    .data_directory(dir_c.join("web"))
                    .visible(false)
                    .focused(false)
                    .focusable(false)
                    .skip_taskbar(true)
                    .build()
                    .unwrap();
                    let _ = w.set_position(tauri::PhysicalPosition::new(-30000, -30000));
                    for i in 1..=10u64 {
                        seq += 1;
                        let frame = Arc::new(CapturedFrame {
                            selection_cache: Default::default(),
                            id: seq,
                            origin_x: 0,
                            origin_y: 0,
                            width,
                            height,
                            primary_scale: 1.,
                            rgba: raw_c.clone(),
                        });
                        let weak = Arc::downgrade(&frame);
                        *state.active_frame.write() = Some(frame);
                        let started = Instant::now();
                        tauri::async_runtime::block_on(text_task::start_text_task(
                            handle.clone(),
                            seq,
                            None,
                            None,
                            PhysicalRect { x: 0, y: 0, width, height },
                            false,
                        ))
                        .unwrap();
                        let h_ms = started.elapsed().as_millis();
                        assert!(weak.upgrade().is_none(), "fullscreen frame leaked on warm round {i}");
                        let r_ms = wait_ready(&w, seq, 1, started);
                        warm_handoff.push(h_ms);
                        warm_ready.push(r_ms);
                    }
                    let _ = w.destroy();
                    std::thread::sleep(Duration::from_millis(120));

                    // Phase C: 20 full create/destroy cycles for memory trend
                    for cycle in 1..=20u64 {
                        seq += 1;
                        let frame = Arc::new(CapturedFrame {
                            selection_cache: Default::default(),
                            id: seq,
                            origin_x: 0,
                            origin_y: 0,
                            width,
                            height,
                            primary_scale: 1.,
                            rgba: raw_c.clone(),
                        });
                        *state.active_frame.write() = Some(frame);
                        let cw = WebviewWindowBuilder::new(
                            &handle,
                            "text-float",
                            WebviewUrl::App("text_float.html".into()),
                        )
                        .data_directory(dir_c.join("web"))
                        .visible(false)
                        .focused(false)
                        .focusable(false)
                        .skip_taskbar(true)
                        .build()
                        .unwrap();
                        let _ = cw.set_position(tauri::PhysicalPosition::new(-30000, -30000));
                        let started = Instant::now();
                        tauri::async_runtime::block_on(text_task::start_text_task(
                            handle.clone(),
                            seq,
                            None,
                            None,
                            PhysicalRect { x: 0, y: 0, width, height },
                            false,
                        ))
                        .unwrap();
                        let _ = wait_ready(&cw, seq, 1, started);
                        let _ = cw.destroy();
                        let wait_dead = Instant::now();
                        while handle.get_webview_window("text-float").is_some()
                            && wait_dead.elapsed() < Duration::from_secs(3)
                        {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        if matches!(cycle, 1 | 5 | 10 | 15 | 20) {
                            let (p_mb, w_mb) = process_memory_mb(pid);
                            println!(
                                "MEM stage=cycle_{cycle} host_priv_mb={p_mb:.2} host_ws_mb={w_mb:.2} windows={} active_frame={}",
                                handle.webview_windows().len(),
                                state.active_frame.read().is_some()
                            );
                        }
                    }

                    // 30-second settle check
                    std::thread::sleep(Duration::from_secs(30));
                    let (end_priv, end_ws) = process_memory_mb(pid);
                    println!(
                        "MEM stage=after_30s host_priv_mb={end_priv:.2} host_ws_mb={end_ws:.2} windows={} active_frame={}",
                        handle.webview_windows().len(),
                        state.active_frame.read().is_some()
                    );

                    cold_handoff.sort_unstable();
                    cold_ready.sort_unstable();
                    warm_handoff.sort_unstable();
                    warm_ready.sort_unstable();
                    println!(
                        "SUMMARY cold_handoff_p50={}ms cold_handoff_p95={}ms cold_ready_p50={}ms cold_ready_p95={}ms",
                        percentile(&cold_handoff, 0.5),
                        percentile(&cold_handoff, 0.95),
                        percentile(&cold_ready, 0.5),
                        percentile(&cold_ready, 0.95)
                    );
                    println!(
                        "SUMMARY warm_handoff_p50={}ms warm_handoff_p95={}ms warm_ready_p50={}ms warm_ready_p95={}ms",
                        percentile(&warm_handoff, 0.5),
                        percentile(&warm_handoff, 0.95),
                        percentile(&warm_ready, 0.5),
                        percentile(&warm_ready, 0.95)
                    );
                    assert_eq!(handle.webview_windows().len(), 0);
                    assert!(state.active_frame.read().is_none());
                    assert!(state.history.query(None, "", false, 10).0.is_empty());
                    println!("BENCH_OK");
                }));
                std::thread::sleep(Duration::from_millis(150));
                h_exit.exit(if result.is_ok() { 0 } else { 1 });
            });
            Ok(())
        })
        .build(context)
        .unwrap()
        .run(|_, event| yeahshot_lib::keep_tray_alive(event));
}
