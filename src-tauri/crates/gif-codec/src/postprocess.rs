//! One compositing canvas per pass. Never materialize a whole uncompressed recording.
use super::{encode_stream, RecordedFrame};
use gif::{ColorOutput, DecodeOptions, DisposalMethod};
use std::{io::Cursor, sync::Arc};

struct Shared(Arc<Vec<u8>>);
impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}
pub struct Canvas {
    decoder: gif::Decoder<Cursor<Shared>>,
    pub pixels: Vec<u8>,
    pub w: u32,
    pub h: u32,
    pub next_index: usize,
    restore: Option<(usize, usize, usize, usize, Option<Vec<u8>>)>,
}
impl Canvas {
    pub fn new(data: Arc<Vec<u8>>) -> Result<Self, String> {
        let mut d = DecodeOptions::new();
        d.set_color_output(ColorOutput::RGBA);
        let decoder = d
            .read_info(Cursor::new(Shared(data)))
            .map_err(|e| e.to_string())?;
        let (w, h) = (decoder.width() as u32, decoder.height() as u32);
        if w as u64 * h as u64 > 64_000_000 {
            return Err("画布过大".into());
        }
        Ok(Self {
            decoder,
            pixels: vec![0; (w * h * 4) as usize],
            w,
            h,
            next_index: 0,
            restore: None,
        })
    }
    pub fn advance(&mut self) -> Result<Option<u32>, String> {
        let stride = self.w as usize * 4;
        if let Some((x, y, w, h, back)) = self.restore.take() {
            for r in 0..h {
                let off = (y + r) * stride + x;
                let row = &mut self.pixels[off..off + w];
                if let Some(buf) = &back {
                    row.copy_from_slice(&buf[r * w..(r + 1) * w])
                } else {
                    row.fill(0)
                }
            }
        }
        let Some(f) = self.decoder.read_next_frame().map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let (x, y, w, h) = (
            f.left as usize * 4,
            f.top as usize,
            f.width as usize * 4,
            f.height as usize,
        );
        if x + w > stride || y + h > self.h as usize {
            return Err("动图边界无效".into());
        }
        let mut back = (f.dispose == DisposalMethod::Previous).then(|| Vec::with_capacity(w * h));
        for r in 0..h {
            let off = (y + r) * stride + x;
            let row = &mut self.pixels[off..off + w];
            if let Some(buf) = back.as_mut() {
                buf.extend_from_slice(row)
            }
            for (src, dst) in f.buffer[r * w..(r + 1) * w]
                .chunks_exact(4)
                .zip(row.chunks_exact_mut(4))
            {
                if src[3] != 0 {
                    dst.copy_from_slice(src)
                }
            }
        }
        if matches!(
            f.dispose,
            DisposalMethod::Previous | DisposalMethod::Background
        ) {
            self.restore = Some((x, y, w, h, back))
        }
        self.next_index += 1;
        Ok(Some(f.delay as u32 * 10))
    }
    pub fn seek(&mut self, index: usize) -> Result<(), String> {
        while self.next_index <= index {
            if self.advance()?.is_none() {
                return Err("画面已失效".into());
            }
        }
        Ok(())
    }
}
pub fn timing(delays: &[u32], speed: f32, min_ms: u32) -> Vec<(usize, u32)> {
    let mut out: Vec<(usize, u32)> = vec![];
    let mut sum = 0u64;
    let mut used = 0;
    let mut first = 0;
    for (i, d) in delays.iter().enumerate() {
        sum += *d as u64;
        let target = (sum as f64 / speed as f64 / 10.).round() as u32 * 10;
        let mut ms = target.saturating_sub(used);
        if ms < min_ms && i + 1 < delays.len() {
            continue;
        }
        if ms < 20 && !out.is_empty() && out.last().unwrap().1 + ms <= 3000 {
            out.last_mut().unwrap().1 += ms;
            continue;
        }
        ms = ms.max(20);
        used += ms;
        while ms > 3000 {
            let half = (ms / 20) * 10;
            let chunk = half.min(3000);
            out.push((first, chunk));
            ms -= chunk
        }
        out.push((first, ms));
        first = i + 1;
    }
    out
}
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub speed: f32,
    pub limit: usize,
    pub emoji: bool,
}
pub struct Output {
    pub bytes: Arc<Vec<u8>>,
    pub w: u32,
    pub h: u32,
    pub count: usize,
    pub duration: u64,
    pub first: Option<Vec<u8>>,
    pub hit: bool,
}
pub fn export(
    data: Arc<Vec<u8>>,
    dims: (u32, u32),
    delays: &[u32],
    edit: Edit,
    resize: impl Fn(&[u8], u32, u32, u32, u32) -> Vec<u8>,
    mut progress: impl FnMut(u8) -> bool,
) -> Result<Output, String> {
    let Edit {
        start,
        end,
        speed,
        limit,
        emoji,
    } = edit;
    if !speed.is_finite() || start > end || end >= delays.len() {
        return Err("裁剪范围或倍速无效".into());
    }
    let speed = speed.clamp(0.5, 4.);
    let (ow, oh) = dims;
    let fits = |n| limit == 0 || n <= limit;
    let whole = start == 0 && end + 1 == delays.len() && (speed - 1.).abs() < 0.001;
    let mut best = whole.then(|| Output {
        bytes: data.clone(),
        w: ow,
        h: oh,
        count: delays.len(),
        duration: delays.iter().map(|x| *x as u64).sum(),
        first: None,
        hit: fits(data.len()),
    });
    if whole && fits(data.len()) {
        return Ok(best.unwrap());
    }
    let source = data;
    let edge = ow.max(oh);
    let mut size = if emoji { edge.min(480) } else { edge };
    let mut min = 20;
    for round in 0..=4 {
        if round > 0 {
            let ratio = best.as_ref().unwrap().bytes.len() as f64 / limit as f64;
            if round == 1 && ratio <= 1.6 && end - start >= 12 {
                min = 60
            } else {
                let new = ((size as f64 * (0.9 / ratio).sqrt().clamp(0.45, 0.92)).round() as u32)
                    .max(240.min(edge));
                min = match round {
                    1 => 40,
                    2 => 60,
                    3 => 90,
                    _ => 140,
                };
                if new == size
                    && timing(&delays[start..=end], speed, min).len()
                        == best.as_ref().unwrap().count
                {
                    continue;
                }
                size = new;
            }
        }
        let w = (ow * size / edge).max(1);
        let h = (oh * size / edge).max(1);
        let plan = timing(&delays[start..=end], speed, min);
        let mut canvas = Canvas::new(source.clone())?;
        let mut failure = None;
        let mut first = None;
        let frames = plan.iter().enumerate().map_while(|(n, &(i, delay_ms))| {
            if !progress((round * 20 + n * 20 / plan.len()) as u8) {
                failure = Some("已取消导出".into());
                return None;
            }
            if let Err(e) = canvas.seek(start + i) {
                failure = Some(e);
                return None;
            }
            let rgba = if size == edge {
                canvas.pixels.clone()
            } else {
                resize(&canvas.pixels, ow, oh, w, h)
            };
            if n == 0 {
                first = Some(rgba.clone())
            }
            Some(RecordedFrame { rgba, delay_ms })
        });
        let bytes = encode_stream(w, h, frames, if round == 0 { 10 } else { 20 });
        if let Some(e) = failure {
            return Err(e);
        }
        let bytes = bytes?;
        let hit = fits(bytes.len());
        if best.as_ref().is_none_or(|b| b.bytes.len() > bytes.len()) {
            best = Some(Output {
                bytes: Arc::new(bytes),
                w,
                h,
                count: plan.len(),
                duration: plan.iter().map(|x| x.1 as u64).sum(),
                first,
                hit,
            })
        }
        if hit {
            break;
        }
    }
    Ok(best.unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Arc<Vec<u8>> {
        let frames = (0..20).map(|i| {
            let mut rgba = [220, 240, 252, 255].repeat(64 * 48);
            for p in i * 20..i * 20 + 10 {
                rgba[4 * p..4 * p + 4].copy_from_slice(&[4, 22, 56, 255])
            }
            RecordedFrame { rgba, delay_ms: 20 }
        });
        Arc::new(encode_stream(64, 48, frames, 10).unwrap())
    }
    fn process(data: Arc<Vec<u8>>, start: usize, end: usize, speed: f32, limit: usize) -> Output {
        export(
            data,
            (64, 48),
            &[20; 20],
            Edit {
                start,
                end,
                speed,
                limit,
                emoji: false,
            },
            |_, _, _, _, _| unreachable!(),
            |_| true,
        )
        .unwrap()
    }
    #[test]
    fn trim_restores_full_keyframe_from_delta_frames() {
        let src = fixture();
        let mut c = Canvas::new(src.clone()).unwrap();
        c.seek(7).unwrap();
        let cut = process(src, 7, 11, 1., 0);
        assert_eq!(cut.count, 5);
        let mut decoded = Canvas::new(cut.bytes).unwrap();
        decoded.seek(0).unwrap();
        assert_eq!(decoded.pixels, c.pixels);
    }
    #[test]
    fn speed_2x_coalesces_sub_20ms_frames_and_preserves_duration() {
        let out = process(fixture(), 0, 19, 2., 0);
        assert_eq!(out.duration, 200);
        assert_eq!(out.count, 10);
        let mut c = Canvas::new(out.bytes).unwrap();
        let mut total = 0;
        while let Some(ms) = c.advance().unwrap() {
            assert!(ms >= 20);
            total += ms
        }
        assert_eq!(total, 200);
        for speed in [0.75, 1.25, 1.5, 2.] {
            let plan = timing(&[50; 101], speed, 20);
            assert!((plan.iter().map(|x| x.1).sum::<u32>() as f32 - 5050. / speed).abs() <= 5.);
        }
    }
    #[test]
    fn target_size_passthrough_and_progressive_compression() {
        let data = fixture();
        let original = process(data.clone(), 0, 19, 1., data.len());
        assert!(Arc::ptr_eq(&original.bytes, &data));
        let budget = data.len() / 2;
        let compressed = process(data.clone(), 0, 19, 1., budget);
        assert!(compressed.hit && compressed.bytes.len() <= budget);
        assert_eq!(compressed.duration, 400);
        let tiny = process(data, 2, 17, 2., 1);
        assert!(!tiny.hit);
        assert_eq!(tiny.duration, 160)
    }
    #[test]
    fn disposal_previous_background_and_transparent_pixels() {
        let mut bytes = Vec::new();
        {
            let mut encoder =
                gif::Encoder::new(&mut bytes, 2, 1, &[0, 0, 0, 255, 0, 0, 0, 255, 0]).unwrap();
            for (left, pixels, dispose) in [
                (0, vec![1, 1], DisposalMethod::Keep),
                (0, vec![2], DisposalMethod::Previous),
                (1, vec![2], DisposalMethod::Background),
                (0, vec![0], DisposalMethod::Keep),
            ] {
                encoder
                    .write_frame(&gif::Frame {
                        left,
                        width: pixels.len() as u16,
                        height: 1,
                        transparent: Some(0),
                        dispose,
                        delay: 5,
                        buffer: std::borrow::Cow::Owned(pixels),
                        ..Default::default()
                    })
                    .unwrap();
            }
        }
        let mut c = Canvas::new(Arc::new(bytes)).unwrap();
        c.seek(2).unwrap();
        assert_eq!(c.pixels, [255, 0, 0, 255, 0, 255, 0, 255]);
        c.seek(3).unwrap();
        assert_eq!(c.pixels, [255, 0, 0, 255, 0, 0, 0, 0])
    }
}
