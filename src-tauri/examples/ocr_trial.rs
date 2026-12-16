//! Repeatable OCR driver. Only output fingerprints are logged, never text.
use yeahshot_lib::ocr;
use std::{
    thread::sleep,
    time::{Duration, Instant},
};
fn main() {
    if ocr::serve_if_worker() {
        return;
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_time()
        .build()
        .unwrap();
    let _entered = rt.enter();
    let mut args = std::env::args_os().skip(1);
    let n = args
        .next()
        .unwrap()
        .to_str()
        .unwrap()
        .parse::<usize>()
        .unwrap();
    let inputs = args
        .map(|path| image::open(path).unwrap().into_rgba8())
        .collect::<Vec<_>>();
    assert!(!inputs.is_empty() && n > 0);
    if std::env::var_os("PRISMSHOT_TRIAL_CACHE").is_some() {
        for img in inputs {
            cache_trial(img, n);
        }
        return;
    }
    println!("stage loaded");
    sleep(Duration::from_millis(300));
    for round in 0..n {
        for (i, img) in inputs.iter().enumerate() {
            let (w, h) = img.dimensions();
            let t = Instant::now();
            let result = ocr::recognize_rgba(img.as_raw(), w, h).unwrap();
            let us = t.elapsed().as_micros();
            assert!(result.engine_name.starts_with("PP-OCRv4"));
            let mut hash = 0xcbf29ce484222325u64;
            let mut update = |bytes: &[u8]| {
                for b in bytes {
                    hash = (hash ^ *b as u64).wrapping_mul(0x100000001b3);
                }
            };
            for line in &result.lines {
                for x in [line.x, line.y, line.width, line.height] {
                    update(&x.to_le_bytes());
                }
                update(&(line.text.len() as u64).to_le_bytes());
                update(line.text.as_bytes());
            }
            println!(
                "run={round} img={i} size={w}x{h} lines={} fnv={hash:016x} us={us}",
                result.lines.len()
            );
        }
    }
    println!("stage warm");
    sleep(Duration::from_millis(1150));
    ocr::unload_if_idle(1);
    println!("stage unloaded");
    sleep(Duration::from_millis(550));
}

fn cache_trial(img: image::RgbaImage, n: usize) {
    use yeahshot_lib::capture::{crop_rgba, CapturedFrame};
    let (w, h) = img.dimensions();
    let frame = CapturedFrame {
        selection_cache: Default::default(),
        id: 1,
        origin_x: 0,
        origin_y: 0,
        width: w,
        height: h,
        primary_scale: 1.,
        rgba: img.into_raw(),
    };
    let key = [0, 0, w, h];
    let cache = &frame.selection_cache;
    let cropped = || {
        let (cw, ch, rgba) = crop_rgba(&frame, 0, 0, w, h).unwrap();
        cache.recognize(key, &rgba, cw, ch).unwrap()
    };
    let first = cropped();
    assert!(!first.1.is_empty());
    let reference = serde_json::to_vec(&first).unwrap();
    for round in 0..n {
        for direct in [round % 2 == 0, round % 2 != 0] {
            let t = Instant::now();
            let result = if direct {
                cache.cached(key).unwrap()
            } else {
                cropped()
            };
            let ns = t.elapsed().as_nanos();
            assert_eq!(serde_json::to_vec(&result).unwrap(), reference);
            println!("size={w}x{h} direct={direct} ns={ns}");
        }
    }
}
