//! Detach old board hard links without holding the layout lock during file copies.
use super::{BoardLayoutFile, BoardStore};
use parking_lot::Mutex;
use std::{fs, io, path::Path};

#[cfg(windows)]
fn identity(file: &fs::File) -> io::Result<(u64, u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The borrowed File keeps this handle alive for the duration of the call.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(io::Error::other)?;
    Ok((
        info.dwVolumeSerialNumber.into(),
        ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        info.nNumberOfLinks.into(),
    ))
}

#[cfg(unix)]
fn identity(file: &fs::File) -> io::Result<(u64, u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata()?;
    Ok((m.dev(), m.ino(), m.nlink()))
}

fn detach(path: &Path, commit: &Mutex<()>) -> io::Result<bool> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if !fs::symlink_metadata(path)?.is_file() {
        return Ok(false);
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        // Permit readers and deletion, but do not race an in-place writer.
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1 | 4);
    }
    let mut source = options.open(path)?;
    let initial = identity(&source)?;
    if initial.2 < 2 {
        return Ok(false);
    }
    let meta = source.metadata()?;
    let temp = path.with_file_name(format!(
        ".detach-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut output = fs::File::create_new(&temp)?;
    let result = (|| {
        let copied = io::copy(&mut source, &mut output)?;
        output.sync_all()?;
        drop(output);
        // A card may have been removed while its bytes were being copied.
        let _guard = commit.lock();
        let current = options.open(path)?;
        if identity(&current)? != initial
            || copied != meta.len()
            || current.metadata()?.modified()? != meta.modified()?
        {
            return Err(io::Error::other("画板素材已变化"));
        }
        fs::rename(&temp, path)?;
        Ok(true)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub(super) fn schedule(store: &BoardStore, layout: &BoardLayoutFile) {
    let paths: Vec<_> = layout
        .all_assets()
        .filter(|item| item.kind != "text" && BoardStore::is_safe_id(&item.id))
        .map(|item| {
            if item.kind == "gif" {
                store.gif_path(&item.id)
            } else {
                store.img_path(&item.id)
            }
        })
        .collect();
    if paths.is_empty() {
        return;
    }
    let commit = store.asset_commit.clone();
    let worker = std::thread::Builder::new()
        .name("board-detach".into())
        .spawn(move || {
            for path in paths {
                if let Err(err) = detach(&path, &commit) {
                    if err.kind() != io::ErrorKind::NotFound {
                        crate::diagnostics::append_log(
                            "WARN",
                            &format!("画板素材独立保存失败，下次启动重试：{err}"),
                        );
                    }
                }
            }
        });
    if worker.is_err() {
        crate::diagnostics::append_log("WARN", "未能启动画板素材迁移");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detach_only_shared_assets_and_retry_on_failure() {
        let dir = std::env::temp_dir().join(format!(
            "ys-detach-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ));
        fs::create_dir(&dir).unwrap();
        let original = dir.join("outside.png");
        let board = dir.join("img_bd-1.png");
        let lock = Mutex::new(());
        fs::write(&original, b"original").unwrap();
        fs::hard_link(&original, &board).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let held = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&board)
                .unwrap();
            assert!(detach(&board, &lock).is_err());
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
            assert_eq!(fs::read(&board).unwrap(), b"original");
            drop(held);
        }
        assert!(detach(&board, &lock).unwrap());
        assert!(!detach(&board, &lock).unwrap());
        fs::write(&original, b"edited").unwrap();
        assert_eq!(fs::read(&board).unwrap(), b"original");
        fs::hard_link(&original, dir.join("img_bd-2.png")).unwrap();
        crate::commands::write_export_bytes(dir.join("img_bd-2.png"), false, b"new").unwrap();
        assert_eq!(fs::read(&original).unwrap(), b"edited");
        fs::remove_dir_all(dir).unwrap();
    }
}
