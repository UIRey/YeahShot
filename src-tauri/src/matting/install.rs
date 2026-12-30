use super::MODEL;
use parking_lot::Mutex;
use serde::Serialize;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    time::{Duration, Instant},
};
use tauri::Emitter;
use tokio_util::sync::CancellationToken;

// Raw DEFLATE entry resources/models/inspyrenet-768.onnx in the immutable
// v2.13.1 portable ZIP. Never extract or execute other entries.
const START: u64 = 23_831_802;
const LEN: u64 = 338_720_990;
const ZIP: u64 = 387_428_056;
const URL: &str =
    "https://github.com/UIRey/YeahShot/releases/download/v2.13.1/YeahShot_2.13.1_x64-portable.zip";
const USER_AGENT: &str = "YeahShot-Model-Downloader/1.0";
const MODELSCOPE_URL: &str =
    "https://www.modelscope.cn/api/v1/models/ReyneX/YeahShot-InSPyReNet-768/repo?Revision=master&FilePath=inspyrenet-768.onnx";
const HUGGINGFACE_URL: &str =
    "https://huggingface.co/ReyneX/YeahShot-Models/resolve/main/inspyrenet-768.onnx";
const GITHUB_ONNX_URL: &str =
    "https://github.com/UIRey/YeahShot/releases/download/v2.13.1/inspyrenet-768.onnx";

static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static ACTIVE_CANCEL: Mutex<Option<(String, CancellationToken)>> = Mutex::new(None);

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MattingProgress {
    pub percent: u8,
    pub downloaded: u64,
    pub total: u64,
    pub verifying: bool,
}

#[derive(Debug, Clone, Copy)]
struct SourceSpec<'a> {
    url: &'a str,
    packed: bool,
    use_proxy: bool,
    retries: usize,
}

struct ActiveCancelGuard;
impl Drop for ActiveCancelGuard {
    fn drop(&mut self) {
        *ACTIVE_CANCEL.lock() = None;
    }
}

pub fn cancel_for(key: &str) {
    if let Some((active, token)) = ACTIVE_CANCEL.lock().as_ref() {
        if active == key {
            token.cancel();
        }
    }
}

pub fn cancel_prefix(label: &str) {
    let prefix = format!("{label}:");
    if let Some((active, token)) = ACTIVE_CANCEL.lock().as_ref() {
        if active == label || active.starts_with(&prefix) {
            token.cancel();
        }
    }
}

