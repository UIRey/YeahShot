//! Precompute the codec's own transparent rectangles for sparse batches.
//! First and newest frames stay raw for preview and delay coalescing.
use super::{bounds, delta_row, encode_iter, RecordedFrame};
use std::{
    borrow::Cow,
    sync::{atomic::AtomicU8, Weak},
};

pub struct BufferedFrame(Storage);
enum Storage {
    Raw(RecordedFrame),
    Delta(Delta),
}

pub(super) enum Input<'a> {
    Raw(Cow<'a, RecordedFrame>),
    Prepared(&'a Delta),
}

pub(super) struct Delta {
    pub(super) pixels: RecordedFrame,
    pub(super) left: u16,
    pub(super) top: u16,
    pub(super) width: u16,
    pub(super) height: u16,
    // Only the last prepared frame owns this. Move, never clone, on advance.
    reference: Vec<u8>,
}

impl From<RecordedFrame> for BufferedFrame {
    fn from(frame: RecordedFrame) -> Self {
        Self(Storage::Raw(frame))
    }
}

impl BufferedFrame {
    pub fn raw(&self) -> Option<&RecordedFrame> {
        match &self.0 {
            Storage::Raw(f) => Some(f),
            _ => None,
        }
    }
    pub fn raw_mut(&mut self) -> Option<&mut RecordedFrame> {
        match &mut self.0 {
            Storage::Raw(f) => Some(f),
            _ => None,
        }
    }
    pub fn retained_bytes(&self) -> usize {
        match &self.0 {
            Storage::Raw(f) => f.rgba.capacity(),
            Storage::Delta(d) => d.pixels.rgba.capacity() + d.reference.capacity(),
        }
    }
    pub fn into_raw(self) -> Option<RecordedFrame> {
        match self.0 {
            Storage::Raw(f) => Some(f),
            _ => None,
        }
    }
}

pub(super) fn reference(src: &[u8]) -> Vec<u8> {
    let mut rgb = vec![0; src.len() / 4 * 3];
    for (pixel, out) in src.chunks_exact(4).zip(rgb.chunks_exact_mut(3)) {
        out.copy_from_slice(&pixel[..3]);
    }
    rgb
}

pub(super) fn delta(frame: &RecordedFrame, reference: &mut [u8], w: usize) -> Delta {
    let area = bounds(&frame.rgba, reference, w);
    make_delta(frame, reference, w, area)
}

fn make_delta(
    frame: &RecordedFrame,
    reference: &mut [u8],
    w: usize,
    area: Option<(usize, usize, usize, usize)>,
) -> Delta {
    let (mut left, mut top, mut width, mut height) = (0, 0, 1, 1);
    let rgba = if let Some((x, end, y, bottom)) = area {
        let dw = end - x + 1;
        let dh = bottom - y + 1;
        (left, top, width, height) = (x as u16, y as u16, dw as u16, dh as u16);
        let mut sub = vec![0u8; dw * dh * 4];
        for (dy, dest) in sub.chunks_exact_mut(dw * 4).enumerate() {
            let base = (y + dy) * w + x;
            delta_row(
                &frame.rgba[base * 4..(base + dw) * 4],
                &mut reference[base * 3..(base + dw) * 3],
                dest,
            );
        }
        sub
    } else {
        vec![0; 4]
    };
    Delta {
        left,
        top,
        width,
        height,
        pixels: RecordedFrame {
            rgba,
            delay_ms: frame.delay_ms,
        },
        reference: Vec::new(),
    }
}

/// Called after coalescing and before appending a new raw frame. Start only
/// if frame two looks sparse. Sampling controls storage, never output pixels.
/// Returns the old RGBA buffer when available, otherwise an empty vector.
pub fn prepare_previous(frames: &mut [BufferedFrame], width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    if width == 0 || height == 0 || width > 65535 || height > 65535 {
        return Vec::new();
    }
    let expected = w * height as usize * 4;
    if expected < 65536 {
        return Vec::new();
    }
    let Some((last, older)) = frames.split_last_mut() else {
        return Vec::new();
    };
    let Some(src) = last.raw().filter(|f| f.rgba.len() == expected) else {
        return Vec::new();
    };
    let initial = older.len() == 1;
    let Some(prev) = older.last_mut() else {
        return Vec::new();
    };
    let mut rgb = match &mut prev.0 {
        Storage::Raw(anchor) if initial && anchor.rgba.len() == expected => {
            if src
                .rgba
                .chunks_exact(4)
                .zip(anchor.rgba.chunks_exact(4))
                .step_by((expected / 4096).max(1))
                .filter(|(a, b)| a[..3] != b[..3])
                .nth(32)
                .is_some()
            {
                return Vec::new();
            }
            reference(&anchor.rgba)
        }
        Storage::Delta(d) if d.reference.len() == expected / 4 * 3 => {
            std::mem::take(&mut d.reference)
        }
        _ => return Vec::new(),
    };
    let area = bounds(&src.rgba, &rgb, w);
    if initial && area.is_some_and(|(l, r, t, b)| (r - l + 1) * (b - t + 1) > expected / 32) {
        return Vec::new();
    }
    let mut next = make_delta(src, &mut rgb, w, area);
    next.reference = rgb;
    // The delta and RGB reference now own everything needed for replay.
    // Recycle the displaced RGBA allocation for the next capture only.
    let old = std::mem::replace(&mut last.0, Storage::Delta(next));
    match old {
        Storage::Raw(frame) => frame.rgba,
        Storage::Delta(_) => Vec::new(),
    }
}

pub fn encode_buffered(
    width: u32,
    height: u32,
    frames: &mut [BufferedFrame],
    speed: i32,
    progress: Option<Weak<AtomicU8>>,
) -> Result<Vec<u8>, String> {
    // Finish the pending raw tail off the capture thread. Retry after an
    // encoding error uses the same immutable rectangles and delays.
    if frames.len() > 2 && matches!(frames[frames.len() - 2].0, Storage::Delta(_)) {
        prepare_previous(frames, width, height);
        if frames.last().and_then(BufferedFrame::raw).is_some() {
            return Err("GIF 尾帧尺寸不匹配".into());
        }
    }
    if let Some(BufferedFrame(Storage::Delta(d))) = frames.last_mut() {
        d.reference = Vec::new();
    }
    let fast = std::env::var("YEAHSHOT_FAST_GIF").as_deref() == Ok("1");
    let prepared = matches!(frames.get(1), Some(BufferedFrame(Storage::Delta(_))));
    if frames
        .iter()
        .enumerate()
        .any(|(i, f)| matches!(f.0, Storage::Delta(_)) != (prepared && i > 0))
    {
        return Err("GIF 帧序列不完整".into());
    }
    encode_iter(
        width,
        height,
        frames.iter().map(|f| match &f.0 {
            Storage::Raw(r) => Input::Raw(Cow::Borrowed(r)),
            Storage::Delta(d) => Input::Prepared(d),
        }),
        speed,
        progress,
        fast,
        prepared,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode_recording;

    #[test]
    fn prepared_rectangles_survive_drift_dense_transition_and_retry() {
        let (w, h) = (259usize, 129usize);
        let mut source = Vec::new();
        let mut stored = Vec::<BufferedFrame>::new();
        for i in 0..22usize {
            let mut rgba = vec![255; w * h * 4];
            for y in 0..h {
                for x in 0..w {
                    let j = y * w + x;
                    let delta = if i > 12 && i < 18 {
                        ((x * y + i) % 256) as u8
                    } else if i > 0 && (x == w - 1 && y == h - 1 || (x == i * 3 && y == i * 2)) {
                        50
                    } else if i == 1 {
                        0
                    } else {
                        (i % 9) as u8
                    };
                    rgba[j * 4] -= delta;
                    rgba[j * 4 + 3] = j as u8;
                }
            }
            let f = RecordedFrame {
                rgba,
                delay_ms: 67 + i as u32,
            };
            source.push(f.clone());
            prepare_previous(&mut stored, w as u32, h as u32);
            stored.push(f.into());
        }
        assert!(stored[1].raw().is_some()); // opposite corners reject a large first rectangle
        for frame in source.iter_mut().skip(1).take(11) {
            frame.rgba[(w * h - 1) * 4] = 255;
        }
        stored.clear();
        for frame in &source {
            prepare_previous(&mut stored, w as u32, h as u32);
            stored.push(frame.clone().into());
        }
        assert!(stored[1].raw().is_none());
        let expected = encode_recording(w as u32, h as u32, &source, 10, None).unwrap();
        assert!(encode_buffered(w as u32, h as u32, &mut stored, 10, Some(Weak::new())).is_err());
        for _ in 0..2 {
            let result = encode_buffered(w as u32, h as u32, &mut stored, 10, None).unwrap();
            assert!(result == expected);
        }
        assert_eq!(stored[0].raw().unwrap().rgba, source[0].rgba);
    }
}
