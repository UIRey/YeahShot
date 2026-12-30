use crate::storage;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const MODELSCOPE_BASE_URL: &str =
    "https://www.modelscope.cn/api/v1/models/greatv/oar-ocr/repo?Revision=master&FilePath=";

/// Offline OCR accuracy/resource tiers.
/// `Fast` (bundled PP-OCRv4 Mobile) is always shipped with YeahShot and acts as the ultimate fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OcrTier {
    #[default]
    Fast,
    Balanced,
    Ultra,
}

impl OcrTier {
    pub const ALL: [OcrTier; 3] = [OcrTier::Fast, OcrTier::Balanced, OcrTier::Ultra];

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "balanced" | "small" | "v6_small" => Self::Balanced,
            "ultra" | "medium" | "v6_medium" | "flagship" => Self::Ultra,
            _ => Self::Fast,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Balanced => "balanced",
            Self::Ultra => "ultra",
        }
    }

    pub fn to_wire(self) -> u8 {
        match self {
            Self::Fast => 0,
            Self::Balanced => 1,
            Self::Ultra => 2,
        }
    }

    pub fn from_wire(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Fast),
            1 => Some(Self::Balanced),
            2 => Some(Self::Ultra),
            _ => None,
        }
    }

    pub fn engine_label(self) -> &'static str {
        match self {
            Self::Fast => "PP-OCRv4 Mobile (轻量极速)",
            Self::Balanced => "PP-OCRv6 Small (均衡高精)",
            Self::Ultra => "PP-OCRv6 Medium (旗舰天花板)",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Fast => "轻量极速 · PP-OCRv4",
            Self::Balanced => "均衡高精 · PP-OCRv6 Small",
            Self::Ultra => "旗舰天花板 · PP-OCRv6 Medium",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::Fast => "安装包内置 · 6,623 字词表 · 极速启动并作为离线兜底",
            Self::Balanced => "18,708 字大词表 · 暗色小字/生僻字/标点/中英混排全面跃升（推荐）",
            Self::Ultra => "18,708 字大词表 · 最高精度检测与识别，适合模糊小字与密集文档",
        }
    }

    pub fn memory_hint(self) -> &'static str {
        match self {
            Self::Fast => "约 150 MB（闲置自动归 0）",
            Self::Balanced => "约 260 MB（闲置自动归 0）",
            Self::Ultra => "约 520 MB（闲置自动归 0）",
        }
    }

    pub fn is_bundled(self) -> bool {
        matches!(self, Self::Fast) || bundled_tier_dir(self).is_some()
    }

    pub fn downloadable_files(self) -> &'static [ModelFileSpec] {
        match self {
            Self::Fast => &[],
            Self::Balanced => &BALANCED_FILES,
            Self::Ultra => &ULTRA_FILES,
        }
    }

    pub fn total_bytes(self) -> u64 {
        match self {
            Self::Fast => 4_745_517 + 10_857_958 + 26_249,
            Self::Balanced => BALANCED_FILES.iter().map(|f| f.size).sum(),
            Self::Ultra => ULTRA_FILES.iter().map(|f| f.size).sum(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ModelFileSpec {
    pub name: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

// Official hashes & exact sizes from `oar-ocr-core 0.11.2` ModelScope registry (`greatv/oar-ocr`).
const PPOCRV6_DICT: ModelFileSpec = ModelFileSpec {
    name: "ppocrv6_dict.txt",
    sha256: "b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d",
    size: 74_947,
};

const BALANCED_FILES: [ModelFileSpec; 3] = [
    ModelFileSpec {
        name: "pp-ocrv6_small_det.onnx",
        sha256: "d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e",
        size: 9_880_512,
    },
    ModelFileSpec {
        name: "pp-ocrv6_small_rec.onnx",
        sha256: "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634",
        size: 21_159_378,
    },
    PPOCRV6_DICT,
];

const ULTRA_FILES: [ModelFileSpec; 3] = [
    ModelFileSpec {
        name: "pp-ocrv6_medium_det.onnx",
        sha256: "eb13b44b25bb36f89528b68720af8a61d9cf381176107f465db1757b65d086e1",
        size: 62_032_837,
    },
    ModelFileSpec {
        name: "pp-ocrv6_medium_rec.onnx",
        sha256: "9c09abf0957f7968c7586464b7397b84ad2387a0497a351af40e9acc71b673ba",
        size: 76_554_979,
    },
    PPOCRV6_DICT,
];

#[derive(Debug, Clone)]
pub struct ResolvedModelPaths {
    pub det: PathBuf,
    pub rec: PathBuf,
    pub dict: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrTierStatusDto {
    pub tier: String,
    pub title: String,
    pub summary: String,
    pub memory_hint: String,
    pub bundled: bool,
    pub installed: bool,
    pub active: bool,
    pub total_bytes: u64,
    pub disk_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrModelDownloadProgress {
    pub tier: String,
    pub file_name: String,
    pub file_index: usize,
    pub file_count: usize,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: u8,
    pub phase: String, // "downloading" | "verifying" | "done" | "cancelled" | "error"
    pub message: Option<String>,
}

pub fn downloaded_models_dir() -> PathBuf {
    storage::app_data_root().join("models")
}

pub fn locate_bundled_model_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            candidates.push(exe_dir.join("resources").join("models"));
            candidates.push(exe_dir.join("models"));
        }
    }

    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("models"),
    );
    candidates.push(PathBuf::from("src-tauri").join("resources").join("models"));
    candidates.push(PathBuf::from("resources").join("models"));

    for dir in candidates {
        if dir.join("ch_PP-OCRv4_det_infer.onnx").is_file()
            && dir.join("ch_PP-OCRv4_rec_infer.onnx").is_file()
            && dir.join("ppocr_keys_v1.txt").is_file()
        {
            return Some(dir);
        }
    }
    None
}

fn sidecar_path(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    Some(path.with_file_name(format!(".{name}.sha256")))
}

fn verify_file_fast(path: &Path, spec: &ModelFileSpec) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() != spec.size {
        return false;
    }
    if let Some(sidecar) = sidecar_path(path) {
        if let Ok(text) = fs::read_to_string(&sidecar) {
            if text.trim().eq_ignore_ascii_case(spec.sha256) {
                return true;
            }
        }
    }
    if let Ok(hash) = sha256_file(path) {
        if hash.eq_ignore_ascii_case(spec.sha256) {
            if let Some(sidecar) = sidecar_path(path) {
                let _ = fs::write(&sidecar, spec.sha256);
            }
            return true;
        }
    }
    false
}

// Offline installers ship the optional tiers next to the executable. Never
// write verification sidecars in the installation directory.
fn bundled_tier_dir(tier: OcrTier) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};
    use std::sync::OnceLock;
    static SMALL: OnceLock<Option<PathBuf>> = OnceLock::new();
    static MEDIUM: OnceLock<Option<PathBuf>> = OnceLock::new();
    let slot = match tier {
        OcrTier::Fast => return None,
        OcrTier::Balanced => &SMALL,
        OcrTier::Ultra => &MEDIUM,
    };
    slot.get_or_init(|| {
        let dir = std::env::current_exe().ok()?.parent()?.join("resources/models");
        for spec in tier.downloadable_files() {
            let mut file = File::open(dir.join(spec.name)).ok()?;
            if file.metadata().ok()?.len() != spec.size {
                return None;
            }
            let mut hash = Sha256::new();
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = file.read(&mut buf).ok()?;
                if n == 0 { break; }
                hash.update(&buf[..n]);
            }
            let actual: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if actual != spec.sha256 { return None; }
        }
        Some(dir)
    }).clone()
}

