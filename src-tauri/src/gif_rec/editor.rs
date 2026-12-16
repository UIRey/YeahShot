use image::{
    codecs::jpeg::JpegEncoder,
    imageops::{resize, FilterType},
    ImageBuffer, Rgba,
};
use std::sync::{Arc, Mutex};
use yeahshot_gif_codec::postprocess::Canvas;
pub fn scale(raw: &[u8], w: u32, h: u32, nw: u32, nh: u32) -> Vec<u8> {
    let src = ImageBuffer::<Rgba<u8>, _>::from_raw(w, h, raw).unwrap();
    resize(&src, nw, nh, FilterType::Triangle).into_raw()
}
fn jpeg(c: &Canvas, edge: u32, quality: u8) -> Result<Vec<u8>, String> {
    let factor = (edge as f64 / c.w as f64)
        .min(edge as f64 * 0.58 / c.h as f64)
        .min(1.);
    let (w, h) = (
        ((c.w as f64 * factor) as u32).max(1),
        ((c.h as f64 * factor) as u32).max(1),
    );
    let src = ImageBuffer::<Rgba<u8>, _>::from_raw(c.w, c.h, &c.pixels[..]).unwrap();
    let img = image::DynamicImage::ImageRgba8(resize(&src, w, h, FilterType::Triangle)).into_rgb8();
    let mut bytes = vec![];
    JpegEncoder::new_with_quality(&mut bytes, quality)
        .encode_image(&img)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}
pub struct Timeline {
    pub delays: Vec<u32>,
    pub strip: Vec<Vec<u8>>,
    decoder: Mutex<Option<Canvas>>,
}
impl Timeline {
    pub fn build(data: Arc<Vec<u8>>, count: usize) -> Result<Self, String> {
        let mut c = Canvas::new(data)?;
        let mut strip = vec![];
        let mut delays = vec![];
        while let Some(ms) = c.advance()? {
            while strip.len() < 10 && strip.len() * count.saturating_sub(1) / 9 <= delays.len() {
                strip.push(jpeg(&c, 76, 55)?)
            }
            delays.push(ms.max(20));
        }
        if delays.is_empty() {
            return Err("没有可编辑的帧".into());
        }
        Ok(Self {
            delays,
            strip,
            decoder: Mutex::new(None),
        })
    }
    pub fn frame(&self, data: Arc<Vec<u8>>, idx: usize) -> Option<Vec<u8>> {
        if idx >= self.delays.len() {
            return None;
        }
        let mut guard = self.decoder.lock().ok()?;
        if guard.as_ref().is_none_or(|c| idx + 1 < c.next_index) {
            *guard = Some(Canvas::new(data).ok()?)
        }
        let c = guard.as_mut()?;
        c.seek(idx).ok()?;
        jpeg(c, 520, 80).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yeahshot_gif_codec::{
        encode_stream,
        postprocess::{export, Edit},
        RecordedFrame,
    };
    #[test]
    fn timeline_and_export_match_for_both_seek_directions() {
        let frames = (0..16).map(|i| RecordedFrame {
            rgba: [i * 12, 45, 89, 255].repeat(320 * 24),
            delay_ms: 50,
        });
        let data = Arc::new(encode_stream(320, 24, frames, 10).unwrap());
        let t = Timeline::build(data.clone(), 16).unwrap();
        assert_eq!(t.delays, vec![50; 16]);
        assert_eq!(t.strip.len(), 10);
        assert!(t.strip.iter().map(Vec::len).sum::<usize>() < 40960);
        let a = t.frame(data.clone(), 3).unwrap();
        assert_ne!(a, t.frame(data.clone(), 12).unwrap());
        assert_eq!(a, t.frame(data.clone(), 3).unwrap());
        assert!(t.frame(data.clone(), 16).is_none());
        let out = export(
            data,
            (320, 24),
            &t.delays,
            Edit {
                start: 2,
                end: 11,
                speed: 1.25,
                limit: 1,
                emoji: false,
            },
            scale,
            |_| true,
        )
        .unwrap();
        assert_eq!(out.duration, 400);
        assert!(!out.hit);
        assert!(out.w >= 240);
        let img = image::load_from_memory(&a).unwrap();
        assert!(img.width() > 0);
    }
}
