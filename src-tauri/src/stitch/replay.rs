use crate::stitch::{AcceptedFrame, StitchMode};
use chrono::Local;
use image::{ImageBuffer, Rgba};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordedFrameMeta {
    pub gx: i32,
    pub gy: i32,
    pub exclude_rect: Option<(usize, usize, usize, usize)>,
    pub is_stable: bool,
    pub file: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StitchRecordingManifest {
    pub format_version: u32,
    pub mode: StitchMode,
    pub region_w: u32,
    pub region_h: u32,
    pub created_at: String,
    pub frames: Vec<RecordedFrameMeta>,
}

pub struct LoadedRecording {
    pub mode: StitchMode,
    pub region_w: u32,
    pub region_h: u32,
    pub(crate) frames: Vec<AcceptedFrame>,
}

/// Persists a Pan2d / Scroll1d session's raw accepted frame sequence & coordinates to disk
/// (`manifest.json` + lossless `frame_NNN.png`) for deterministic offline A/B compositor replay.
pub(crate) fn save_recording(
    out_dir: &Path,
    mode: StitchMode,
    region_w: u32,
    region_h: u32,
    frames: &[AcceptedFrame],
) -> Result<PathBuf, String> {
    if frames.is_empty() {
        return Err("没有可录制的帧序列".to_string());
    }
    fs::create_dir_all(out_dir).map_err(|e| format!("创建回放录制目录失败: {e}"))?;

    let mut metas = Vec::with_capacity(frames.len());
    for (idx, f) in frames.iter().enumerate() {
        let filename = format!("frame_{idx:03}.png");
        let fpath = out_dir.join(&filename);
        let img = ImageBuffer::<Rgba<u8>, _>::from_raw(region_w, region_h, f.rgba.clone())
            .ok_or_else(|| format!("构造录制帧 {idx} 图像缓冲失败"))?;
        img.save(&fpath)
            .map_err(|e| format!("保存录制帧 {filename} 失败: {e}"))?;
        metas.push(RecordedFrameMeta {
            gx: f.gx,
            gy: f.gy,
            exclude_rect: f.exclude_rect,
            is_stable: f.is_stable,
            file: filename,
        });
    }

    let manifest = StitchRecordingManifest {
        format_version: 1,
        mode,
        region_w,
        region_h,
        created_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        frames: metas,
    };

    let json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("序列化回放清单失败: {e}"))?;
    fs::write(out_dir.join("manifest.json"), json)
        .map_err(|e| format!("写入 manifest.json 失败: {e}"))?;

    Ok(out_dir.to_path_buf())
}

/// Loads a previously recorded frame sequence back from disk for deterministic replay & comparison.
#[allow(dead_code)]
pub(crate) fn load_recording(rec_dir: &Path) -> Result<LoadedRecording, String> {
    let manifest_txt = fs::read_to_string(rec_dir.join("manifest.json"))
        .map_err(|e| format!("读取回放 manifest.json 失败: {e}"))?;
    let manifest: StitchRecordingManifest = serde_json::from_str(&manifest_txt)
        .map_err(|e| format!("解析 manifest.json 失败: {e}"))?;

    let mut frames = Vec::with_capacity(manifest.frames.len());
    for meta in &manifest.frames {
        let img = image::open(rec_dir.join(&meta.file))
            .map_err(|e| format!("读取回放帧 {} 失败: {e}", meta.file))?
            .to_rgba8();
        if img.width() != manifest.region_w || img.height() != manifest.region_h {
            return Err(format!(
                "回放帧 {} 尺寸不匹配: {}x{} != {}x{}",
                meta.file,
                img.width(),
                img.height(),
                manifest.region_w,
                manifest.region_h
            ));
        }
        frames.push(AcceptedFrame {
            gx: meta.gx,
            gy: meta.gy,
            rgba: img.into_raw(),
            exclude_rect: meta.exclude_rect,
            is_stable: meta.is_stable,
        });
    }

    Ok(LoadedRecording {
        mode: manifest.mode,
        region_w: manifest.region_w,
        region_h: manifest.region_h,
        frames,
    })
}
