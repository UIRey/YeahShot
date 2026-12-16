use image::RgbaImage;
use parking_lot::Mutex;
use serde::de::{Deserializer, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use std::io::{BufReader, BufWriter, Write};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
static LOCK: Mutex<()> = Mutex::new(());
#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub kind: String,
    pub text: String,
    pub pinned: bool,
    updated_at: u128,
    size: u64,
}
fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
pub fn root() -> PathBuf {
    crate::storage::app_data_root().join("clipboard")
}
fn classify(v: &str) -> &'static str {
    let t = v.trim();
    if t.starts_with("https://") || t.starts_with("http://") {
        "Link"
    } else if t
        .strip_prefix('#')
        .is_some_and(|x| matches!(x.len(), 3 | 6 | 8) && x.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        "Color"
    } else if [
        "fn ",
        "function ",
        "const ",
        "class ",
        "def ",
        "import ",
        "let ",
        "SELECT ",
        "<html",
    ]
    .iter()
    .any(|s| t.starts_with(s))
        || t.contains("=>")
    {
        "Code"
    } else {
        "Text"
    }
}
// Parse the JSON array one entry at a time. In particular, do not keep a
// second full index in memory for preview or single-entry copy requests.
struct Scan<F>(F);
impl<'de, F: FnMut(Entry)> Visitor<'de> for Scan<F> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("clipboard entries")
    }
    fn visit_seq<A: SeqAccess<'de>>(mut self, mut seq: A) -> Result<(), A::Error> {
        while let Some(entry) = seq.next_element::<Entry>()? {
            if entry.id.len() != 16 || !entry.id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(serde::de::Error::custom("invalid clipboard id"));
            }
            (self.0)(entry);
        }
        Ok(())
    }
}
fn scan(dir: &std::path::Path, visit: impl FnMut(Entry)) -> std::io::Result<bool> {
    let p = dir.join("index.json");
    if !p.try_exists()? {
        return Ok(true);
    }
    let mut reader =
        serde_json::Deserializer::from_reader(BufReader::with_capacity(65536, fs::File::open(&p)?));
    let result = (&mut reader)
        .deserialize_seq(Scan(visit))
        .and_then(|_| reader.end());
    drop(reader);
    if let Err(err) = result {
        if err.is_io() {
            return Err(err.into());
        }
        fs::rename(p, dir.join(format!("index-{}.bad", now())))?;
        return Ok(false);
    }
    Ok(true)
}
fn load(dir: &std::path::Path) -> std::io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    if !scan(dir, |e| entries.push(e))? {
        entries.clear()
    }
    Ok(entries)
}
#[derive(Serialize)]
pub struct Preview {
    pub id: String,
    kind: String,
    text: String,
    pinned: bool,
    truncated: bool,
}
fn previews(dir: &std::path::Path) -> Result<Vec<Preview>, String> {
    let mut rows = Vec::new();
    let valid = scan(dir, |e| {
        let text: String = e.text.chars().take(500).collect();
        rows.push(Preview {
            id: e.id,
            kind: e.kind,
            pinned: e.pinned,
            truncated: text.len() < e.text.len(),
            text,
        });
    })
    .map_err(|e| e.to_string())?;
    if !valid {
        rows.clear()
    }
    Ok(rows)
}
pub fn list() -> Result<Vec<Preview>, String> {
    let _lock = LOCK.lock();
    previews(&root())
}
pub fn find(id: &str) -> Result<Entry, String> {
    let _lock = LOCK.lock();
    let mut entry = None;
    let valid = scan(&root(), |e| {
        if e.id == id {
            entry = Some(e)
        }
    })
    .map_err(|e| e.to_string())?;
    entry.filter(|_| valid).ok_or_else(|| "记录不存在".into())
}
fn matches_in(dir: &std::path::Path, query: &str) -> Result<Vec<String>, String> {
    let needle = query.to_lowercase();
    let mut ids = Vec::new();
    let valid = scan(dir, |e| {
        if e.text.to_lowercase().contains(&needle) {
            ids.push(e.id)
        }
    })
    .map_err(|e| e.to_string())?;
    if !valid {
        ids.clear()
    }
    Ok(ids)
}
pub fn search(query: &str) -> Result<Vec<String>, String> {
    let _lock = LOCK.lock();
    matches_in(&root(), query)
}
fn prune(entries: &mut Vec<Entry>, count: u32, mb: u32) {
    let (mut n, mut bytes) = (0, 0u64);
    entries.retain(|e| {
        if e.pinned {
            return true;
        }
        n += 1;
        bytes = bytes.saturating_add(e.size);
        n <= count && bytes <= mb as u64 * 1048576
    })
}
fn transact(
    dir: PathBuf,
    f: impl FnOnce(&mut Vec<Entry>) -> Result<(), String>,
) -> Result<(), String> {
    let _lock = LOCK.lock();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut v = load(&dir).map_err(|e| e.to_string())?;
    let old: Vec<_> = v
        .iter()
        .filter(|x| x.kind == "Image")
        .map(|x| x.id.clone())
        .collect();
    f(&mut v)?;
    let tmp = dir.join("index.tmp");
    {
        let mut writer =
            BufWriter::with_capacity(65536, fs::File::create(&tmp).map_err(|e| e.to_string())?);
        serde_json::to_writer(&mut writer, &v).map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
    }
    fs::rename(tmp, dir.join("index.json")).map_err(|e| e.to_string())?;
    for id in old {
        if !v.iter().any(|x| x.id == id) {
            let _ = fs::remove_file(dir.join(format!("images/{id}.png")));
            let _ = fs::remove_file(dir.join(format!("thumbs/{id}.jpg")));
        }
    }
    Ok(())
}
pub fn change(action: &str, id: &str, count: u32, mb: u32) -> Result<(), String> {
    transact(root(), |v| {
        match action {
            "clear" => v.retain(|x| x.pinned),
            "delete" => v.retain(|x| x.id != id),
            "star" => {
                if let Some(x) = v.iter_mut().find(|x| x.id == id) {
                    x.pinned = !x.pinned
                }
            }
            _ => (),
        }
        prune(v, count, mb);
        Ok(())
    })
}
pub fn insert(text: String, img: Option<RgbaImage>, count: u32, mb: u32) -> Result<(), String> {
    insert_at(root(), text, img, count, mb)
}
fn insert_at(
    dir: PathBuf,
    text: String,
    img: Option<RgbaImage>,
    count: u32,
    mb: u32,
) -> Result<(), String> {
    let mut hash = DefaultHasher::new();
    text.hash(&mut hash);
    if let Some(ref i) = img {
        i.dimensions().hash(&mut hash);
        i.as_raw().hash(&mut hash)
    }
    let id = format!("{:016x}", hash.finish());
    transact(dir.clone(), |v| {
        let mut item = Entry {
            id: id.clone(),
            kind: classify(&text).into(),
            size: text.len() as u64,
            text,
            pinned: false,
            updated_at: now(),
        };
        if let Some(i) = v.iter().position(|x| x.id == id) {
            item = v.remove(i);
            item.updated_at = now()
        } else if let Some(img) = img {
            for name in ["images", "thumbs"] {
                fs::create_dir_all(dir.join(name)).map_err(|e| e.to_string())?
            }
            let p = dir.join(format!("images/{id}.png"));
            let t = dir.join(format!("thumbs/{id}.jpg"));
            img.save(&p).map_err(|e| e.to_string())?;
            image::DynamicImage::ImageRgba8(img)
                .thumbnail(360, 360)
                .to_rgb8()
                .save(&t)
                .map_err(|e| e.to_string())?;
            item.kind = "Image".into();
            item.size = [&p, &t]
                .iter()
                .map(|p| fs::metadata(p).map_or(0, |m| m.len()))
                .sum();
            if item.size > mb as u64 * 1048576 {
                let _ = fs::remove_file(p);
                let _ = fs::remove_file(t);
                return Ok(());
            }
        }
        v.insert(0, item);
        prune(v, count, mb);
        Ok(())
    })
}
#[test]
fn categories_and_limits() {
    for (s, k) in [
        ("hi", "Text"),
        ("#abc", "Color"),
        ("https://x", "Link"),
        ("fn test()", "Code"),
    ] {
        assert_eq!(classify(s), k)
    }
    let mut entries: Vec<_> = (0..4)
        .map(|i| Entry {
            id: i.to_string(),
            text: String::new(),
            kind: "Image".into(),
            pinned: i == 3,
            size: 600000,
            updated_at: 0,
        })
        .collect();
    prune(&mut entries, 3, 1);
    assert_eq!(entries.len(), 2);
    assert!(entries[1].pinned)
}

