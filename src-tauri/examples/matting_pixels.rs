#[path = "../src/matting/edge.rs"]
mod edge;
#[path = "../src/matting/color.rs"]
mod color;
#[path = "../src/matting/predict.rs"]
mod predict;
#[path = "../src/matting/refine.rs"]
mod refine;
use color::{detect, remove, Seed};
use image::{GrayImage, Luma, Rgba, RgbaImage};
use std::time::Instant;

// Compare a local fixture through the packaged worker and production filter.
// Use an isolated portable directory with the checked model.
fn fixture(args: &[String]) {
    use std::process::{Command, Stdio};
    let src = image::open(&args[1]).unwrap().to_rgba8();

    for mode in ["general", "retry"] {
        let mut proc = Command::new(&args[2])
            .args(["--yeahshot-matting-worker-v1", mode])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = proc.stdin.take().unwrap();
        let pred = predict::predict(
            &src,
            mode == "retry",
            &mut stdin,
            proc.stdout.as_mut().unwrap(),
        )
        .unwrap();
        drop(stdin);
        assert!(proc.wait().unwrap().success());
        let alpha = refine::guided(&src, &pred).unwrap();
        let mut out = src.clone();
        edge::clean(&src, &alpha, &mut out);
        for (pixel, original) in out.pixels_mut().zip(src.pixels()) {
            pixel[3] = ((pixel[3] as u16 * original[3] as u16 + 127) / 255) as u8;
        }
        let bounds = refine::bounds(&out);
        println!("{mode} {bounds:?}");
        out.save(format!("{}-{mode}.png", args[3])).unwrap();
    }
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.len() == 4 {
        return fixture(&args);
    }
    let src = RgbaImage::from_fn(1920, 1080, |x, y| {
        if (500..1420).contains(&x) && (180..900).contains(&y) {
            Rgba([10, 40, 90, 255])
        } else {
            Rgba([255; 4])
        }
    });
    let bg = detect(&src).unwrap();
    assert!(bg.confident);
    let mut result = src.clone();
    let mut mask = vec![255; src.len() / 4];
    let now = Instant::now();
    remove(&src, &mut result, &mut mask, Seed::Border(bg.rgb), 30, true).unwrap();
    assert_eq!(
        refine::finish(&mut result, &mask),
        Some((498, 178, 924, 724))
    );
    println!("color {:?}", now.elapsed());
    let prediction = GrayImage::from_fn(1024, 1024, |x, y| {
        Luma([if (267..757).contains(&x) && (171..853).contains(&y) {
            255
        } else {
            0
        }])
    });
    let now = Instant::now();
    let alpha = refine::guided(&src, &prediction).unwrap();
    println!(
        "guided {:?} crop {:?}",
        now.elapsed(),
        refine::finish(&mut src.clone(), &alpha)
    );
    assert_eq!(alpha[540 * 1920 + 960], 255);
    assert_eq!(alpha[0], 0);
}
#[test]
fn connected_holes() {
    let mut src = RgbaImage::from_pixel(9, 9, Rgba([255; 4]));
    for y in 2..7 {
        for x in 2..7 {
            src[(x, y)] = Rgba([0, 0, 0, 255])
        }
    }
    src[(3, 3)] = Rgba([255; 4]);
    src[(5, 5)] = Rgba([255; 4]);
    let mut out = src.clone();
    let mut mask = [255; 81];
    remove(&src, &mut out, &mut mask, Seed::Border([255; 3]), 0, true).unwrap();
    assert_eq!((mask[0], mask[30], mask[50]), (0, 255, 255));
    for p in [3, 5] {
        remove(&src, &mut out, &mut mask, Seed::Point(p, p), 0, true).unwrap()
    }
    assert_eq!((mask[30], mask[50], mask[40]), (0, 0, 255));
    assert!(remove(&src, &mut out, &mut mask, Seed::Point(9, 0), 1, true).is_err());
}
#[test]
fn soft_edge_and_alpha() {
    let mut src = RgbaImage::from_pixel(3, 1, Rgba([255; 4]));
    src[(1, 0)] = Rgba([225, 255, 255, 128]);
    src[(2, 0)] = Rgba([0; 4]);
    let mut out = src.clone();
    let mut mask = [255; 3];
    remove(&src, &mut out, &mut mask, Seed::Border([255; 3]), 30, false).unwrap();
    assert!(mask[1] > 0 && mask[1] < 255 && out[(1, 0)][0] < 225);
    refine::finish(&mut out, &mask);
    assert!(out[(1, 0)][3] < 128 && out[(2, 0)][3] == 0);
    assert_eq!(refine::finish(&mut out, &[0; 3]), None);
}
#[test]
fn tiny_and_transparent() {
    for w in 1..14 {
        let src = RgbaImage::new(w, 2);
        assert!(detect(&src).is_none());
        let alpha = refine::guided(&src, &GrayImage::from_pixel(1, 1, Luma([100]))).unwrap();
        assert_eq!(alpha, vec![100; 2 * w as usize]);
    }
}
