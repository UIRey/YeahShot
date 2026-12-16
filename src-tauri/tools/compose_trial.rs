//! Compile from src-tauri/tools with rustc --edition 2021 -C opt-level=s.
#[allow(dead_code)]
#[path = "../src/capture/compose.rs"]
mod compose;
use compose::{compose, RawMonitorCapture};
use std::{hint::black_box, time::Instant};

fn old(raw_list: Vec<RawMonitorCapture>, vd_x: i32, vd_y: i32, vd_w: u32, vd_h: u32) -> Vec<u8> {
    let total_pixels = (vd_w as usize) * (vd_h as usize);
    let mut canvas = vec![0u8; total_pixels * 4];
    for px in canvas.chunks_exact_mut(4) {
        px[0] = 2;
        px[1] = 6;
        px[2] = 23;
        px[3] = 255;
    }
    let dst_stride = (vd_w as usize) * 4;
    for m in &raw_list {
        let off_x = (m.x - vd_x).max(0) as usize;
        let off_y = (m.y - vd_y).max(0) as usize;
        let src_stride = (m.w as usize) * 4;
        for row in 0..(m.h as usize) {
            let dy = off_y + row;
            if dy >= vd_h as usize {
                break;
            }
            let src_start = row * src_stride;
            let dst_start = dy * dst_stride + off_x * 4;
            let copy_bytes = src_stride.min(dst_stride.saturating_sub(off_x * 4));
            canvas[dst_start..dst_start + copy_bytes]
                .copy_from_slice(&m.rgba[src_start..src_start + copy_bytes]);
        }
    }
    canvas
}
fn main() {
    for (name, w, h, coords) in [
        ("single", 1920, 1080, vec![(0, 0)]),
        ("dual", 3840, 1080, vec![(1920, 0), (0, 0)]),
        ("offset", 3840, 1191, vec![(0, 111), (1920, 0)]),
        ("vertical", 1920, 2160, vec![(0, 1080), (0, 0)]),
    ] {
        let fixture = (0..1920usize * 1080 * 4)
            .map(|i| (i / 7 + i % 91) as u8)
            .collect::<Vec<_>>();
        let make = || {
            coords
                .iter()
                .enumerate()
                .map(|(i, &(x, y))| {
                    let mut rgba = fixture.clone();
                    rgba[1] = i as u8;
                    RawMonitorCapture {
                        x,
                        y,
                        w: 1920,
                        h: 1080,
                        scale: 1.,
                        is_primary: i == 0,
                        rgba,
                    }
                })
                .collect::<Vec<_>>()
        };
        let expected = old(make(), 0, 0, w, h);
        for i in 0..65 {
            for optimized in [i % 2 == 0, i % 2 != 0] {
                let input = black_box(make());
                let run = black_box(if optimized { compose } else { old });
                let t = Instant::now();
                let result = run(input, 0, 0, w, h);
                let ns = t.elapsed().as_nanos();
                assert!(result == expected);
                if i >= 5 {
                    println!("layout={name} optimized={optimized} ns={ns}");
                }
            }
        }
    }
}