fn commit(input: &Path, packed: bool, dest: &Path) -> Result<(), String> {
    let file = fs::File::open(input).map_err(|_| "无法打开模型文件")?;
    let size = file.metadata().map_err(|_| "无法读取模型文件")?.len();
    if size != if packed { LEN } else { MODEL.size } {
        return Err("请选择 InSPyReNet-768 模型文件".into());
    }
    let mut reader: Box<dyn Read> = if packed {
        Box::new(flate2::read::DeflateDecoder::new(std::io::BufReader::new(
            file,
        )))
    } else {
        Box::new(file)
    };
    let temp = dest.with_extension("onnx.staging");
    let result = (|| {
        let mut out = fs::File::create(&temp).map_err(|_| "无法写入模型目录")?;
        std::io::copy(&mut reader.by_ref().take(MODEL.size + 1), &mut out)
            .map_err(|_| "模型解压或写入失败")?;
        out.sync_all().map_err(|_| "请检查磁盘剩余空间")?;
        drop(out);
        if !MODEL.valid(&temp) {
            return Err("模型校验失败，请重新下载".to_string());
        }
        fs::rename(&temp, dest).map_err(|_| "无法保存模型文件".to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn build_client(proxy: Option<(&str, &str)>) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(30));
    match proxy {
        Some((eff_proxy, no_proxy)) if !eff_proxy.is_empty() => {
            let mut p = reqwest::Proxy::all(eff_proxy).map_err(|_| "代理配置无效")?;
            if !no_proxy.is_empty() {
                p = p.no_proxy(reqwest::NoProxy::from_string(no_proxy));
            }
            builder = builder.proxy(p);
        }
        _ => {
            builder = builder.no_proxy();
        }
    }
    builder.build().map_err(|_| "网络不可用".into())
}

pub async fn install(
    win: &tauri::WebviewWindow,
    session: Option<&str>,
    path: Option<String>,
    proxy_url: &str,
) -> Result<(), String> {
    let _guard = LOCK.try_lock().map_err(|_| "正在安装模型")?;
    let dir = crate::ocr::downloaded_models_dir();
    fs::create_dir_all(&dir).map_err(|_| "无法创建模型目录")?;
    let dest = dir.join(MODEL.file);
    if let Some(path) = path {
        let _ = win.emit(
            "matting-progress",
            MattingProgress {
                percent: 99,
                downloaded: MODEL.size,
                total: MODEL.size,
                verifying: true,
            },
        );
        return tauri::async_runtime::spawn_blocking(move || {
            commit(Path::new(&path), false, &dest)
        })
        .await
        .map_err(|_| "导入中断")?;
    }

    let key = session.map_or_else(
        || win.label().to_owned(),
        |id| format!("{}:{id}", win.label()),
    );
    let cancel = CancellationToken::new();
    *ACTIVE_CANCEL.lock() = Some((key, cancel.clone()));
    let _cancel_guard = ActiveCancelGuard;

    let direct_client = build_client(None)?;
    let (eff_proxy, no_proxy) = crate::translate::resolve_effective_proxy(proxy_url);
    let proxy_client = if eff_proxy.is_empty() {
        None
    } else {
        build_client(Some((&eff_proxy, &no_proxy))).ok()
    };

    download(
        &direct_client,
        proxy_client.as_ref(),
        &dest,
        sources_for(proxy_client.is_some()),
        &cancel,
        |progress| {
            super::super::source(win, session)?;
            if let Some(p) = progress {
                let _ = win.emit("matting-progress", p);
            }
            Ok(())
        },
    )
    .await
}

fn sources_for(has_proxy: bool) -> Vec<SourceSpec<'static>> {
    let mut sources = vec![SourceSpec {
        url: MODELSCOPE_URL,
        packed: false,
        use_proxy: false,
        retries: 3,
    }];
    if has_proxy {
        sources.push(SourceSpec {
            url: MODELSCOPE_URL,
            packed: false,
            use_proxy: true,
            retries: 1,
        });
    }
    // A configured but unavailable proxy must not disable direct overseas mirrors.
    for use_proxy in [true, false] {
        if use_proxy && !has_proxy {
            continue;
        }
        for url in [HUGGINGFACE_URL, GITHUB_ONNX_URL] {
            sources.push(SourceSpec {
                url,
                packed: false,
                use_proxy,
                retries: 2,
            });
        }
    }
    sources.push(SourceSpec {
        url: URL,
        packed: true,
        use_proxy: has_proxy,
        retries: 1,
    });
    sources
}

async fn download<'a>(
    direct_client: &reqwest::Client,
    proxy_client: Option<&reqwest::Client>,
    dest: &Path,
    sources: impl IntoIterator<Item = SourceSpec<'a>>,
    cancel: &CancellationToken,
    mut update: impl FnMut(Option<MattingProgress>) -> Result<(), String>,
) -> Result<(), String> {
    let mut last_percent = None;
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    for spec in sources {
        let client = if spec.use_proxy {
            proxy_client.unwrap_or(direct_client)
        } else {
            direct_client
        };
        let part = dest.with_extension(if spec.packed {
            "deflate.part"
        } else {
            "onnx.part"
        });
        let (base, len, total) = if spec.packed {
            (START, LEN, ZIP)
        } else {
            (0, MODEL.size, MODEL.size)
        };

        for attempt in 0..spec.retries.max(1) {
            if cancel.is_cancelled() {
                return Err("已取消下载".into());
            }
            update(None)?;
            if attempt > 0 {
                let delay = Duration::from_secs((attempt as u64).min(3));
                tokio::select! {
                    _ = cancel.cancelled() => return Err("已取消下载".into()),
                    _ = tokio::time::sleep(delay) => {}
                }
            }

            let mut offset = part.metadata().map_or(0, |m| m.len());
            if offset > len {
                fs::remove_file(&part).map_err(|_| "无法清理下载文件")?;
                offset = 0;
            }
            if offset > 0 && offset < len {
                let percent = ((offset * 98) / len).min(98) as u8;
                last_percent = Some(percent);
                last_emit = Instant::now();
                update(Some(MattingProgress {
                    percent,
                    downloaded: offset,
                    total: len,
                    verifying: false,
                }))?;
            }

            let start_offset = offset;
            if offset < len {
                let end = base + len - 1;
                let start = base + offset;
                let send_res = tokio::select! {
                    _ = cancel.cancelled() => return Err("已取消下载".into()),
                    r = client
                        .get(spec.url)
                        .header(reqwest::header::RANGE, format!("bytes={start}-{end}"))
                        .send() => r,
                };
                let Ok(mut r) = send_res else {
                    // Connection failures without any bytes should not block the next route.
                    break;
                };
                let status = r.status();
                if status.is_client_error()
                    && status != reqwest::StatusCode::REQUEST_TIMEOUT
                    && status != reqwest::StatusCode::TOO_MANY_REQUESTS
                {
                    // Hard 4xx (e.g. 403/404): switch mirror immediately instead of retrying.
                    break;
                }
                if r.headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.to_ascii_lowercase().starts_with("text/html"))
                {
                    break;
                }
                if !spec.packed
                    && status == reqwest::StatusCode::OK
                    && !r.headers().contains_key(reqwest::header::CONTENT_RANGE)
                {
                    offset = 0;
                } else if status != reqwest::StatusCode::PARTIAL_CONTENT
                    || r.headers()
                        .get(reqwest::header::CONTENT_RANGE)
                        .and_then(|v| v.to_str().ok())
                        != Some(format!("bytes {start}-{end}/{total}").as_str())
                {
                    continue;
                }
                if r.content_length().is_some_and(|n| n != len - offset) {
                    continue;
                }

                let mut file = fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(offset == 0)
                    .append(offset != 0)
                    .open(&part)
                    .map_err(|_| "无法保存下载文件")?;

                loop {
                    let next = tokio::select! {
                        _ = cancel.cancelled() => return Err("已取消下载".into()),
                        chunk = r.chunk() => chunk,
                    };
                    let Ok(Some(chunk)) = next else {
                        break;
                    };
                    update(None)?;
                    if chunk.len() as u64 > len - offset {
                        break;
                    }
                    file.write_all(&chunk).map_err(|_| "请检查磁盘剩余空间")?;
                    offset += chunk.len() as u64;
                    let percent = ((offset * 98) / len).min(98) as u8;
                    if last_percent != Some(percent)
                        || last_emit.elapsed() >= Duration::from_millis(250)
                    {
                        last_percent = Some(percent);
                        last_emit = Instant::now();
                        update(Some(MattingProgress {
                            percent,
                            downloaded: offset,
                            total: len,
                            verifying: false,
                        }))?;
                    }
                }
                file.flush().map_err(|_| "无法写入模型，请检查磁盘空间")?;
            }

            if offset == len {
                update(Some(MattingProgress {
                    percent: 99,
                    downloaded: len,
                    total: len,
                    verifying: true,
                }))?;
                let src = part.clone();
                let dst = dest.to_owned();
                let packed = spec.packed;
                let result = tauri::async_runtime::spawn_blocking(move || {
                    if packed {
                        return commit(&src, true, &dst).map(|_| true);
                    }
                    if !MODEL.valid(&src) {
                        fs::remove_file(&src).map_err(|_| "无法清理损坏的下载文件")?;
                        return Ok(false);
                    }
                    fs::rename(&src, &dst)
                        .map_err(|_| "无法保存模型，请检查目录权限".to_string())?;
                    Ok(true)
                })
                .await
                .map_err(|_| "安装中断")?;
                if spec.packed && result.is_err() {
                    let _ = fs::remove_file(&part);
                }
                if result? {
                    let _ = fs::remove_file(dest.with_extension("onnx.part"));
                    let _ = fs::remove_file(dest.with_extension("deflate.part"));
                    return Ok(());
                }
                // A stale partial file must not cost us the only reachable mirror.
                update(Some(MattingProgress {
                    percent: 0,
                    downloaded: 0,
                    total: len,
                    verifying: false,
                }))?;
                if start_offset > 0 {
                    continue;
                }
                break;
            }

            // If we didn't make any progress on a secondary mirror, move on quickly
            // rather than burning extra retries on a blocked overseas host.
            if offset == start_offset && spec.url != MODELSCOPE_URL {
                break;
            }
        }
    }
    Err("下载未完成，请重试或导入本地模型".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::net::TcpListener;

    #[test]
    fn stale_proxy_leaves_direct_overseas_routes() {
        for proxy in [false, true] {
            let routes = sources_for(proxy);
            for url in [MODELSCOPE_URL, HUGGINGFACE_URL, GITHUB_ONNX_URL] {
                assert!(routes.iter().any(|s| s.url == url && !s.use_proxy));
                assert_eq!(routes.iter().any(|s| s.url == url && s.use_proxy), proxy);
            }
        }
    }

    #[test]
    #[ignore = "downloads a full model to a new test directory"]
    fn live_model_download() {
        let dir = std::path::PathBuf::from(std::env::var_os("YS_MODEL_TEST_DIR").unwrap());
        fs::create_dir(&dir).unwrap();
        let dest = dir.join(MODEL.file);
        let url = match std::env::var("YS_MODEL_TEST_SOURCE").as_deref() {
            Ok("hf") => HUGGINGFACE_URL,
            Ok("gh") => GITHUB_ONNX_URL,
            Ok("ms") => MODELSCOPE_URL,
            _ => panic!("choose ms, hf or gh"),
        };
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let proxy = std::env::var("YS_MODEL_TEST_PROXY").unwrap_or_default();
                let client = build_client(Some((&proxy, ""))).unwrap();
                let spec = SourceSpec {
                    url,
                    packed: false,
                    use_proxy: false,
                    retries: 2,
                };
                let mut last = 0;
                download(
                    &client,
                    None,
                    &dest,
                    [spec],
                    &CancellationToken::new(),
                    |p| {
                        if let Some(p) = p {
                            if p.percent >= last + 10 || p.verifying {
                                last = p.percent;
                                eprintln!("{} {}", p.percent, p.downloaded);
                            }
                        }
                        Ok(())
                    },
                )
                .await
                .unwrap();
                assert!(MODEL.valid(&dest));
            });
    }

    #[test]
    fn interrupted_download_resumes_on_next_mirror() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model", server.local_addr().unwrap());
        let dir = std::env::temp_dir().join(format!("ys-resume-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dest = dir.join(MODEL.file);
        let part = dest.with_extension("onnx.part");
        fs::write(&part, b"abc").unwrap();
        fs::write(&dest, b"old").unwrap();
        let worker = std::thread::spawn(move || {
            for (offset, body) in [(3, "def"), (6, "ghi")] {
                let (mut socket, _) = server.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = String::new();
                let mut reader = std::io::BufReader::new(&socket);
                while !request.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut request).unwrap() > 0);
                }
                let lower = request.to_lowercase();
                assert!(lower.contains("user-agent: yeahshot-model-downloader/1.0"));
                let end = MODEL.size - 1;
                assert!(lower.contains(&format!("range: bytes={offset}-{end}")));
                write!(socket,"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {offset}-{end}/{}\r\nConnection: close\r\n\r\n{body}",MODEL.size).unwrap();
            }
        });
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let client = build_client(None).unwrap();
                let cancel = CancellationToken::new();
                let sources = [SourceSpec {
                    url: url.as_str(),
                    packed: false,
                    use_proxy: false,
                    retries: 2,
                }];
                assert!(download(&client, None, &dest, sources, &cancel, |_| Ok(()))
                    .await
                    .is_err());
            });
        worker.join().unwrap();
        assert_eq!(fs::read(&part).unwrap(), b"abcdefghi");
        assert_eq!(fs::read(&dest).unwrap(), b"old");
        fs::remove_file(part).unwrap();
        fs::remove_file(dest).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn cancel_aborts_stalled_download_immediately() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/stalled", server.local_addr().unwrap());
        let dir = std::env::temp_dir().join(format!("ys-cancel-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dest = dir.join(MODEL.file);
        let worker = std::thread::spawn(move || {
            if let Ok((_socket, _)) = server.accept() {
                std::thread::sleep(Duration::from_secs(3));
            }
        });
        let started = Instant::now();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let client = build_client(None).unwrap();
                let cancel = CancellationToken::new();
                let c2 = cancel.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    c2.cancel();
                });
                let sources = [SourceSpec {
                    url: url.as_str(),
                    packed: false,
                    use_proxy: false,
                    retries: 2,
                }];
                let err = download(&client, None, &dest, sources, &cancel, |_| Ok(()))
                    .await
                    .unwrap_err();
                assert!(err.contains("已取消"), "unexpected err: {err}");
            });
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancel took too long: {:?}",
            started.elapsed()
        );
        let _ = worker.join();
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_import_preserves_current_model() {
        let dir = std::env::temp_dir().join(format!("ys-matting-invalid-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dest = dir.join(MODEL.file);
        let src = dir.join("bad.onnx");
        fs::write(&dest, b"original").unwrap();
        fs::write(&src, b"wrong model").unwrap();
        assert!(commit(&src, false, &dest).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"original");
        fs::remove_file(src).unwrap();
        fs::remove_file(dest).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    #[ignore = "needs v2.13.1 portable zip and local model"]
    fn verify_inspyrenet_package() {
        use std::io::{Seek, SeekFrom};
        let dir = std::env::temp_dir().join(format!("ys-model-verify-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dest = dir.join(MODEL.file);
        let src = dir.join("model.deflate");
        let mut zip =
            fs::File::open("../release/v2.13.1/YeahShot_2.13.1_x64-portable.zip").unwrap();
        assert_eq!(zip.metadata().unwrap().len(), ZIP);
        zip.seek(SeekFrom::Start(START)).unwrap();
        std::io::copy(&mut zip.take(LEN), &mut fs::File::create(&src).unwrap()).unwrap();
        commit(&src, true, &dest).unwrap();
        commit(
            Path::new("target/matting-dist/inspyrenet-768.onnx"),
            false,
            &dest,
        )
        .unwrap();
        assert!(MODEL.valid(&dest));
        fs::remove_file(src).unwrap();
        fs::remove_file(dest).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
