//! Scroll over a local image at 15 FPS. Never drop frames to mask backpressure.
//! Usage: gif_trial.exe input.png 960 450
use yeahshot_lib::gif_rec::{encode_stream, RecordedFrame};
use std::{
    sync::mpsc::{sync_channel, TrySendError},
    thread,
    time::{Duration, Instant},
};
fn main() {
    let mut args = std::env::args().skip(1);
    let img = image::open(args.next().expect("input PNG"))
        .expect("image")
        .into_rgba8();
    let w: u32 = args.next().unwrap_or("960".into()).parse().unwrap();
    let count: u32 = args.next().unwrap_or("450".into()).parse().unwrap();
    let h = w * 9 / 16;
    let big = image::imageops::resize(&img, w, h * 2, image::imageops::FilterType::Triangle);
    drop(img);
    let (tx, rx) = sync_channel(3);
    let worker = thread::spawn(move || encode_stream(w, h, rx.into_iter(), 10).unwrap());
    let start = Instant::now();
    let mut stalled = 0;
    let mut worst = Duration::ZERO;
    for i in 0..count {
        let deadline = start + Duration::from_secs_f64(i as f64 / 15.);
        thread::sleep(deadline.saturating_duration_since(Instant::now()));
        let y = (i % 60).min(60 - i % 60) * h / 30;
        let frame = RecordedFrame {
            rgba: image::imageops::crop_imm(&big, 0, y, w, h)
                .to_image()
                .into_raw(),
            delay_ms: 67,
        };
        match tx.try_send(frame) {
            Ok(()) => {}
            Err(TrySendError::Full(f)) => {
                stalled += 1;
                tx.send(f).unwrap();
            }
            Err(TrySendError::Disconnected(_)) => panic!("worker stopped"),
        }
        worst = worst.max(deadline.elapsed());
    }
    drop(tx);
    let stop = Instant::now();
    let bytes = worker.join().unwrap();
    let tail = stop.elapsed();
    let elapsed = start.elapsed();
    let hash = bytes.iter().fold(0xcbf29ce484222325u64, |h, p| {
        (h ^ *p as u64).wrapping_mul(0x100000001b3)
    });
    println!("w={w} frames={count} blocked={stalled} worst_lag_ms={} stop_ms={} elapsed_ms={} bytes={} capacity={} fnv={hash:x}",worst.as_millis(),tail.as_millis(),elapsed.as_millis(),bytes.len(),bytes.capacity());
}
