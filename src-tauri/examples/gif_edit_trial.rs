//! Synthetic export trial. No desktop, filesystem output, clipboard or network.
use std::sync::Arc;
use yeahshot_gif_codec::{
    encode_stream,
    postprocess::{export, Canvas, Edit},
    RecordedFrame,
};
use yeahshot_lib::gif_rec::editor::{scale, Timeline};
fn main() {
    let mut seed = 42u32;
    let (w, h) = (512, 256);
    let input = encode_stream(
        w,
        h,
        (0..24).map(|i| {
            let mut rgba = vec![255; (w * h * 4) as usize];
            for p in rgba.chunks_exact_mut(4) {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                p[0] = (seed >> 24) as u8;
                p[1] = i * 8;
                p[2] = 255 - p[0];
            }
            RecordedFrame { rgba, delay_ms: 60 }
        }),
        10,
    )
    .unwrap();
    let bytes = Arc::new(input);
    let timeline = Timeline::build(bytes.clone(), 24).unwrap();
    let limit = 1024 * 1024;
    assert!(bytes.len() > limit);
    assert_eq!(timeline.strip.len(), 10);
    let mut iterations = 0;
    let result = export(
        bytes.clone(),
        (w, h),
        &timeline.delays,
        Edit {
            start: 2,
            end: 21,
            speed: 1.5,
            limit,
            emoji: false,
        },
        scale,
        |_| {
            iterations += 1;
            true
        },
    )
    .unwrap();
    assert!(result.hit && result.bytes.len() <= limit);
    assert_eq!(result.duration, 800);
    let mut decoder = Canvas::new(result.bytes.clone()).unwrap();
    let mut duration = 0;
    while let Some(delay) = decoder.advance().unwrap() {
        assert!(delay >= 20);
        duration += delay
    }
    assert_eq!(duration, 800);
    assert_eq!(decoder.next_index, result.count);
    println!("input={} bytes / 24 frames / 1440ms, thumbs={} bytes, export={} bytes / {} frames / {}ms / {}x{}, encoded steps={}",bytes.len(),timeline.strip.iter().map(Vec::len).sum::<usize>(),result.bytes.len(),result.count,duration,result.w,result.h,iterations)
}
