//! Isolated per-host PP-OCR worker process (enabled by default).
//! Only inherited stdin/stdout carry image bytes and OCR results.
//! Killing this child process on idle or tier switch returns 100% of ONNX Runtime arena memory to Windows.
use super::models::OcrTier;
use super::OcrOutput;
use parking_lot::Mutex;
use std::{
    io::{self, Read, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

const ARG: &str = "--yeahshot-ocr-worker-v1";
const MAGIC: [u8; 4] = *b"OCR2";
const MAGIC_WARM: [u8; 4] = *b"OCRW";
const MAX_RESULT: usize = 16 * 1024 * 1024;
type Reply = Result<OcrOutput, String>;

fn fits(w: u32, h: u32) -> bool {
    w > 0 && h > 0 && w <= 32767 && h <= 32767 && w as u64 * h as u64 <= 64 * 1024 * 1024
}

fn number(input: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn serve(input: &mut impl Read, out: &mut impl Write) -> io::Result<()> {
    loop {
        let mut magic = [0; 4];
        if input.read(&mut magic[..1])? == 0 {
            return Ok(());
        }
        input.read_exact(&mut magic[1..])?;
        if magic == MAGIC_WARM {
            let mut tier_byte = [0u8; 1];
            input.read_exact(&mut tier_byte)?;
            let tier = OcrTier::from_wire(tier_byte[0])
                .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
            let status: u32 = if super::warm_tier_with_fallback(tier, &mut super::ppocr_slot().lock()).is_ok() {
                0
            } else {
                1
            };
            out.write_all(&status.to_le_bytes())?;
            out.flush()?;
            continue;
        }
        if magic != MAGIC {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut tier_byte = [0u8; 1];
        input.read_exact(&mut tier_byte)?;
        let tier = OcrTier::from_wire(tier_byte[0])
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
        let (w, h) = (number(input)?, number(input)?);
        if !fits(w, h) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut border = [0; 3];
        input.read_exact(&mut border)?;
        // Consume all input before inference, even when model loading fails.
        let mut row = vec![0; w as usize * 4];
        let padded = super::build_padded_rgb(w, h, border, |_, dst| {
            input.read_exact(&mut row)?;
            super::rgba_row(&row, dst);
            Ok(())
        })?;
        let result = super::infer_with_fallback(tier, w, h, padded, &mut super::ppocr_slot().lock());
        let bytes = serde_json::to_vec(&result)?;
        if bytes.len() > MAX_RESULT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        out.write_all(&(bytes.len() as u32).to_le_bytes())?;
        out.write_all(&bytes)?;
        out.flush()?;
    }
}

/// Dispatch before registering the single-instance handler or opening WebViews.
pub fn serve_if_worker() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return false;
    }
    if std::env::var("YEAHSHOT_OCR_PIPE").as_deref() != Ok("1")
        || serve(&mut io::stdin().lock(), &mut io::stdout().lock()).is_err()
    {
        std::process::exit(2);
    }
    true
}

// Keep only one short-lived, byte-for-byte matching selection. Never cache
// private captures, failing engines or fallback responses.
struct Recent {
    size: (u32, u32),
    tier: OcrTier,
    pixels: Vec<u8>,
    result: OcrOutput,
    at: Instant,
}

static RECENT: Mutex<Option<Recent>> = Mutex::new(None);
pub(super) fn clear_recent() { RECENT.lock().take(); }

impl Recent {
    fn matches(&self, image: super::RgbaView<'_>, tier: OcrTier) -> bool {
        self.tier == tier && self.size == image.dimensions() && self.at.elapsed().as_secs() < 15
            && self.pixels.chunks_exact(self.size.0 as usize * 4).enumerate()
                .all(|(y, row)| row == image.row(y))
    }
}

struct Worker {
    process: Arc<Mutex<Child>>,
    sender: ChildStdin,
    receiver: ChildStdout,
    tier: OcrTier,
    last_used: Instant,
}

impl Worker {
    fn start(tier: OcrTier) -> io::Result<Self> {
        let mut cmd = Command::new(std::env::current_exe()?);
        cmd.arg(ARG)
            .env("YEAHSHOT_OCR_PIPE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn()?;
        let sender = child.stdin.take().expect("piped stdin");
        let receiver = child.stdout.take().expect("piped stdout");
        Ok(Self {
            process: Arc::new(Mutex::new(child)),
            sender,
            receiver,
            tier,
            last_used: Instant::now(),
        })
    }

    fn warm(&mut self, tier: OcrTier) -> io::Result<bool> {
        self.sender.write_all(&MAGIC_WARM)?;
        self.sender.write_all(&[tier.to_wire()])?;
        self.sender.flush()?;
        let status = number(&mut self.receiver)?;
        self.tier = tier;
        self.last_used = Instant::now();
        Ok(status == 0)
    }

    fn exchange(&mut self, image: super::RgbaView<'_>, tier: OcrTier) -> io::Result<Reply> {
        let (w, h) = image.dimensions();
        self.sender.write_all(&MAGIC)?;
        self.sender.write_all(&[tier.to_wire()])?;
        self.sender.write_all(&w.to_le_bytes())?;
        self.sender.write_all(&h.to_le_bytes())?;
        self.sender
            .write_all(&super::sample_border_median_rgb(image))?;
        // Avoid allocating a complete contiguous copy for a cropped desktop view.
        {
            let mut pipe = io::BufWriter::with_capacity(64 * 1024, &mut self.sender);
            for y in 0..h as usize { pipe.write_all(image.row(y))?; }
            pipe.flush()?;
        }
        self.sender.flush()?;
        let count = number(&mut self.receiver)? as usize;
        if count > MAX_RESULT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = vec![0; count];
        self.receiver.read_exact(&mut bytes)?;
        self.tier = tier;
        Ok(serde_json::from_slice(&bytes)?)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Stateless inference process with no persistent writes; killing returns 100% of ORT RAM.
        let mut child = self.process.lock();
        let _ = child.kill();
        let _ = child.wait();
    }
}

static SLOT: OnceLock<Mutex<Option<Worker>>> = OnceLock::new();
static PREWARMING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(super) fn prewarm_async(tier: OcrTier) {
    if is_running() {
        return;
    }
    if PREWARMING
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Relaxed,
        )
        .is_err()
    {
        return;
    }
    std::thread::spawn(move || {
        struct ResetFlag;
        impl Drop for ResetFlag {
            fn drop(&mut self) {
                PREWARMING.store(false, std::sync::atomic::Ordering::Release);
            }
        }
        let _guard = ResetFlag;
        let Some(mut slot) = SLOT.get_or_init(|| Mutex::new(None)).try_lock() else {
            return;
        };
        if slot
            .as_mut()
            .is_some_and(|s| s.tier == tier && matches!(s.process.lock().try_wait(), Ok(None)))
        {
            return;
        }
        slot.take();
        if let Ok(mut w) = Worker::start(tier) {
            if w.warm(tier).is_ok() {
                *slot = Some(w);
            }
        }
    });
}

pub(super) fn unload(idle_secs: u64) {
    if let Some(mut cache) = RECENT.try_lock() {
        if cache.as_ref().is_some_and(|hit| hit.at.elapsed().as_secs() >= idle_secs.min(15)) { cache.take(); }
    }
    if let Some(mut guard) = SLOT.get().and_then(|s| s.try_lock()) {
        if guard
            .as_ref()
            .is_some_and(|w| w.last_used.elapsed().as_secs() >= idle_secs)
        {
            crate::diagnostics::append_log(
                "INFO",
                &format!(
                    "Unloading idle OCR worker subprocess ({}) after {}s inactivity",
                    guard.as_ref().unwrap().tier.as_str(),
                    idle_secs
                ),
            );
            guard.take();
        }
    }
}

/// Immediately terminate the worker subprocess (used on tier switch, model delete, or manual RAM release).
pub(super) fn reset() {
    clear_recent();
    if let Some(slot) = SLOT.get() {
        let mut guard = slot.lock();
        if guard.is_some() {
            guard.take();
        }
    }
}

pub(super) fn is_running() -> bool {
    SLOT.get()
        .and_then(|s| s.try_lock())
        .is_some_and(|g| g.is_some())
}

pub(super) fn run(image: super::RgbaView<'_>, tier: OcrTier) -> Result<OcrOutput, String> {
    let (w, h) = image.dimensions();
    if !fits(w, h) {
        return super::recognize_inproc(image, tier);
    }
    let mut slot = SLOT.get_or_init(|| Mutex::new(None)).lock();
    // Restart child if dead OR if switching to a different model tier (ensures old ORT arena is 100% freed).
    if slot.as_mut().is_some_and(|s| {
        s.tier != tier || !matches!(s.process.lock().try_wait(), Ok(None))
    }) {
        slot.take();
    }
    if slot.is_none() {
        match Worker::start(tier) {
            Ok(s) => *slot = Some(s),
            Err(err) => {
                crate::diagnostics::append_log(
                    "WARN",
                    &format!("Failed to start OCR worker subprocess ({err}), running in-process"),
                );
                return super::recognize_inproc(image, tier);
            }
        }
    }
    let worker = slot.as_mut().unwrap();
    let eligible = w as u64 * h as u64 <= 512 * 1024
        && !super::PRIVATE.load(std::sync::atomic::Ordering::Acquire);
    if eligible {
        let cache = RECENT.lock();
        if let Some(hit) = cache.as_ref().filter(|v| v.matches(image, tier)) {
            worker.last_used = Instant::now();
            return Ok(hit.result.clone());
        }
    }
    // Bounded watchdog covers stalled inference or pipe writes.
    let active = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let timer = tokio::runtime::Handle::try_current().ok().map(|runtime| {
        let child = worker.process.clone();
        let armed = active.clone();
        runtime.spawn(async move {
            tokio::time::sleep(Duration::from_secs(120)).await;
            let mut guard = child.lock();
            if armed.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = guard.kill();
            }
        })
    });
    let result = worker.exchange(image, tier);
    if let Some(t) = timer {
        let _guard = worker.process.lock();
        active.store(false, std::sync::atomic::Ordering::Relaxed);
        t.abort();
    }
    worker.last_used = Instant::now();
    match result {
        Ok(Ok(out)) => {
            if eligible && !out.lines.is_empty() && super::is_cacheable_engine(&out.engine_name) {
                let mut cache = RECENT.lock();
                if !super::PRIVATE.load(std::sync::atomic::Ordering::Acquire) {
                    *cache = Some(Recent {size: (w,h), tier, pixels: image.packed().into_owned(),
                        result: out.clone(), at: Instant::now()});
                }
            }
            Ok(out)
        },
        Ok(Err(e)) => {
            slot.take();
            Err(e)
        }
        Err(e) => {
            slot.take();
            let msg = format!("OCR 独立推理进程异常退出（{e}），请重试");
            crate::diagnostics::append_log("ERROR", &msg);
            Err(msg)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeat_requires_exact_pixels_dimensions_tier_and_freshness() {
        let input = [1u8; 16];
        let mut recent = Recent { size: (2,2), tier: OcrTier::Fast, pixels: input.to_vec(),
            result: OcrOutput {engine_name: "PP-OCR".into(), lines: vec![]}, at: Instant::now() };
        let view = super::super::RgbaView::new(&input, 2, 2).unwrap();
        assert!(recent.matches(view, OcrTier::Fast));
        assert!(!recent.matches(view, OcrTier::Balanced));
        assert!(!recent.matches(super::super::RgbaView::new(&input, 1,4).unwrap(), OcrTier::Fast));
        recent.pixels[15] = 2;
        assert!(!recent.matches(view, OcrTier::Fast));
        recent.pixels[15] = 1;
        recent.at -= Duration::from_secs(16);
        assert!(!recent.matches(view, OcrTier::Fast));
    }

    #[test]
    fn framing_rejects_malformed_or_incomplete_requests() {
        assert!(!fits(u32::MAX, u32::MAX));
        for input in [
            b"BAD!".as_slice(),
            b"OCR2",
            b"OCR2\x99",
            b"OCR2\x00\0\0\0\0\x01\0\0\0",
            b"OCR2\x00\x01\0\0\0\x01\0\0\0abcxx",
        ] {
            let mut out = vec![];
            assert!(serve(&mut &input[..], &mut out).is_err());
            assert!(out.is_empty());
        }
        assert!(serve(&mut &[][..], &mut vec![]).is_ok());
    }
}
