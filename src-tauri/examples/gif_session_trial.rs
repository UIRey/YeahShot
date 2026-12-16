//! Exercise the real GIF session without capturing a user's desktop.
//! Usage: gif_session_trial input.png 1920 450 [noise]
//! Set YEAHSHOT_STREAM_GIF=1 when exercising the opt-in path.
#[allow(dead_code, unused_imports)]
#[path = "../src/gif_rec/mod.rs"]
mod gif_rec;
use gif_rec::{GifRecConfig, GifRecPhase, GifRecSession};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let width: u32 = args[2].parse().unwrap();
    let height = width * 9 / 16;
    let count: u32 = args[3].parse().unwrap();
    assert!((1..=720).contains(&count) && (16..=1920).contains(&width));
    let noise = args.get(4).is_some_and(|v| v == "noise");
    let img = image::open(&args[1]).unwrap().into_rgba8();
    let big = image::imageops::resize(
        &img,
        width,
        height * 2,
        image::imageops::FilterType::Triangle,
    );
    drop(img);
    let config = GifRecConfig {
        show_cursor: false,
        scale_preset: "original".into(),
        fps: 15,
    };
    let mut s = GifRecSession::new(0, 0, width, height, config);
    s.phase = GifRecPhase::Recording;
    assert!(
        s.start_incremental(),
        "unsupported size or CPU; check opt-in"
    );
    let start = Instant::now();
    let mut seed = 123u32;
    let mut peak_suffix = 0;
    let mut worst = Duration::ZERO;
    let mut pressure = 0;
    for i in 0..count {
        let deadline = start + Duration::from_secs_f64(i as f64 / 15.);
        std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        let y = (i % 60).min(60 - i % 60) * height / 30;
        let mut frame = image::imageops::crop_imm(&big, 0, y, width, height)
            .to_image()
            .into_raw();
        if noise {
            for px in frame.chunks_exact_mut(4) {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                px[..3].copy_from_slice(&seed.to_le_bytes()[1..]);
            }
        }
        let done = s.push_raw_frame(frame, 67, None);
        worst = worst.max(deadline.elapsed());
        peak_suffix = peak_suffix.max(s.frames.len());
        if s.frames.len() > 1 {
            pressure += 1;
        }
        if done {
            break;
        }
    }
    let n = s.frame_count();
    let tail = s.take_frames();
    let outstanding = tail.len();
    let worker = s.live.take().unwrap();
    let finish = Instant::now();
    let bytes = tauri::async_runtime::block_on(worker.finish(tail, n)).unwrap();
    let stop = finish.elapsed();
    let elapsed = start.elapsed();
    let hash = bytes.iter().fold(0xcbf29ce484222325u64, |h, p| {
        (h ^ *p as u64).wrapping_mul(0x100000001b3)
    });
    println!("width={width} frames={n} noise={noise} pressure={pressure} peak_suffix={peak_suffix} pending={outstanding} worst_lag_ms={} stop_ms={} elapsed_ms={} bytes={} fnv={hash:x}",worst.as_millis(),stop.as_millis(),elapsed.as_millis(),bytes.len());
}
