mod live;
pub mod editor;
pub use yeahshot_gif_codec::{encode_gif_bytes, encode_stream, RecordedFrame};
#[cfg(test)]
use yeahshot_gif_codec::encode_recording;
pub use yeahshot_gif_codec::{encode_buffered, BufferedFrame};
use image::{imageops::FilterType, ImageBuffer, Rgba};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

/// Maximum recording duration safety cap (60 seconds) to prevent unbounded RAM usage
pub const MAX_GIF_DURATION_SECS: u32 = 60;
/// Maximum stored unique frames cap
pub const MAX_GIF_FRAMES: usize = 720;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GifRecPhase {
    Ready,
    Recording,
    Paused,
    Encoding,
    Done,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GifRecConfig {
    /// Target frames per second: 10 | 12 | 15 | 20
    pub fps: u8,
    /// Output scaling preset: "original" | "hd960" | "compact640"
    pub scale_preset: String,
    /// Render mouse cursor + left-click expanding ripple inside recording rect
    pub show_cursor: bool,
}

impl Default for GifRecConfig {
    fn default() -> Self {
        Self {
            fps: 15,
            scale_preset: "hd960".to_string(),
            show_cursor: true,
        }
    }
}

impl GifRecConfig {
    pub fn clamped_fps(&self) -> u8 {
        self.fps.clamp(5, 24)
    }

    pub fn max_edge_px(&self) -> Option<u32> {
        match self.scale_preset.as_str() {
            "original" => None,
            "compact640" => Some(640),
            _ => Some(960),
        }
    }

    pub fn compute_output_dims(&self, raw_w: u32, raw_h: u32) -> (u32, u32) {
        let Some(max_edge) = self.max_edge_px() else {
            return (raw_w.max(2), raw_h.max(2));
        };
        let longest = raw_w.max(raw_h);
        if longest <= max_edge {
            return (raw_w.max(2), raw_h.max(2));
        }
        let scale = max_edge as f64 / longest as f64;
        let ow = ((raw_w as f64 * scale).round() as u32).max(2);
        let oh = ((raw_h as f64 * scale).round() as u32).max(2);
        (ow, oh)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GifRecStatusDto {
    pub capture_failed: bool,
    pub frame_delays_ms:Vec<u32>,pub strip_count:usize,
    pub stream_supported: bool,
    pub stream_enabled: bool,
    pub phase: GifRecPhase,
    pub fps: u8,
    pub scale_preset: String,
    pub show_cursor: bool,
    pub width: u32,
    pub height: u32,
    pub raw_width: u32,
    pub raw_height: u32,
    pub frame_count: usize,
    pub elapsed_ms: u64,
    pub max_duration_secs: u32,
    pub estimated_kb: u64,
    pub final_bytes: usize,
    pub encode_progress: u8,
    pub preview_version: u64,
    pub saved_path: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ClickRipple {
    /// Coordinates in output-scaled image space
    pub x: f32,
    pub y: f32,
    /// Elapsed milliseconds since click started (fades out over 420ms)
    pub age_ms: u32,
}

pub struct GifRecSession {
    consecutive_failures: u8,
    pub abs_x: i32,
    pub abs_y: i32,
    pub raw_w: u32,
    pub raw_h: u32,
    pub config: GifRecConfig,
    pub phase: GifRecPhase,
    pub frames: Vec<BufferedFrame>,
    handed_off: usize,
    pub(crate) live: Option<live::LiveEncoder>,
    pub stream_requested: bool,
    pub elapsed_ms: u64,
    pub encode_progress: Arc<AtomicU8>,
    pub timeline:Option<Arc<editor::Timeline>>,
    pub encoded_gif: Option<Arc<Vec<u8>>>,
    pub first_frame_rgba: Option<Arc<Vec<u8>>>,
    pub preview_version: u64,
    pub saved_path: String,
    pub error: Option<String>,
    pub ripples: Vec<ClickRipple>,
    pub prev_lbutton: bool,
}

impl GifRecSession {
    pub fn new(abs_x: i32, abs_y: i32, raw_w: u32, raw_h: u32, config: GifRecConfig) -> Self {
        Self {
            abs_x,
            abs_y,
            raw_w,
            raw_h,
            config,
            phase: GifRecPhase::Ready,
            consecutive_failures: 0,
            frames: Vec::new(),
            handed_off: 0,
            live: None,
            stream_requested: std::env::var("YEAHSHOT_STREAM_GIF").as_deref() != Ok("0"),
            elapsed_ms: 0,
            encode_progress: Arc::new(AtomicU8::new(0)),
            timeline:None,encoded_gif: None,
            first_frame_rgba: None,
            preview_version: 1,
            saved_path: String::new(),
            error: None,
            ripples: Vec::new(),
            prev_lbutton: false,
        }
    }

    pub(crate) fn clear_capture_error(&mut self) {
        self.error = None;
        self.consecutive_failures = 0;
    }

    pub(crate) fn capture_failed(&self) -> bool {
        self.consecutive_failures >= 5
    }

    pub(crate) fn note_capture_failure(&mut self) -> bool {
        if self.phase != GifRecPhase::Recording { return false; }
        self.consecutive_failures += 1;
        if !self.capture_failed() { return false; }
        self.phase = GifRecPhase::Paused;
        self.error = Some("无法获取画面，请检查显示器后重试".into());
        true
    }

    pub fn output_dims(&self) -> (u32, u32) {
        self.config.compute_output_dims(self.raw_w, self.raw_h)
    }

    pub fn reset_for_rerecord(&mut self) {
        self.phase = GifRecPhase::Ready;
        self.live = None;
        self.frames.clear();
        self.handed_off = 0;
        self.elapsed_ms = 0;
        self.encode_progress = Arc::new(AtomicU8::new(0));
        self.timeline=None; self.encoded_gif = None;
        self.first_frame_rgba = None;
        self.saved_path.clear();
        self.clear_capture_error();
        self.ripples.clear();
        self.prev_lbutton = false;
        self.preview_version += 1;
    }

    pub fn take_frames(&mut self) -> Vec<BufferedFrame> {
        self.handed_off += self.frames.len();
        std::mem::take(&mut self.frames)
    }

    pub fn restore_frames(&mut self, frames: Vec<BufferedFrame>) {
        self.handed_off = 0;
        self.frames = frames;
    }

    pub fn frame_count(&self) -> usize {
        self.handed_off + self.frames.len()
    }

    pub fn status(&self) -> GifRecStatusDto {
        let (ow, oh) = self.output_dims();
        let final_bytes = self.encoded_gif.as_ref().map(|b| b.len()).unwrap_or(0);
        let estimated_kb = if final_bytes > 0 {
            (final_bytes as u64 + 512) / 1024
        } else if self.frame_count() == 0 {
            0
        } else {
            // Empirical delta-compressed UI GIF heuristic: ~0.09 bytes/px for frame 0 + ~0.032 bytes/px per delta frame
            let px = (ow as u64) * (oh as u64);
            let base = (px * 9) / 100;
            let deltas = (self.frame_count().saturating_sub(1) as u64) * ((px * 32) / 1000);
            ((base + deltas) / 1024).max(1)
        };

        let stream_supported = self.stream_supported();
        GifRecStatusDto {
            capture_failed: self.capture_failed(),
            stream_supported,
            stream_enabled: self.stream_requested && stream_supported,
            phase: self.phase,
            fps: self.config.clamped_fps(),
            scale_preset: self.config.scale_preset.clone(),
            show_cursor: self.config.show_cursor,
            width: ow,
            height: oh,
            raw_width: self.raw_w,
            raw_height: self.raw_h,
            frame_count: self.frame_count(),
            elapsed_ms: self.elapsed_ms,
            max_duration_secs: MAX_GIF_DURATION_SECS,
            estimated_kb,
            final_bytes,
            encode_progress: self.encode_progress.load(Ordering::Relaxed),
            frame_delays_ms:self.timeline.as_ref().map(|t|t.delays.clone()).unwrap_or_default(),strip_count:self.timeline.as_ref().map_or(0,|t|t.strip.len()),
            preview_version: self.preview_version,
            saved_path: self.saved_path.clone(),
            error: self.error.clone(),
        }
    }

    /// Processes a freshly captured raw RGBA frame (`raw_w × raw_h`), scales it to output dims,
    /// overlays cursor + click ripples if enabled, and either coalesces into the previous frame
    /// (when visually unchanged) or appends a new unique frame.
    /// Returns `true` if max duration or frame cap was reached.
    pub fn push_raw_frame(
        &mut self,
        raw_rgba: Vec<u8>,
        dt_ms: u32,
        cursor_phys: Option<(i32, i32, bool)>,
    ) -> bool {
        self.push_recycling(raw_rgba, dt_ms, cursor_phys, &mut Vec::new())
    }

    /// Only full-resolution buffers can go straight back to GetDIBits.
    /// The caller owns the scratch space, never the session or the encoder.
    pub(crate) fn push_recycling(
        &mut self,
        raw_rgba: Vec<u8>,
        dt_ms: u32,
        cursor_phys: Option<(i32, i32, bool)>,
        spare: &mut Vec<u8>,
    ) -> bool {
        if self.phase != GifRecPhase::Recording {
            return false;
        }
        self.consecutive_failures = 0;
        let dt = dt_ms.clamp(20, 500);
        let (ow, oh) = self.output_dims();

        // 1. Scale down if needed (Triangle is crisp & ~1.5ms for 1080p -> 960p)
        let mut out_rgba = if ow == self.raw_w && oh == self.raw_h {
            raw_rgba
        } else if let Some(img) = ImageBuffer::<Rgba<u8>, _>::from_raw(self.raw_w, self.raw_h, raw_rgba) {
            image::imageops::resize(&img, ow, oh, FilterType::Triangle).into_raw()
        } else {
            return false;
        };

        // 2. Advance click ripples & draw cursor overlay when enabled
        if self.config.show_cursor {
            for r in &mut self.ripples {
                r.age_ms = r.age_ms.saturating_add(dt);
            }
            self.ripples.retain(|r| r.age_ms <= 420);

            if let Some((cx, cy, ldown)) = cursor_phys {
                let rel_x = cx - self.abs_x;
                let rel_y = cy - self.abs_y;
                let inside = rel_x >= 0
                    && rel_y >= 0
                    && rel_x < self.raw_w as i32
                    && rel_y < self.raw_h as i32;

                if inside {
                    let sx = rel_x as f32 * (ow as f32 / self.raw_w.max(1) as f32);
                    let sy = rel_y as f32 * (oh as f32 / self.raw_h.max(1) as f32);

                    if ldown && !self.prev_lbutton {
                        self.ripples.push(ClickRipple {
                            x: sx,
                            y: sy,
                            age_ms: 0,
                        });
                    }
                    self.prev_lbutton = ldown;

                    for r in &self.ripples {
                        draw_click_ripple(&mut out_rgba, ow, oh, r);
                    }
                    draw_cursor_arrow(&mut out_rgba, ow, oh, sx.round() as i32, sy.round() as i32, ldown);
                } else {
                    self.prev_lbutton = ldown;
                    for r in &self.ripples {
                        draw_click_ripple(&mut out_rgba, ow, oh, r);
                    }
                }
            }
        }

        // 3. Coalesce identical static frames to slash GIF size & encoding time
        if let Some(last) = self.frames.last_mut().and_then(BufferedFrame::raw_mut) {
            if last.delay_ms + dt <= 1500 && frames_nearly_identical(&last.rgba, &out_rgba) {
                if ow == self.raw_w && oh == self.raw_h {
                    *spare = out_rgba;
                }
                last.delay_ms += dt;
                self.elapsed_ms += dt as u64;
                return self.elapsed_ms >= (MAX_GIF_DURATION_SECS as u64) * 1000;
            }
        }

        self.submit_previous();
        if self.live.is_none() {
            let released = yeahshot_gif_codec::prepare_previous(&mut self.frames, ow, oh);
            if ow == self.raw_w && oh == self.raw_h {
                *spare = released;
            }
        }
        self.frames.push(RecordedFrame {
            rgba: out_rgba,
            delay_ms: dt,
        }.into());
        self.elapsed_ms += dt as u64;

        self.elapsed_ms >= (MAX_GIF_DURATION_SECS as u64) * 1000
            || self.frame_count() >= MAX_GIF_FRAMES
    }
}

/// Fast strided equality check (inspects ~1/16th of pixels plus exact early exit)
pub fn frames_nearly_identical(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() || a.len() < 4 {
        return false;
    }
    let pixel_count = a.len() / 4;
    let step = if pixel_count > 16384 { 13 } else { 1 };
    let mut diff_px = 0usize;
    let mut i = 0usize;
    while i < pixel_count {
        let idx = i * 4;
        let dr = (a[idx] as i16 - b[idx] as i16).abs();
        let dg = (a[idx + 1] as i16 - b[idx + 1] as i16).abs();
        let db = (a[idx + 2] as i16 - b[idx + 2] as i16).abs();
        if dr + dg + db > 9 {
            diff_px += 1;
            if diff_px > 2 {
                return false;
            }
        }
        i += step;
    }
    true
}

/// Alpha-blends a single pixel onto an RGBA buffer
#[inline]
fn blend_px(buf: &mut [u8], w: u32, h: u32, x: i32, y: i32, r: u8, g: u8, b: u8, alpha: f32) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 || alpha <= 0.001 {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let idx = ((y as u32 * w + x as u32) * 4) as usize;
    buf[idx] = (r as f32 * a + buf[idx] as f32 * inv).round() as u8;
    buf[idx + 1] = (g as f32 * a + buf[idx + 1] as f32 * inv).round() as u8;
    buf[idx + 2] = (b as f32 * a + buf[idx + 2] as f32 * inv).round() as u8;
    buf[idx + 3] = 255;
}

/// Renders an expanding translucent cyan-sky click ripple ring (420ms animation)
pub fn draw_click_ripple(buf: &mut [u8], w: u32, h: u32, ripple: &ClickRipple) {
    let t = (ripple.age_ms as f32 / 420.0).clamp(0.0, 1.0);
    let radius = 6.0 + t * 22.0;
    let ring_alpha = (1.0 - t) * 0.85;
    let fill_alpha = (1.0 - t) * 0.22;
    let half_stroke = 1.8;

    let min_x = (ripple.x - radius - 3.0).floor() as i32;
    let max_x = (ripple.x + radius + 3.0).ceil() as i32;
    let min_y = (ripple.y - radius - 3.0).floor() as i32;
    let max_y = (ripple.y + radius + 3.0).ceil() as i32;

    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let dx = px as f32 - ripple.x;
            let dy = py as f32 - ripple.y;
            let dist = (dx * dx + dy * dy).sqrt();
            let ring_dist = (dist - radius).abs();
            if ring_dist <= half_stroke + 0.8 {
                let edge = ((half_stroke + 0.8 - ring_dist) / 1.2).clamp(0.0, 1.0);
                blend_px(buf, w, h, px, py, 56, 189, 248, ring_alpha * edge);
            } else if dist < radius {
                blend_px(buf, w, h, px, py, 56, 189, 248, fill_alpha);
            }
        }
    }
}

/// Renders a crisp 16px white arrow cursor with dark outline (and soft glow when pressing left button)
pub fn draw_cursor_arrow(buf: &mut [u8], w: u32, h: u32, cx: i32, cy: i32, pressed: bool) {
    // Classic 12×18 cursor bitmap: 0 = transparent, 1 = dark outline, 2 = bright fill
    const SHAPE: [&str; 17] = [
        "1...........",
        "11..........",
        "121.........",
        "1221........",
        "12221.......",
        "122221......",
        "1222221.....",
        "12222221....",
        "122222221...",
        "1222222221..",
        "12222211111.",
        "1221221.....",
        "121.1221....",
        "11..1221....",
        "1....1221...",
        ".....1221...",
        "......11....",
    ];

    if pressed {
        // Subtle warm highlight halo under tip while dragging/clicking
        for dy in -6i32..=6 {
            for dx in -6i32..=6 {
                let d = ((dx * dx + dy * dy) as f32).sqrt();
                if d <= 6.0 {
                    let a = (1.0 - d / 6.0) * 0.45;
                    blend_px(buf, w, h, cx + dx, cy + dy, 251, 191, 36, a);
                }
            }
        }
    }

    for (ry, row) in SHAPE.iter().enumerate() {
        for (rx, ch) in row.bytes().enumerate() {
            match ch {
                b'1' => blend_px(buf, w, h, cx + rx as i32, cy + ry as i32, 15, 23, 42, 0.96),
                b'2' => blend_px(buf, w, h, cx + rx as i32, cy + ry as i32, 255, 255, 255, 1.0),
                _ => {}
            }
        }
    }
}

/// Copies a local file path to the Windows clipboard as `CF_HDROP` (file drop list)
/// so pressing Ctrl+V in WeChat, Feishu, QQ, Discord, Slack, or Explorer pastes
/// the actual animated `.gif` file instead of a frozen static frame!
#[cfg(windows)]
pub fn copy_file_to_clipboard(path: &Path) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT};

    const CF_HDROP: u32 = 15;
    const DROPEFFECT_COPY: u32 = 1;

    #[repr(C)]
    struct DropFiles {
        p_files: u32,
        pt_x: i32,
        pt_y: i32,
        f_nc: i32,
        f_wide: i32,
    }

    let abs_path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut path_str = abs_path.to_string_lossy().into_owned();
    // Strip Windows extended-length UNC prefix (`\\?\C:\...`) which some apps reject in CF_HDROP
    if let Some(stripped) = path_str.strip_prefix(r"\\?\") {
        path_str = stripped.to_string();
    }

    let mut wide: Vec<u16> = OsStr::new(&path_str).encode_wide().collect();
    wide.push(0); // null-terminate file path
    wide.push(0); // double-null terminate list

    let header_size = std::mem::size_of::<DropFiles>();
    let total_bytes = header_size + wide.len() * 2;

    unsafe {
        // Retry OpenClipboard briefly in case another app briefly holds the clipboard lock
        let mut opened = false;
        for _ in 0..8 {
            if OpenClipboard(HWND(std::ptr::null_mut())).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        if !opened {
            return Err("无法打开系统剪贴板，请稍后重试".to_string());
        }

        let res = (|| -> Result<(), String> {
            EmptyClipboard().map_err(|e| format!("清空剪贴板失败: {e}"))?;

            let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes)
                .map_err(|e| format!("分配剪贴板内存失败: {e}"))?;
            let ptr = GlobalLock(hmem) as *mut u8;
            if ptr.is_null() {
                return Err("锁定剪贴板内存失败".to_string());
            }

            let header = DropFiles {
                p_files: header_size as u32,
                pt_x: 0,
                pt_y: 0,
                f_nc: 0,
                f_wide: 1,
            };
            std::ptr::copy_nonoverlapping(
                &header as *const DropFiles as *const u8,
                ptr,
                header_size,
            );
            std::ptr::copy_nonoverlapping(
                wide.as_ptr() as *const u8,
                ptr.add(header_size),
                wide.len() * 2,
            );
            let _ = GlobalUnlock(hmem);

            SetClipboardData(CF_HDROP, HANDLE(hmem.0))
                .map_err(|e| format!("写入 CF_HDROP 失败: {e}"))?;

            // Also advertise Preferred DropEffect = DROPEFFECT_COPY (standard Explorer/WeChat behavior)
            let fmt_name: Vec<u16> = OsStr::new("Preferred DropEffect")
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let fmt_id = RegisterClipboardFormatW(windows::core::PCWSTR(fmt_name.as_ptr()));
            if fmt_id != 0 {
                if let Ok(heff) = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4) {
                    let eptr = GlobalLock(heff) as *mut u32;
                    if !eptr.is_null() {
                        *eptr = DROPEFFECT_COPY;
                        let _ = GlobalUnlock(heff);
                        let _ = SetClipboardData(fmt_id, HANDLE(heff.0));
                    }
                }
            }

            Ok(())
        })();

        let _ = CloseClipboard();
        res
    }
}

