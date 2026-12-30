#[path = "predict.rs"]
mod predict;
use image::RgbaImage;
use ort::{session::Session, value::Tensor};
use std::{
    io::{Read, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const ARG: &str = "--yeahshot-matting-worker-v1";
const SIDE: usize = predict::SIDE as usize;
const N: usize = SIDE * SIDE;
const MAGIC: &[u8; 4] = b"MTG1";
#[derive(Clone, Copy)]
struct Model {
    file: &'static str,
    size: u64,
    hash: &'static str,
    mean: [f32; 3],
}
const MODEL: Model = Model {
    file: "inspyrenet-768.onnx",
    size: 394931783,
    hash: "e84041a1d027a6d1aa23034ce95e7434d1208df5821ad71228c3ec24a678a070",
    mean: [0.485, 0.456, 0.406],
};
impl Model {
    fn path(self) -> std::path::PathBuf {
        let downloaded = crate::ocr::downloaded_models_dir().join(self.file);
        if downloaded.metadata().is_ok_and(|m| m.len() == self.size) {
            return downloaded;
        }
        if let Some(path) = std::env::current_exe().ok().and_then(|exe| {
            Some(
                exe.parent()?
                    .join("resources")
                    .join("models")
                    .join(self.file),
            )
        }) {
            if path.metadata().is_ok_and(|m| m.len() == self.size) {
                return path;
            }
        }
        downloaded
    }
    fn valid(self, p: &std::path::Path) -> bool {
        use sha2::{Digest, Sha256};
        let Ok(mut file) = std::fs::File::open(p) else { return false };
        if !file.metadata().is_ok_and(|m|m.len()==self.size) {return false;}
        let mut hash = Sha256::new();
        let mut buf = [0u8; 65536];
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => hash.update(&buf[..n]),
                Err(_) => return false,
            }
        }
        hash.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() == self.hash
    }
}
pub fn installed() -> bool {
    let m = MODEL;
    m.path().metadata().is_ok_and(|v| v.len() == m.size)
}

#[path = "install.rs"]
mod installer;
pub use installer::{cancel_for, cancel_prefix, install};

pub fn serve_if_worker() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return false;
    }
    let _ = serve();
    true
}

fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let spec = MODEL;
    let model = spec.path();
    let env = ort::init().build()?;
    let builder = Session::builder(&env)?
        .with_intra_threads(6)?
        .with_memory_pattern(false)?;
    let gpu = cfg!(feature = "directml") && !std::env::args_os().any(|a| a == "--cpu");
    let mut builder = if gpu {
        builder
            .with_parallel_execution(false)?
            .with_execution_providers([ort::ep::DirectML::default().build().error_on_failure()])?
    } else {
        builder.with_execution_providers([ort::ep::CPU::default()
            .with_arena_allocator(false)
            .build()])?
    };
    let mut session = {
        use sha2::{Digest, Sha256};
        let mut bytes = Vec::with_capacity(spec.size as usize);
        std::fs::File::open(model)?
            .take(spec.size + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 != spec.size
            || Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
                != spec.hash
        {
            return Err("invalid weights".into());
        }
        builder.commit_from_memory(&bytes)?
    };
    if gpu && std::env::args_os().any(|a| a == "--warmup") {
        let blank = Tensor::from_array(([1, 3, SIDE, SIDE], vec![0f32; 3 * N]))?;
        let _ = session.run(ort::inputs![&blank])?;
    }
    let (mut input, mut output) = (std::io::stdin().lock(), std::io::stdout().lock());
    let mut rgb = vec![0u8; 3 * N];
    loop {
        let mut magic = [0; 4];
        input.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err("frame".into());
        }
        input.read_exact(&mut rgb)?;
        let stddev = [0.229, 0.224, 0.225];
        let mut values = vec![0f32; 3 * N];
        for (i, p) in rgb.chunks_exact(3).enumerate() {
            for c in 0..3 {
                values[i + c * N] = (p[c] as f32 / 255.0 - spec.mean[c]) / stddev[c]
            }
        }
        let x = Tensor::from_array(([1, 3, SIDE, SIDE], values))?;
        let ys = session.run(ort::inputs![&x])?;
        let (shape, data) = ys[0].try_extract_tensor::<f32>()?;
        if data.len() != N || !shape.ends_with(&[SIDE as i64, SIDE as i64]) {
            return Err("mask".into());
        }
        let mask = alpha_bytes(data, true).ok_or("invalid alpha")?;
        output.write_all(&mask)?;
        output.flush()?;
    }
}
fn alpha_bytes(data: &[f32], normalized: bool) -> Option<Vec<u8>> {
    data.iter()
        .map(|&v| {
            if !v.is_finite() {
                return None;
            }
            let a = if normalized {
                if !(-0.00001..=1.00001).contains(&v) {
                    return None;
                }
                v.clamp(0., 1.)
            } else {
                1. / (1. + (-v).exp())
            };
            Some((255. * a).round() as u8)
        })
        .collect()
}
#[test]
fn alpha_contracts() {
    assert_eq!(
        alpha_bytes(&[0., 0.5, 1.0000001], true),
        Some(vec![0, 128, 255])
    );
    assert_eq!(alpha_bytes(&[0.], false), Some(vec![128]));
    assert!(alpha_bytes(&[f32::NAN], true).is_none());
    assert!(alpha_bytes(&[-1.], true).is_none());
}
struct Worker {
    cpu: bool,
    used: bool,
    child: Arc<Mutex<Child>>,
    pipes: (ChildStdin, ChildStdout),
}
impl Drop for Worker {
    fn drop(&mut self) {
        stop(&self.child)
    }
}
fn stop(child: &Mutex<Child>) {
    if let Ok(mut p) = child.lock() {
        let _ = p.kill();
        let _ = p.wait();
    }
}
static SLOT: Mutex<Option<Worker>> = Mutex::new(None);
fn start(cpu: bool, warmup: bool) -> std::io::Result<Worker> {
    let mut cmd = Command::new(std::env::current_exe()?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.arg(ARG);
    if cpu {
        cmd.arg("--cpu");
    } else if warmup {
        cmd.arg("--warmup");
    }
    let mut p = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let pipes = (p.stdin.take().unwrap(), p.stdout.take().unwrap());
    Ok(Worker {
        cpu,
        used: false,
        child: Arc::new(Mutex::new(p)),
        pipes,
    })
}
pub fn preload() {
    if !installed() {
        return;
    }
    if let Ok(mut slot) = SLOT.try_lock() {
        if slot.is_none() {
            if let Ok(w) = start(false, true) {
                expire(&w, 90);
                *slot = Some(w);
            }
        }
    }
}
pub fn infer(
    win: &tauri::WebviewWindow,
    session: Option<&str>,
    img: &RgbaImage,
    retry: bool,
) -> Result<Vec<u8>, String> {
    let mut slot = SLOT.lock().map_err(|_| "请重试")?;
    super::source(win, session)?;

    let mut cpu = false;
    let prediction = loop {
        if slot.is_none() {
            *slot = Some(start(cpu, false).map_err(|_| "无法启动智能抠图")?)
        }
        let worker = slot.as_mut().unwrap();
        let child = worker.child.clone();
        let key = super::source_key(win.label(), session);
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let since = Instant::now();
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                rx.recv_timeout(Duration::from_millis(150))
            {
                if since.elapsed() > Duration::from_secs(30)
                    || !super::SOURCES.read().contains_key(&key)
                {
                    stop(&child);
                    return;
                }
            }
        });
        let (input, output) = &mut worker.pipes;
        let result = predict::predict(img, retry, input, output);
        drop(tx);
        if result.is_err() {
            let failed_cpu = worker.cpu;
            *slot = None;
            if !failed_cpu {
                super::source(win, session)?;
                cpu = true;
                continue;
            }
            if !MODEL.valid(&MODEL.path()) {
                return Err("MODEL_INVALID".into());
            }
            return Err("智能抠图未完成，请重试或改用颜色".into());
        }
        // Keep the longer grace period for batches, not isolated captures.
        let idle = if worker.used { 600 } else { 180 };
        worker.used = true;
        expire(worker, idle);
        break result.map_err(|e| e.to_string())?;
    };
    drop(slot);
    super::refine::guided(img, &prediction).ok_or_else(|| "请重新截图".into())
}
fn expire(worker: &Worker, idle_secs: u64) {
    let id = Arc::downgrade(&worker.child);
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let token = LAST.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(idle_secs));
        if let Ok(mut slot) = SLOT.lock() {
            if LAST.load(std::sync::atomic::Ordering::SeqCst) == token
                && slot
                    .as_ref()
                    .is_some_and(|w| id.ptr_eq(&Arc::downgrade(&w.child)))
            {
                *slot = None
            }
        }
    });
}
