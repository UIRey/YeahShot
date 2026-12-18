use parking_lot::Mutex;
use std::{
    hash::{BuildHasher, RandomState},
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
#[derive(Debug)]
pub struct Tack {
    pub rgb: u32,
    pub quick: bool,
}
static LIVE: LazyLock<Mutex<(Vec<u32>, Option<Instant>)>> = LazyLock::new(Default::default);
impl Drop for Tack {
    fn drop(&mut self) {
        LIVE.lock().0.retain(|c| *c != self.rgb);
    }
}
fn lab(rgb: u32) -> [f64; 3] {
    let linear = |shift: u32| {
        let c = ((rgb >> shift) & 255) as f64 / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (linear(16), linear(8), linear(0));
    let l = (0.41222147 * r + 0.53633254 * g + 0.05144599 * b).cbrt();
    let m = (0.2119035 * r + 0.68069955 * g + 0.10739696 * b).cbrt();
    let s = (0.08830246 * r + 0.28171884 * g + 0.6299787 * b).cbrt();
    [
        0.21045426 * l + 0.79361779 * m - 0.00407205 * s,
        1.9779985 * l - 2.4285922 * m + 0.45059371 * s,
        0.025904 * l + 0.78277177 * m - 0.80867577 * s,
    ]
}
fn pick(live: &[u32]) -> u32 {
    let random = RandomState::new();
    let used: Vec<_> = live.iter().copied().map(lab).collect();
    let mut choices = vec![
        0x0ea5e9, 0xf43f5e, 0x10b981, 0xf59e0b, 0x8b5cf6, 0xec4899, 0xeab308, 0x14b8a6,
    ];
    if live.len() >= choices.len() {
        for n in 0..(live.len() + 32) {
            let hash = random.hash_one(n) as u32;
            choices.push((hash & 0xbfbfbf) | 0x404040);
        }
    }
    choices
        .into_iter()
        .filter(|c| !live.contains(c))
        .max_by_key(|c| {
            let a = lab(*c);
            let dist = used
                .iter()
                .map(|b| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>())
                .fold(1., f64::min);
            ((dist * 250.) as u32, random.hash_one(c))
        })
        .unwrap_or_else(|| {
            (0..=0xffffff)
                .find(|c| !live.contains(c))
                .unwrap_or(0x0ea5e9)
        })
}
pub fn reserve(on: bool) -> Option<Arc<Tack>> {
    if !on {
        return None;
    }
    let mut guard = LIVE.lock();
    let rgb = pick(&guard.0);
    let quick = guard
        .1
        .is_some_and(|t| t.elapsed() < Duration::from_millis(550));
    guard.0.push(rgb);
    guard.1 = Some(Instant::now());
    Some(Arc::new(Tack { rgb, quick }))
}
#[test]
fn colors_are_unique_until_closed() {
    let items: Vec<_> = (0..24).map(|_| reserve(true).unwrap()).collect();
    assert_eq!(
        items
            .iter()
            .map(|t| t.rgb)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        24
    );
    let first = items[0].rgb;
    drop(items);
    assert!(!LIVE.lock().0.contains(&first));
}