#[test]
fn recovery_and_cleanup() {
    let dir = std::env::temp_dir().join(format!("yeahshot-test-{}-{}", std::process::id(), now()));
    fs::create_dir_all(dir.join("images")).unwrap();
    fs::create_dir_all(dir.join("thumbs")).unwrap();
    fs::write(dir.join("index.json"), b"[broken").unwrap();
    assert!(load(&dir).unwrap().is_empty());
    assert!(dir
        .read_dir()
        .unwrap()
        .flatten()
        .any(|p| p.path().extension().is_some_and(|x| x == "bad")));
    let id = "0123456789abcdef";
    let files = [
        dir.join(format!("images/{id}.png")),
        dir.join(format!("thumbs/{id}.jpg")),
    ];
    for f in &files {
        fs::write(f, b"data").unwrap()
    }
    transact(dir.clone(), |v| {
        v.push(Entry {
            id: id.into(),
            text: String::new(),
            kind: "Image".into(),
            updated_at: 0,
            size: 8,
            pinned: false,
        });
        Ok(())
    })
    .unwrap();
    transact(dir.clone(), |v| {
        prune(v, 0, 1);
        Ok(())
    })
    .unwrap();
    assert!(files.iter().all(|p| !p.exists()));
    for text in ["first", "second", "first"] {
        insert_at(dir.clone(), text.into(), None, 20, 2).unwrap()
    }
    let entries = load(&dir).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].text, "first");
    insert_at(
        dir.clone(),
        String::new(),
        Some(RgbaImage::new(4, 8)),
        20,
        2,
    )
    .unwrap();
    let items = load(&dir).unwrap();
    assert_eq!(items[0].kind, "Image");
    assert!(dir.join(format!("images/{}.png", items[0].id)).exists());
    fs::remove_dir_all(dir).unwrap()
}

#[test]
fn previews_keep_full_text_searchable() {
    let dir = std::env::temp_dir().join(format!("ys-preview-{}-{}", std::process::id(), now()));
    let text = "中文".repeat(64000) + "EndMarker";
    insert_at(dir.clone(), text.clone(), None, 20, 2).unwrap();
    let rows = previews(&dir).unwrap();
    assert_eq!(rows[0].text.chars().count(), 500);
    assert!(rows[0].truncated);
    assert_eq!(
        matches_in(&dir, "endmarker").unwrap(),
        vec![rows[0].id.clone()]
    );
    assert_eq!(load(&dir).unwrap()[0].text, text);
    assert!(serde_json::to_vec(&rows).unwrap().len() < 2048);
    fs::remove_dir_all(dir).unwrap()
}