pub fn resolve_tier_paths(tier: OcrTier) -> Result<ResolvedModelPaths, String> {
    match tier {
        OcrTier::Fast => {
            let dir = locate_bundled_model_dir().ok_or_else(|| {
                "未找到内置离线 OCR 模型（请确认程序目录下存在 resources\\models\\ 三个模型文件；绿色便携版请完整解压整个压缩包后再运行）"
                    .to_string()
            })?;
            Ok(ResolvedModelPaths {
                det: dir.join("ch_PP-OCRv4_det_infer.onnx"),
                rec: dir.join("ch_PP-OCRv4_rec_infer.onnx"),
                dict: dir.join("ppocr_keys_v1.txt"),
            })
        }
        OcrTier::Balanced | OcrTier::Ultra => {
            let specs = tier.downloadable_files();
            if let Some(dir) = bundled_tier_dir(tier) {
                return Ok(ResolvedModelPaths {
                    det: dir.join(specs[0].name),
                    rec: dir.join(specs[1].name),
                    dict: dir.join(specs[2].name),
                });
            }
            let dir = downloaded_models_dir();
            for spec in specs {
                let p = dir.join(spec.name);
                if !verify_file_fast(&p, spec) {
                    return Err(format!(
                        "{} 模型尚未下载或校验未通过（缺少 {}）",
                        tier.title(),
                        spec.name
                    ));
                }
            }
            Ok(ResolvedModelPaths {
                det: dir.join(specs[0].name),
                rec: dir.join(specs[1].name),
                dict: dir.join(specs[2].name),
            })
        }
    }
}

