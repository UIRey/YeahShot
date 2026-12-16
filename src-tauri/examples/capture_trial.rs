//! No window, global hotkey, files, network, or clipboard access.
//! Discard pixels after comparing consecutive real desktop samples.
use yeahshot_lib::capture::{capture_virtual_desktop, VirtualDesktopCapture};
use std::time::Instant;
fn shot(one: bool) -> VirtualDesktopCapture {
    if one {
        std::env::remove_var("YEAHSHOT_PER_MONITOR")
    } else {
        std::env::set_var("YEAHSHOT_PER_MONITOR", "1")
    }
    let vd = capture_virtual_desktop().unwrap();
    assert_eq!(
        vd.single_read, one,
        "desktop did not satisfy fast-path preconditions"
    );
    assert_eq!(
        vd.frame.rgba.len(),
        vd.frame.width as usize * vd.frame.height as usize * 4
    );
    vd
}
fn main() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::HiDpi::*;
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).unwrap();
    }
    let mode = std::env::args().nth(1).unwrap_or("compare".into());
    let n = std::env::args()
        .nth(2)
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(30);
    if mode == "compare" || mode == "control" {
        for i in 0..n {
            let a = shot(false);
            let b = shot(mode == "compare");
            let c = shot(false);
            for other in [&b, &c] {
                assert_eq!(
                    serde_json::to_vec(&a.monitors).unwrap(),
                    serde_json::to_vec(&other.monitors).unwrap()
                );
                assert_eq!(
                    (
                        a.frame.width,
                        a.frame.height,
                        a.frame.origin_x,
                        a.frame.origin_y,
                        a.frame.primary_scale
                    ),
                    (
                        other.frame.width,
                        other.frame.height,
                        other.frame.origin_x,
                        other.frame.origin_y,
                        other.frame.primary_scale
                    )
                );
            }
            let mut changed = 0usize;
            let mut mismatch = 0usize;
            let mut alpha = 0usize;
            let cols = (a.frame.width as usize).div_ceil(32);
            let rows = (a.frame.height as usize).div_ceil(32);
            let mut changing = vec![false; cols * rows];
            let mut differences = vec![0usize; cols * rows];
            for (i, ((prev, mid), next)) in a
                .frame
                .rgba
                .chunks_exact(4)
                .zip(b.frame.rgba.chunks_exact(4))
                .zip(c.frame.rgba.chunks_exact(4))
                .enumerate()
            {
                let tile =
                    i / (a.frame.width as usize * 32) * cols + (i % a.frame.width as usize) / 32;
                if prev != next {
                    changing[tile] = true;
                    changed += 1;
                } else if prev != mid {
                    differences[tile] += 1;
                    mismatch += 1;
                    alpha += usize::from(prev[3] != mid[3]);
                }
            }
            let quiet = changing
                .iter()
                .zip(differences)
                .filter(|(dynamic, _)| !**dynamic)
                .map(|(_, count)| count)
                .sum::<usize>();
            println!(
                "triple={i} changed={changed} mismatch={mismatch} alpha={alpha} quiet={quiet}"
            );
        }
        return;
    }
    assert!(mode == "one" || mode == "separate");
    for i in 0..n + 5 {
        let t = Instant::now();
        let vd = shot(mode == "one");
        let us = t.elapsed().as_micros();
        if i == 0 {
            println!(
                "mode={mode} screens={} size={}x{}",
                vd.monitors.len(),
                vd.frame.width,
                vd.frame.height
            );
        }
        if i >= 5 {
            println!("round={} us={us}", i - 5);
        }
    }
}
