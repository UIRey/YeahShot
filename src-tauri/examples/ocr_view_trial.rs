//! Compare packed and borrowed selections with independent caches. Only
//! counts, timing and fingerprints leave this process, never text or pixels.
use std::time::Instant;
use yeahshot_lib::{
    capture::{crop_rgba, CapturedFrame},
    ocr,
};

fn main() {
    if ocr::serve_if_worker() {
        return;
    }
    for (index, path) in std::env::args_os().skip(1).enumerate() {
        let img = image::open(path).unwrap().into_rgba8();
        let (w, h) = img.dimensions();
        let stride = (w + 19) as usize * 4;
        let mut frame = CapturedFrame {
            id: index as u64 + 1,
            width: w + 19,
            height: h + 8,
            origin_x: -150,
            origin_y: 0,
            primary_scale: 1.,
            rgba: vec![211; stride * (h as usize + 8)],
            selection_cache: Default::default(),
        };
        for (y, row) in img.as_raw().chunks_exact(w as usize * 4).enumerate() {
            let start = (y + 3) * stride + 7 * 4;
            frame.rgba[start..start + row.len()].copy_from_slice(row);
        }
        drop(img);
        for height in [h, h.min(39)] {
            let y = 3 + (h - height) / 2;
            let rect = [7, y, w, height];
            let mut reference = None;
            for packed in [true, false, false, true] {
                frame.selection_cache = Default::default();
                let t = Instant::now();
                let result = if packed {
                    let (_, _, bytes) = crop_rgba(&frame, 7, y, w, height).unwrap();
                    frame.selection_cache.recognize(rect, &bytes, w, height)
                } else {
                    ocr::recognize_frame(&frame, rect)
                }
                .unwrap();
                let us = t.elapsed().as_micros();
                assert!(result.0.starts_with("PP-OCRv4"));
                let bytes = serde_json::to_vec(&result).unwrap();
                let hash = bytes.iter().fold(0xcbf29ce484222325u64, |h, b| {
                    (h ^ *b as u64).wrapping_mul(0x100000001b3)
                });
                if let Some(ref prior) = reference {
                    assert!(prior == &bytes, "mismatch image {index} height {height}");
                } else {
                    reference = Some(bytes);
                }
                println!("img={index} w={w} h={height} packed={packed} blocks={} us={us} hash={hash:016x}", result.1.len());
            }
        }
    }
}