pub fn is_tier_installed(tier: OcrTier) -> bool {
    resolve_tier_paths(tier).is_ok()
}

fn tier_disk_bytes(tier: OcrTier) -> u64 {
    match tier {
        OcrTier::Fast => locate_bundled_model_dir()
            .map(|dir| {
                [
                    "ch_PP-OCRv4_det_infer.onnx",
                    "ch_PP-OCRv4_rec_infer.onnx",
                    "ppocr_keys_v1.txt",
                ]
                .iter()
                .filter_map(|f| fs::metadata(dir.join(f)).ok().map(|m| m.len()))
                .sum()
            })
            .unwrap_or(0),
        OcrTier::Balanced | OcrTier::Ultra => {
            let dir = bundled_tier_dir(tier).unwrap_or_else(downloaded_models_dir);
            tier.downloadable_files()
                .iter()
                .filter_map(|spec| fs::metadata(dir.join(spec.name)).ok().map(|m| m.len()))
                .sum()
        }
    }
}

pub fn list_tier_statuses(active_tier: OcrTier) -> Vec<OcrTierStatusDto> {
    OcrTier::ALL
        .iter()
        .map(|&tier| OcrTierStatusDto {
            tier: tier.as_str().to_string(),
            title: tier.title().to_string(),
            summary: tier.summary().to_string(),
            memory_hint: tier.memory_hint().to_string(),
            bundled: tier.is_bundled(),
            installed: is_tier_installed(tier),
            active: tier == active_tier,
            total_bytes: tier.total_bytes(),
            disk_bytes: tier_disk_bytes(tier),
        })
        .collect()
}

pub fn delete_downloaded_tier(tier: OcrTier) -> Result<(), String> {
    if tier.is_bundled() {
        return Err("内置识别模型不可删除".into());
    }
    let dir = downloaded_models_dir();
    let specs = tier.downloadable_files();
    // Remove det & rec for this tier (indices 0 & 1)
    for spec in &specs[..2] {
        let p = dir.join(spec.name);
        let _ = fs::remove_file(&p);
        let _ = fs::remove_file(p.with_extension("onnx.part"));
        if let Some(sc) = sidecar_path(&p) {
            let _ = fs::remove_file(sc);
        }
    }
    // Remove shared v6 dict only if neither Balanced nor Ultra remains installed
    let other = match tier {
        OcrTier::Balanced => OcrTier::Ultra,
        OcrTier::Ultra => OcrTier::Balanced,
        OcrTier::Fast => OcrTier::Fast,
    };
    let other_det = dir.join(other.downloadable_files()[0].name);
    let other_rec = dir.join(other.downloadable_files()[1].name);
    if !other_det.is_file() && !other_rec.is_file() {
        let dict_p = dir.join(PPOCRV6_DICT.name);
        let _ = fs::remove_file(&dict_p);
        if let Some(sc) = sidecar_path(&dict_p) {
            let _ = fs::remove_file(sc);
        }
    }
    Ok(())
}

