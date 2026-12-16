//! Experimental incremental encoder. Keep the newest frame in the session
//! so cursor animation and coalescing can still extend its display duration.
use super::*;
use std::sync::atomic::AtomicUsize;
use tokio::sync::{mpsc, oneshot};

pub(crate) struct LiveEncoder {
    tx: mpsc::Sender<Vec<BufferedFrame>>,
    result: oneshot::Receiver<Result<Vec<u8>, String>>,
    total: Arc<AtomicUsize>,
}

impl LiveEncoder {
    fn start(w: u32, h: u32, progress: &Arc<AtomicU8>) -> Self {
        let (tx, mut rx) = mpsc::channel::<Vec<BufferedFrame>>(3);
        let (send, result) = oneshot::channel();
        let total = Arc::new(AtomicUsize::new(0));
        let limit = total.clone();
        let ticket = Arc::downgrade(progress);
        tauri::async_runtime::spawn_blocking(move || {
            let mut invalid = false;
            let frames = std::iter::from_fn(|| rx.blocking_recv())
                .flatten()
                .enumerate()
                .map_while(|(index, f)| {
                    let progress = ticket.upgrade()?;
                    let count = limit.load(Ordering::Acquire);
                    if count != 0 {
                        progress.store((index * 100 / count).clamp(1, 99) as u8, Ordering::Relaxed);
                    }
                    let raw = f.into_raw();
                    invalid = raw.is_none();
                    raw
                });
            let encoded = encode_stream(w, h, frames, 10);
            let _ = send.send(if invalid { Err("GIF 流式帧类型错误".into()) } else { encoded });
        });
        Self { tx, result, total }
    }

    pub(crate) async fn finish(
        self,
        tail: Vec<BufferedFrame>,
        count: usize,
    ) -> Result<Vec<u8>, String> {
        self.total.store(count, Ordering::Release);
        // Only after capture stops may the producer wait for the queue.
        self.tx
            .send(tail)
            .await
            .map_err(|_| "GIF 编码线程已退出".to_owned())?;
        drop(self.tx);
        self.result
            .await
            .map_err(|_| "GIF 编码线程异常".to_owned())?
    }
}

fn stream_size_supported(w: u32, h: u32, fast: bool) -> bool {
    w.max(h) <= 960 || (fast && w.max(h) <= 1920 && u64::from(w) * u64::from(h) <= 1920 * 1080)
}

#[test]
fn stream_size_limits_respect_cpu_and_orientation() {
    assert!(stream_size_supported(960, 960, false));
    assert!(!stream_size_supported(1920, 1080, false));
    assert!(stream_size_supported(1080, 1920, true));
    assert!(!stream_size_supported(1920, 1081, true));
    assert!(!stream_size_supported(1921, 600, true));
}

impl GifRecSession {
    pub fn stream_supported(&self) -> bool {
        let (w, h) = self.output_dims();
        self.config.clamped_fps() <= 15
            && stream_size_supported(w, h, yeahshot_gif_codec::fast_quant_available())
    }

    pub fn start_incremental(&mut self) -> bool {
        let (w, h) = self.output_dims();
        if self.phase != GifRecPhase::Recording
            || self.frame_count() != 0
            || self.live.is_some()
            || !self.stream_supported()
        {
            return false;
        }
        self.live = Some(LiveEncoder::start(w, h, &self.encode_progress));
        true
    }

    pub(super) fn submit_previous(&mut self) {
        let Some(live) = &mut self.live else { return };
        // Reserve before detaching. A short burst can fill the channel,
        // but the next capture retries the backlog in timestamp order.
        while !self.frames.is_empty() {
            let Ok(slot) = live.tx.try_reserve() else {
                break;
            };
            if self.first_frame_rgba.is_none() {
                self.first_frame_rgba = self.frames[0].raw().map(|f| Arc::new(f.rgba.clone()));
            }
            let batch = if self.frames.len() == 1 {
                std::mem::take(&mut self.frames)
            } else {
                vec![self.frames.remove(0)]
            };
            slot.send(batch);
            self.handed_off += 1;
        }
    }
}

#[test]
fn stream_preference_survives_rerecord_and_incompatible_presets() {
    let mut s = GifRecSession::new(0, 0, 2560, 1440, GifRecConfig::default());
    s.stream_requested = true;
    assert!(s.status().stream_enabled);
    s.config.fps = 20;
    assert!(!s.status().stream_enabled);
    s.config.fps = 15;
    s.config.scale_preset = "original".into();
    assert!(!s.status().stream_supported);
    s.config.scale_preset = "compact640".into();
    s.reset_for_rerecord();
    assert!(s.status().stream_enabled);
}

#[test]
fn transient_congestion_resumes_in_order() {
    let (tx, mut rx) = mpsc::channel(1);
    let (_end, result) = oneshot::channel();
    let mut s = GifRecSession::new(0, 0, 2, 2, GifRecConfig::default());
    s.live = Some(LiveEncoder {
        tx,
        result,
        total: Arc::new(AtomicUsize::new(0)),
    });
    for value in 0..4 {
        s.frames.push(RecordedFrame {
            rgba: vec![value; 16],
            delay_ms: 67,
        }.into());
        s.submit_previous();
    }
    assert_eq!(s.frames.len(), 3);
    for value in 0..4 {
        let pending = rx.try_recv().unwrap();
        assert_eq!(pending[0].raw().unwrap().rgba[0], value);
        s.submit_previous();
        assert_eq!(s.frame_count(), 4);
    }
    assert!(s.frames.is_empty());
}

#[test]
fn saturated_encoder_preserves_all_frames_and_delays() {
    let mut s = GifRecSession::new(0, 0, 80, 60, GifRecConfig::default());
    s.phase = GifRecPhase::Recording;
    assert!(s.start_incremental());
    let mut reference = GifRecSession::new(0, 0, 80, 60, GifRecConfig::default());
    reference.phase = GifRecPhase::Recording;
    for i in 0..40 {
        let mut data = vec![255; 80 * 60 * 4];
        for (j, p) in data.chunks_exact_mut(4).enumerate() {
            p[0] = (j + i / 2 * 43) as u8;
            p[1] = (j / 3 + i / 2 * 53) as u8;
        }
        let cursor = Some((31, 22, i == 4));
        reference.push_raw_frame(data.clone(), 67, cursor);
        s.push_raw_frame(data, 67, cursor);
        assert_eq!(s.frame_count(), reference.frame_count());
        assert_eq!(s.elapsed_ms, reference.elapsed_ms);
    }
    let live = s.live.take().unwrap();
    let count = s.frame_count();
    let tail = s.take_frames();
    assert_eq!(count, s.frame_count());
    let bytes = tauri::async_runtime::block_on(live.finish(tail, count)).unwrap();
    let raw: Vec<_> = reference.frames.iter().map(|f| f.raw().unwrap().clone()).collect();
    let expected = encode_gif_bytes(80, 60, &raw, 10, None).unwrap();
    assert!(bytes == expected);
    assert_eq!(
        s.first_frame_rgba.as_deref().unwrap(),
        &raw[0].rgba
    );
    s.reset_for_rerecord();
    assert_eq!(s.frame_count(), 0);
}
