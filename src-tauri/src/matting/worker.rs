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
#[cfg(feature = "inspyrenet-preview")]
const MODEL: Model = Model {
    file: "inspyrenet-768.onnx",
    size: 394931783,
    hash: "e84041a1d027a6d1aa23034ce95e7434d1208df5821ad71228c3ec24a678a070",
    mean: [0.485, 0.456, 0.406],
};
#[cfg(not(feature = "inspyrenet-preview"))]
const MODEL: Model = Model {
    file: "birefnet-lite-1024.onnx",
    size: 180666557,
    hash: "a97176abb6fe55525b11113bf5bead5a9b5866b2c0d4ac058186cabb86cadfff",
    mean: [0.485, 0.456, 0.406],
};
impl Model {
    fn path(self) -> std::path::PathBuf {
        #[cfg(feature = "inspyrenet-preview")]
        if let Some(path) = std::env::current_exe().ok().and_then(|exe| {
            Some(exe.parent()?.join("resources").join("models").join(self.file))
        }) {
            if path.is_file() {
                return path;
            }
        }
        crate::ocr::downloaded_models_dir().join(self.file)
    }
    #[cfg(not(feature = "inspyrenet-preview"))]
    fn valid(self, p: &std::path::Path) -> bool {
        p.metadata().is_ok_and(|m| m.len() == self.size)
            && crate::ocr::models::sha256_file(p).is_ok_and(|v| v.eq_ignore_ascii_case(self.hash))
    }
}
pub fn installed() -> bool {
    let m = MODEL;
    // The isolated worker verifies the entire file before loading it.
    #[cfg(feature = "inspyrenet-preview")]
    return m.path().metadata().is_ok_and(|v| v.len() == m.size);
    #[cfg(not(feature = "inspyrenet-preview"))]
    m.valid(&m.path())
}
#[cfg(feature = "inspyrenet-preview")]
pub async fn install(_: &tauri::WebviewWindow) -> Result<(), String> {
    Err("请重新安装或完整解压应用".into())
}
#[cfg(not(feature = "inspyrenet-preview"))]
static DOWNLOAD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
#[cfg(not(feature = "inspyrenet-preview"))]
pub async fn install(win: &tauri::WebviewWindow) -> Result<(), String> {
    use tauri::Emitter;
    let _guard = DOWNLOAD.try_lock().map_err(|_| "另一窗口正在下载")?;
    let spec = MODEL;
    let dest = spec.path();
    if spec.valid(&dest) {
        return Ok(());
    }
    std::fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
    let part = dest.with_extension("onnx.part");
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(1800))
        .build()
        .map_err(|e| e.to_string())?;
    for host in ["hf-mirror.com", "huggingface.co"] {
        let url=format!("https://{host}/AssetFurnace/birefnet-lite-onnx/resolve/7d8f1d2b2bb8ece3c6feeefc1a10682fd5de53b0/{}?download=true",spec.file);
        super::source(win)?;
        let offset = part.metadata().map(|f| f.len()).unwrap_or(0);
        let mut req = client.get(url);
        if offset > 0 && offset < spec.size {
            req = req.header(reqwest::header::RANGE, format!("bytes={offset}-"));
        }
        let Ok(mut r) = req.send().await.and_then(|r| r.error_for_status()) else {
            continue;
        };
        let resume = r.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        if resume {
            let range = format!("bytes {}-{}/{}", offset, spec.size - 1, spec.size);
            if r.headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|h| h.to_str().ok())
                != Some(range.as_str())
            {
                continue;
            }
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resume)
            .truncate(!resume)
            .open(&part)
            .map_err(|e| e.to_string())?;
        let mut total = if resume { offset } else { 0 };
        let mut progress = 0;
        while let Ok(Some(chunk)) = r.chunk().await {
            if super::source(win).is_err() {
                drop(f);
                // Keep verified-length partial downloads for the next request.
                return Err("已取消".into());
            }
            total += chunk.len() as u64;
            if total > spec.size || f.write_all(&chunk).is_err() {
                break;
            }
            if total * 100 / spec.size > progress {
                progress = total * 100 / spec.size;
                let _ = win.emit("matting-progress", progress);
            }
        }
        drop(f);
        if total == spec.size && spec.valid(&part) {
            std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
            return Ok(());
        }
        if total >= spec.size {
            let _ = std::fs::remove_file(&part);
        }
    }
    Err("下载未完成，请检查网络后重试".into())
}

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
    #[cfg(not(feature = "inspyrenet-preview"))]
    if !spec.valid(&model) {
        return Err("invalid weights".into());
    }
    let env = ort::init().build()?;
    let builder = Session::builder(&env)?
        .with_intra_threads(6)?
        .with_memory_pattern(false)?;
    #[cfg(feature = "inspyrenet-preview")]
    let gpu = !std::env::args_os().any(|a| a == "--cpu");
    #[cfg(not(feature = "inspyrenet-preview"))]
    let gpu = false;
    let mut builder = if gpu {
        #[cfg(feature = "inspyrenet-preview")]
        {
            builder
                .with_parallel_execution(false)?
                .with_execution_providers([ort::ep::DirectML::default()
                    .build()
                    .error_on_failure()])?
        }
        #[cfg(not(feature = "inspyrenet-preview"))]
        {
            unreachable!()
        }
    } else {
        builder.with_execution_providers([ort::ep::CPU::default()
            .with_arena_allocator(false)
            .build()])?
    };
    #[cfg(not(feature = "inspyrenet-preview"))]
    let mut session = builder.commit_from_file(model)?;
    #[cfg(feature = "inspyrenet-preview")]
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
        let mask =
            alpha_bytes(data, cfg!(feature = "inspyrenet-preview")).ok_or("invalid alpha")?;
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
    if !cfg!(feature = "inspyrenet-preview") || !installed() {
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
pub fn infer(win: &tauri::WebviewWindow, img: &RgbaImage, retry: bool) -> Result<Vec<u8>, String> {
    let mut slot = SLOT.lock().map_err(|_| "请重试")?;
    super::source(win)?;

    let mut cpu = !cfg!(feature = "inspyrenet-preview");
    let prediction = loop {
        if slot.is_none() {
            *slot = Some(start(cpu, false).map_err(|_| "无法启动智能抠图")?)
        }
        let worker = slot.as_mut().unwrap();
        let child = worker.child.clone();
        let label = win.label().to_owned();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let since = Instant::now();
            while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                rx.recv_timeout(Duration::from_millis(150))
            {
                if since.elapsed() > Duration::from_secs(30)
                    || !super::SOURCES.read().contains_key(&label)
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
                super::source(win)?;
                cpu = true;
                continue;
            }
            return Err("智能抠图未完成，请重试或改用颜色".into());
        }
        // Keep the longer grace period for batches, not isolated captures.
        let idle = if !cfg!(feature = "inspyrenet-preview") {
            30
        } else if worker.used {
            600
        } else {
            180
        };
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
