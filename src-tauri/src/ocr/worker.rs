//! Optional per-host PP-OCR process. Only inherited stdin/stdout carry
//! image bytes and results. No capture data goes into paths or command lines.
use super::{OcrLineBox, OcrOutput, PRIMARY_ENGINE};
use parking_lot::Mutex;
use std::{
    io::{self, Read, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

const ARG: &str = "--yeahshot-ocr-worker-v1";
const MAGIC: [u8; 4] = *b"OCR1";
const MAX_RESULT: usize = 16 * 1024 * 1024;
type Reply = Result<Vec<OcrLineBox>, String>;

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
        if magic != MAGIC {
            return Err(io::ErrorKind::InvalidData.into());
        }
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
        let result =
            super::infer(w, h, padded, &mut super::ppocr_slot().lock()).map(|out| out.lines);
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

struct Worker {
    process: Arc<Mutex<Child>>,
    sender: ChildStdin,
    receiver: ChildStdout,
    last_used: Instant,
}
impl Worker {
    fn start() -> io::Result<Self> {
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
            last_used: Instant::now(),
        })
    }

    fn exchange(&mut self, image: super::RgbaView<'_>) -> io::Result<Reply> {
        let (w, h) = image.dimensions();
        self.sender.write_all(&MAGIC)?;
        self.sender.write_all(&w.to_le_bytes())?;
        self.sender.write_all(&h.to_le_bytes())?;
        self.sender
            .write_all(&super::sample_border_median_rgb(image))?;
        self.sender.write_all(&image.packed())?;
        self.sender.flush()?;
        let count = number(&mut self.receiver)? as usize;
        if count > MAX_RESULT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = vec![0; count];
        self.receiver.read_exact(&mut bytes)?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        // This is a private stateless inference process with no persistent writes.
        let mut child = self.process.lock();
        let _ = child.kill();
        let _ = child.wait();
    }
}
static SLOT: OnceLock<Mutex<Option<Worker>>> = OnceLock::new();

pub(super) fn unload(idle_secs: u64) {
    if let Some(mut guard) = SLOT.get().and_then(|s| s.try_lock()) {
        if guard
            .as_ref()
            .is_some_and(|w| w.last_used.elapsed().as_secs() >= idle_secs)
        {
            guard.take();
        }
    }
}

pub(super) fn run(image: super::RgbaView<'_>) -> Result<OcrOutput, String> {
    let (w, h) = image.dimensions();
    if !fits(w, h) {
        return super::recognize_ppocrv4(image);
    }
    let mut slot = SLOT.get_or_init(|| Mutex::new(None)).lock();
    if slot
        .as_mut()
        .is_some_and(|s| !matches!(s.process.lock().try_wait(), Ok(None)))
    {
        slot.take();
    }
    if slot.is_none() {
        match Worker::start() {
            Ok(s) => *slot = Some(s),
            Err(_) => return super::recognize_ppocrv4(image),
        }
    }
    let worker = slot.as_mut().unwrap();
    // An app OCR command already runs on the blocking pool. A bounded
    // watchdog on the existing runtime also covers a stalled pipe write.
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
    let result = worker.exchange(image);
    if let Some(t) = timer {
        let _guard = worker.process.lock();
        active.store(false, std::sync::atomic::Ordering::Relaxed);
        t.abort();
    }
    worker.last_used = Instant::now();
    match result {
        Ok(Ok(lines)) => Ok(OcrOutput {
            engine_name: PRIMARY_ENGINE.into(),
            lines,
        }),
        Ok(Err(e)) => {
            slot.take();
            Err(e)
        }
        Err(_) => {
            slot.take();
            // Do not repeat a potentially crashing inference in the UI host.
            Err("OCR worker unavailable".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn framing_rejects_malformed_or_incomplete_requests() {
        assert!(!fits(u32::MAX, u32::MAX));
        for input in [
            b"BAD!".as_slice(),
            b"OCR1",
            b"OCR1\0\0\0\0\x01\0\0\0",
            b"OCR1\x01\0\0\0\x01\0\0\0abcxx",
        ] {
            let mut out = vec![];
            assert!(serve(&mut &input[..], &mut out).is_err());
            assert!(out.is_empty());
        }
        assert!(serve(&mut &[][..], &mut vec![]).is_ok());
    }
}
