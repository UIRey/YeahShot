use super::MODEL;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    time::Duration,
};
use tauri::Emitter;

// Raw DEFLATE entry resources/models/inspyrenet-768.onnx in the immutable
// v2.13.1 portable ZIP. Never extract or execute other entries.
const START: u64 = 23_831_802;
const LEN: u64 = 338_720_990;
const ZIP: u64 = 387_428_056;
const URL: &str =
    "https://github.com/UIRey/YeahShot/releases/download/v2.13.1/YeahShot_2.13.1_x64-portable.zip";
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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

pub async fn install(
    win: &tauri::WebviewWindow,
    session: Option<&str>,
    path: Option<String>,
) -> Result<(), String> {
    let _guard = LOCK.try_lock().map_err(|_| "正在安装模型")?;
    let dir = crate::ocr::downloaded_models_dir();
    fs::create_dir_all(&dir).map_err(|_| "无法创建模型目录")?;
    let dest = dir.join(MODEL.file);
    if let Some(path) = path {
        return tauri::async_runtime::spawn_blocking(move || {
            commit(Path::new(&path), false, &dest)
        })
        .await
        .map_err(|_| "导入中断")?;
    }
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| "网络不可用")?;
    download(&client, &dest, SOURCES, |progress| {
        super::super::source(win, session)?;
        if let Some(percent) = progress {
            let _ = win.emit("matting-progress", percent);
        }
        Ok(())
    })
    .await
}

const SOURCES: [(&str,bool);4] = [
        ("https://www.modelscope.cn/api/v1/models/ReyneX/YeahShot-InSPyReNet-768/repo?Revision=master&FilePath=inspyrenet-768.onnx",false),
        ("https://huggingface.co/ReyneX/YeahShot-Models/resolve/main/inspyrenet-768.onnx",false),
        ("https://github.com/UIRey/YeahShot/releases/download/v2.13.1/inspyrenet-768.onnx",false),
        (URL,true),
    ];

async fn download<'a>(
    client: &reqwest::Client,
    dest: &Path,
    sources: impl IntoIterator<Item = (&'a str, bool)>,
    mut update: impl FnMut(Option<u64>) -> Result<(), String>,
) -> Result<(), String> {
    let mut last = None;
    for (url, packed) in sources {
        update(None)?;
        let part = dest.with_extension(if packed { "deflate.part" } else { "onnx.part" });
        let (base, len, total) = if packed {
            (START, LEN, ZIP)
        } else {
            (0, MODEL.size, MODEL.size)
        };
        let mut offset = part.metadata().map_or(0, |m| m.len());
        if offset > len {
            fs::remove_file(&part).map_err(|_| "无法清理下载文件")?;
            offset = 0;
        }
        if offset < len {
            let end = base + len - 1;
            let start = base + offset;
            let Ok(mut r) = client
                .get(url)
                .header(reqwest::header::RANGE, format!("bytes={start}-{end}"))
                .send()
                .await
            else {
                continue;
            };
            if !packed
                && r.status() == reqwest::StatusCode::OK
                && !r.headers().contains_key(reqwest::header::CONTENT_RANGE)
            {
                offset = 0;
            } else if r.status() != reqwest::StatusCode::PARTIAL_CONTENT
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

            while let Ok(Some(chunk)) = r.chunk().await {
                update(None)?;
                if chunk.len() as u64 > len - offset {
                    break;
                }
                file.write_all(&chunk).map_err(|_| "请检查磁盘剩余空间")?;
                offset += chunk.len() as u64;
                let progress = offset * 99 / len;
                if last != Some(progress) {
                    last = Some(progress);
                    update(Some(progress))?;
                }
            }
        }
        if offset == len {
            let src = part.clone();
            let dst = dest.to_owned();
            let result = tauri::async_runtime::spawn_blocking(move || {
                if packed {
                    return commit(&src, true, &dst);
                }
                if !MODEL.valid(&src) {
                    return Err("模型校验失败，请重新下载".into());
                }
                fs::rename(&src, &dst).map_err(|_| "无法保存模型文件".to_string())
            })
            .await
            .map_err(|_| "安装中断")?;
            let _ = fs::remove_file(&part);
            if result.is_ok() || packed {
                let _ = fs::remove_file(dest.with_extension("onnx.part"));
                let _ = fs::remove_file(dest.with_extension("deflate.part"));
                return result;
            }
        }
    }
    Err("下载未完成，请重试或导入本地模型".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_download_resumes_on_next_mirror() {
        use std::net::TcpListener;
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
                use std::io::BufRead;
                let mut reader = std::io::BufReader::new(&socket);
                while !request.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut request).unwrap() > 0);
                }
                let end = MODEL.size - 1;
                assert!(request
                    .to_lowercase()
                    .contains(&format!("range: bytes={offset}-{end}")));
                write!(socket,"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {offset}-{end}/{}\r\nConnection: close\r\n\r\n{body}",MODEL.size).unwrap();
            }
        });
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let client = reqwest::Client::builder()
                    .no_proxy()
                    .timeout(Duration::from_secs(5))
                    .build()
                    .unwrap();
                assert!(
                    download(&client, &dest, [(url.as_str(), false); 2], |_| Ok(()))
                        .await
                        .is_err()
                );
            });
        worker.join().unwrap();
        assert_eq!(fs::read(&part).unwrap(), b"abcdefghi");
        assert_eq!(fs::read(&dest).unwrap(), b"old");
        fs::remove_file(part).unwrap();
        fs::remove_file(dest).unwrap();
        fs::remove_dir(dir).unwrap();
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