#[cfg(not(windows))]
pub fn copy_file_to_clipboard(_path: &Path) -> Result<(), String> {
    Err("CF_HDROP 文件剪贴板仅支持 Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_stream_matches_batch_and_keeps_duplicate_delays() {
        let frames: Vec<_> = (0..12).map(|i| {
            let mut rgba = make_solid_frame(129, 73, 28, 41, 19);
            if i % 3 != 0 {
                draw_cursor_arrow(&mut rgba, 129, 73, 10 + i/2, 19, false);
            }
            RecordedFrame {rgba, delay_ms: (i as u32 + 2) * 17}
        }).collect();
        let expected = encode_gif_bytes(129,73,&frames,10,None).unwrap();
        let (tx,rx) = std::sync::mpsc::sync_channel(2);
        let worker = std::thread::spawn(move || encode_stream(129,73,rx.into_iter(),10));
        for f in frames { tx.send(f).unwrap(); }
        drop(tx);
        assert!(worker.join().unwrap().unwrap() == expected);
        assert!(encode_stream(129,73,std::iter::empty(),10).is_err());
    }

    #[test]
    fn only_sustained_failures_pause_and_preserve_frames() {
        let mut s = GifRecSession::new(0,0,80,80,GifRecConfig::default());
        s.phase = GifRecPhase::Recording;
        for _ in 0..4 { assert!(!s.note_capture_failure()); }
        s.push_raw_frame(vec![255;80*80*4],67,None);
        for _ in 0..4 { assert!(!s.note_capture_failure()); }
        assert!(s.note_capture_failure());
        assert!(s.status().capture_failed);
        assert_eq!(s.phase,GifRecPhase::Paused);
        assert_eq!(s.frame_count(),1);
        s.clear_capture_error();
        assert!(!s.status().capture_failed);
        assert!(s.error.is_none());
        assert_eq!(s.frame_count(),1);
    }

    #[test]
    fn rerecord_invalidates_previous_encoder() {
        let mut session = GifRecSession::new(0, 0, 2, 2, GifRecConfig::default());
        let old = Arc::downgrade(&session.encode_progress);
        session.reset_for_rerecord();
        let frames = [RecordedFrame { rgba: vec![255; 16], delay_ms: 80 }];
        assert!(encode_recording(2, 2, &frames, 10, Some(old)).is_err());
        assert_eq!(session.status().encode_progress, 0);
    }

    fn make_solid_frame(w: u32, h: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
        let mut out = vec![0u8; (w * h * 4) as usize];
        for px in out.chunks_exact_mut(4) {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = 255;
        }
        out
    }

    fn paint_rect(buf: &mut [u8], w: u32, x0: u32, y0: u32, rw: u32, rh: u32, r: u8, g: u8, b: u8) {
        for y in y0..(y0 + rh) {
            for x in x0..(x0 + rw) {
                let i = ((y * w + x) * 4) as usize;
                buf[i] = r;
                buf[i + 1] = g;
                buf[i + 2] = b;
                buf[i + 3] = 255;
            }
        }
    }

    #[test]
    fn test_gif_encode_decode_roundtrip() {
        let (w, h) = (96u32, 64u32);
        let mut f0 = make_solid_frame(w, h, 18, 26, 46);
        paint_rect(&mut f0, w, 10, 10, 20, 20, 56, 189, 248);

        let mut f1 = f0.clone();
        paint_rect(&mut f1, w, 40, 14, 24, 20, 244, 63, 94);

        let f2 = f1.clone(); // Identical frame should produce 1x1 hold frame

        let frames = vec![
            RecordedFrame { rgba: f0, delay_ms: 80 },
            RecordedFrame { rgba: f1, delay_ms: 120 },
            RecordedFrame { rgba: f2, delay_ms: 100 },
        ];

        let prog = Arc::new(AtomicU8::new(0));
        let bytes = encode_gif_bytes(w, h, &frames, 10, Some(&prog)).expect("encode ok");
        assert!(bytes.starts_with(b"GIF89a"));
        assert_eq!(prog.load(Ordering::Relaxed), 100);

        let mut dec = gif::DecodeOptions::new();
        dec.set_color_output(gif::ColorOutput::RGBA);
        let mut reader = dec.read_info(std::io::Cursor::new(&bytes)).expect("decode header");
        assert_eq!(reader.width(), w as u16);
        assert_eq!(reader.height(), h as u16);

        let mut count = 0usize;
        let mut second_frame_subrect = false;
        while let Some(fr) = reader.read_next_frame().expect("read frame") {
            if count == 1 {
                // Dirty bounding box optimization should shrink sub-frame well below full 96x64
                assert!(fr.width < w as u16 && fr.height < h as u16);
                assert_eq!(fr.left, 40);
                assert_eq!(fr.top, 14);
                second_frame_subrect = true;
            }
            if count == 2 {
                assert_eq!(fr.width, 1);
                assert_eq!(fr.height, 1);
            }
            count += 1;
        }
        assert_eq!(count, 3);
        assert!(second_frame_subrect);
    }

    #[test]
    fn test_duplicate_frame_coalescing_and_cursor_overlay() {
        let mut sess = GifRecSession::new(
            100,
            100,
            120,
            80,
            GifRecConfig {
                fps: 12,
                scale_preset: "original".to_string(),
                show_cursor: true,
            },
        );
        sess.phase = GifRecPhase::Recording;

        let base = make_solid_frame(120, 80, 30, 41, 59);
        // Frame 1: cursor outside
        sess.push_raw_frame(base.clone(), 80, Some((10, 10, false)));
        // Frame 2: identical frame -> coalesced into Frame 1!
        sess.push_raw_frame(base.clone(), 80, Some((10, 10, false)));
        assert_eq!(sess.frames.len(), 1);
        assert_eq!(sess.frames[0].raw().unwrap().delay_ms, 160);
        assert_eq!(sess.elapsed_ms, 160);

        // Frame 3: cursor enters and clicks inside recording area -> draws cursor & ripple -> new frame!
        sess.push_raw_frame(base.clone(), 80, Some((150, 140, true)));
        assert_eq!(sess.frames.len(), 2);
        assert_eq!(sess.ripples.len(), 1);
        assert_eq!(sess.elapsed_ms, 240);
        let ptr = sess.frames[0].raw().unwrap().rgba.as_ptr();
        let kb = sess.status().estimated_kb;
        let moved = sess.take_frames();
        assert_eq!(ptr, moved[0].raw().unwrap().rgba.as_ptr());
        assert!(sess.frames.is_empty());
        assert_eq!(sess.status().frame_count, 2);
        assert_eq!(sess.status().estimated_kb, kb);
        sess.restore_frames(moved);
        assert_eq!(sess.frame_count(), 2);
        assert_eq!(sess.frames[0].raw().unwrap().rgba.as_ptr(), ptr);
        sess.reset_for_rerecord();
        assert_eq!(sess.status().frame_count, 0);
    }

    #[test]
    fn sparse_batch_coalesces_and_preserves_preview_and_delays() {
        let (w,h)=(256,128);
        let mut session=GifRecSession::new(0,0,w,h,GifRecConfig {
            fps:15, scale_preset:"original".into(), show_cursor:false
        });
        session.phase=GifRecPhase::Recording;
        let mut expected=Vec::new();
        for i in 0..40 {
            let mut rgba=vec![255;w as usize*h as usize*4];
            for y in 8..24 {
                let pos=(y*w as usize+4*i)*4;
                rgba[pos..pos+64].fill(0);
            }
            session.push_raw_frame(rgba.clone(),65,None);
            session.push_raw_frame(rgba.clone(),68,None);
            expected.push(RecordedFrame{rgba,delay_ms:133});
        }
        assert_eq!(session.frame_count(),expected.len());
        assert_eq!(session.elapsed_ms,5320);
        assert!(session.frames[1].raw().is_none());
        let mut pending=session.take_frames();
        assert!(pending.iter().map(BufferedFrame::retained_bytes).sum::<usize>() < expected[0].rgba.len()*4);
        assert_eq!(pending.first().unwrap().raw().unwrap().rgba,expected[0].rgba);
        let bytes=encode_buffered(w,h,&mut pending,10,None).unwrap();
        assert!(bytes==encode_recording(w,h,&expected,10,None).unwrap());
        session.restore_frames(pending);
        session.reset_for_rerecord();
        assert_eq!(session.frame_count(),0);
    }

    #[test]
    fn recycled_capture_does_not_alias_preview_or_encoder() {
        let (w, h) = (257, 129);
        let mut session = GifRecSession::new(0, 0, w, h, GifRecConfig::default());
        session.phase = GifRecPhase::Recording;
        let mut spare = Vec::new();
        let mut expected = Vec::new();
        let mut allocations = 0;
        for i in 0..48 {
            let mut pixels = std::mem::take(&mut spare);
            if pixels.is_empty() {
                allocations += 1;
                pixels.resize((w * h * 4) as usize, 0);
            }
            pixels.fill(255);
            for y in 7..23 {
                let j = (y * w as usize + i / 2 * 7) * 4;
                pixels[j..j+64].fill(0);
            }
            if i % 2 == 0 {
                expected.push(RecordedFrame {rgba:pixels.clone(),delay_ms:134});
            }
            let address = pixels.as_ptr();
            assert!(!session.push_recycling(pixels, 67, None, &mut spare));
            if i % 2 == 1 {
                assert_eq!(address, spare.as_ptr());
            }
            spare.fill(17);
        }
        assert_eq!(allocations, 3);
        let mut pending = session.take_frames();
        assert_eq!(pending.len(), expected.len());
        assert_eq!(pending[0].raw().unwrap().rgba, expected[0].rgba);
        let encoded = encode_buffered(w,h,&mut pending,10,None).unwrap();
        assert!(encoded == encode_recording(w,h,&expected,10,None).unwrap());
    }

    #[test]
    fn downscaled_frames_never_return_a_smaller_capture_buffer() {
        let mut session = GifRecSession::new(0,0,1000,100,GifRecConfig::default());
        session.phase = GifRecPhase::Recording;
        let mut spare=Vec::new();
        for _ in 0..3 {
            session.push_recycling(vec![255;400000],67,None,&mut spare);
            assert!(spare.is_empty());
        }
        assert_eq!(session.frame_count(),1);
    }
}