const OCR_SOURCES: [&str;4] = [
            "https://www.modelscope.cn/api/v1/models/ReyneX/YeahShot-PP-OCRv6/repo?Revision=master&FilePath=",
            "https://huggingface.co/ReyneX/YeahShot-Models/resolve/main/",
            "https://github.com/UIRey/YeahShot/releases/download/v2.13.1/",
            MODELSCOPE_BASE_URL,
        ];

pub async fn download_tier_models(
    tier: OcrTier,
    proxy_url: &str,
    cancel: CancellationToken,
    mut on_progress: impl FnMut(OcrModelDownloadProgress),
) -> Result<(), String> {
    if tier.is_bundled() {
        return Ok(());
    }

    let dir = downloaded_models_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建模型目录 {}：{e}", dir.display()))?;

    let specs = tier.downloadable_files();
    let total_bytes: u64 = specs.iter().map(|s| s.size).sum();

    let (eff_proxy, no_proxy) = crate::translate::resolve_effective_proxy(proxy_url);
    let mut client_builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .user_agent("YeahShot-OCR-Downloader/1.0");
    if !eff_proxy.is_empty() {
        let mut proxy =
            reqwest::Proxy::all(&eff_proxy).map_err(|e| format!("代理配置无效：{e}"))?;
        if !no_proxy.is_empty() {
            proxy = proxy.no_proxy(reqwest::NoProxy::from_string(&no_proxy));
        }
        client_builder = client_builder.proxy(proxy);
    }
    let client = client_builder
        .build()
        .map_err(|e| format!("初始化下载客户端失败：{e}"))?;

    let mut completed_before: u64 = 0;

    for (idx, spec) in specs.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err("已取消下载".into());
        }
        let target = dir.join(spec.name);
        if verify_file_fast(&target, spec) {
            completed_before += spec.size;
            on_progress(OcrModelDownloadProgress {
                tier: tier.as_str().to_string(),
                file_name: spec.name.to_string(),
                file_index: idx + 1,
                file_count: specs.len(),
                downloaded_bytes: completed_before,
                total_bytes,
                percent: ((completed_before * 100) / total_bytes.max(1)).min(100) as u8,
                phase: "downloading".into(),
                message: None,
            });
            continue;
        }

        let part_path = dir.join(format!("{}.part", spec.name));
        let _ = fs::remove_file(&part_path);

        let mut verified = false;
        'mirror: for base in OCR_SOURCES {
            let url = format!("{base}{}", spec.name);
            let resp = tokio::select! {
                _ = cancel.cancelled() => return Err("已取消下载".into()),
                r = client.get(&url).send() => match r {
                    Ok(response) => response,
                    Err(_) => continue,
                },
            };
            if resp.status() != reqwest::StatusCode::OK
                || resp.content_length().is_some_and(|n| n != spec.size)
            {
                continue;
            }

            let mut file = File::create(&part_path)
                .map_err(|e| format!("无法写入临时文件 {}：{e}", part_path.display()))?;
            let mut hasher = Sha256::new();
            let mut file_downloaded: u64 = 0;
            let mut last_emit = Instant::now() - Duration::from_secs(1);
            let mut stream = resp.bytes_stream();

            while let Some(chunk_res) = tokio::select! {
                _ = cancel.cancelled() => {
                    drop(file);
                    let _ = fs::remove_file(&part_path);
                    return Err("已取消下载".into());
                }
                next = stream.next() => next,
            } {
                let chunk = match chunk_res {
                    Ok(b) if b.len() as u64 <= spec.size - file_downloaded => b,
                    _ => {
                        drop(file);
                        let _ = fs::remove_file(&part_path);
                        continue 'mirror;
                    }
                };
                if let Err(e) = file.write_all(&chunk) {
                    drop(file);
                    let _ = fs::remove_file(&part_path);
                    return Err(format!("写入 {} 失败：{e}", spec.name));
                }
                hasher.update(&chunk);
                file_downloaded += chunk.len() as u64;

                if last_emit.elapsed() >= Duration::from_millis(120) {
                    last_emit = Instant::now();
                    let current_total = (completed_before + file_downloaded).min(total_bytes);
                    on_progress(OcrModelDownloadProgress {
                        tier: tier.as_str().to_string(),
                        file_name: spec.name.to_string(),
                        file_index: idx + 1,
                        file_count: specs.len(),
                        downloaded_bytes: current_total,
                        total_bytes,
                        percent: ((current_total * 100) / total_bytes.max(1)).min(99) as u8,
                        phase: "downloading".into(),
                        message: None,
                    });
                }
            }

            file.flush()
                .map_err(|e| format!("刷新文件 {} 失败：{e}", spec.name))?;
            drop(file);

            on_progress(OcrModelDownloadProgress {
                tier: tier.as_str().to_string(),
                file_name: spec.name.to_string(),
                file_index: idx + 1,
                file_count: specs.len(),
                downloaded_bytes: (completed_before + file_downloaded).min(total_bytes),
                total_bytes,
                percent: (((completed_before + file_downloaded) * 100) / total_bytes.max(1)).min(99)
                    as u8,
                phase: "verifying".into(),
                message: None,
            });

            let digest = hasher.finalize_hex();
            if file_downloaded != spec.size || !digest.eq_ignore_ascii_case(spec.sha256) {
                let _ = fs::remove_file(&part_path);
                continue;
            }
            verified = true;
            break;
        }
        if !verified {
            return Err(format!("无法下载完整的 {}，请检查网络后重试", spec.name));
        }

        if cancel.is_cancelled() {
            let _ = fs::remove_file(&part_path);
            return Err("已取消下载".into());
        }
        fs::rename(&part_path, &target).map_err(|e| format!("保存模型 {} 失败：{e}", spec.name))?;
        if let Some(sc) = sidecar_path(&target) {
            let _ = fs::write(sc, spec.sha256);
        }
        completed_before += spec.size;
    }

    on_progress(OcrModelDownloadProgress {
        tier: tier.as_str().to_string(),
        file_name: String::new(),
        file_index: specs.len(),
        file_count: specs.len(),
        downloaded_bytes: total_bytes,
        total_bytes,
        percent: 100,
        phase: "done".into(),
        message: None,
    });

    Ok(())
}

// ---------- Compact pure-Rust FIPS 180-4 SHA-256 (zero external dependencies) ----------

const K256: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K256[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            let take = need.min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: [u8; 64] = data[..64].try_into().unwrap();
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write;
            let _ = write!(&mut out, "{word:08x}");
        }
        out
    }
}

pub(crate) fn sha256_file(path: &Path) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        let h = Sha256::new();
        assert_eq!(
            h.finalize_hex(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let mut h2 = Sha256::new();
        h2.update(b"abc");
        assert_eq!(
            h2.finalize_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let mut h3 = Sha256::new();
        h3.update(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq");
        assert_eq!(
            h3.finalize_hex(),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn ocr_tier_wire_and_string_roundtrip() {
        for tier in OcrTier::ALL {
            assert_eq!(OcrTier::from_wire(tier.to_wire()), Some(tier));
            assert_eq!(OcrTier::from_str_lossy(tier.as_str()), tier);
        }
        assert_eq!(OcrTier::from_wire(99), None);
        assert_eq!(OcrTier::from_str_lossy("unknown"), OcrTier::Fast);
    }
}
