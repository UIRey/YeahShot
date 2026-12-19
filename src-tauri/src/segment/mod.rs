use jieba_rs::Jieba;
use serde::{Deserialize, Serialize};
use std::{sync::Arc, time::{Duration, Instant}};

static JIEBA: parking_lot::Mutex<Option<(Arc<Jieba>, Instant)>> = parking_lot::Mutex::new(None);

pub fn unload_if_idle(idle: Duration) {
    let Some(mut cache) = JIEBA.try_lock() else { return };
    if cache.as_ref().is_some_and(|(dict, last)| last.elapsed() >= idle && Arc::strong_count(dict) == 1) {
        let expired = cache.take();
        drop(cache);
        drop(expired);
    }
}

fn jieba_instance() -> Arc<Jieba> {
    let mut cache = JIEBA.lock();
    let (dict, last) = cache.get_or_insert_with(|| {
        let mut jb = Jieba::new();
        // Supplement modern Chinese internet/tech/daily compound words that ICU & older dicts split
        let custom_words: &[(&str, usize)] = &[
            ("孕中期", 8000),
            ("孕早期", 8000),
            ("孕晚期", 8000),
            ("后空翻", 10000),
            ("前空翻", 8000),
            ("西湖醋鱼", 10000),
            ("甲亢哥", 8000),
            ("出圈", 8000),
            ("爆单", 8000),
            ("爆款", 8000),
            ("涨超", 6000),
            ("千元", 8000),
            ("万元", 8000),
            ("亿元", 8000),
            ("液态玻璃", 10000),
            ("大爆炸", 10000),
            ("多模态", 10000),
            ("大模型", 10000),
            ("快捷键", 10000),
            ("剪贴板", 10000),
            ("截图翻译", 10000),
            ("双语对照", 10000),
            ("高分屏", 10000),
            ("词组识别", 10000),
            ("智能词组", 10000),
            ("历史记录", 10000),
            ("历史库", 10000),
            ("工作台", 10000),
            ("多入口", 10000),
            ("便携版", 10000),
            ("安装包", 10000),
            ("无痕模式", 10000),
            ("核显降级", 10000),
            ("开机自启", 10000),
            ("鼠标穿透", 10000),
            ("配置文件", 10000),
            ("脱敏诊断", 10000),
            ("视觉重译", 10000),
            ("局部精译", 10000),
            ("人工智能", 10000),
            ("怎么读", 8000),
            ("什么意思", 8000),
            ("可数吗", 8000),
            ("未响应", 8000),
            ("找不到", 8000),
            ("没有找到", 8000),
        ];
        for (word, freq) in custom_words {
            jb.add_word(word, Some(*freq), None);
        }
        (Arc::new(jb), Instant::now())
    });
    *last = Instant::now();
    dict.clone()
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3040..=0x30FF | 0xAC00..=0xD7AF
    )
}

fn is_pure_number(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',' || c == '%')
        && s.chars().any(|c| c.is_ascii_digit())
}

fn is_quantity_unit(s: &str) -> bool {
    matches!(
        s,
        "年" | "月"
            | "个月"
            | "日"
            | "号"
            | "天"
            | "周"
            | "时"
            | "小时"
            | "分"
            | "分钟"
            | "秒"
            | "毫秒"
            | "元"
            | "块"
            | "角"
            | "毛"
            | "万"
            | "万元"
            | "千"
            | "千元"
            | "百"
            | "亿"
            | "亿元"
            | "美元"
            | "个"
            | "次"
            | "段"
            | "条"
            | "层"
            | "屏"
            | "项"
            | "件"
            | "款"
            | "张"
            | "页"
            | "行"
            | "字"
            | "词"
            | "倍"
            | "名"
            | "位"
            | "人"
            | "岁"
            | "米"
            | "千米"
            | "公里"
            | "斤"
            | "克"
            | "千克"
            | "%"
    )
}

/// Splits text into clean semantic phrases using Rust `jieba-rs` (HMM enabled) +
/// numeric/unit binding (`1月`, `1300%`, `v2.0`, `262ms`) + hyphenated English preservation (`Mid-pregnancy`).
pub fn segment_text_l1(input: &str) -> Vec<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut dictionary = None;
    let mut raw_tokens: Vec<String> = Vec::new();

    // Pre-split into alternating CJK runs and non-CJK runs so English identifiers/versions/hyphens stay intact
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }

        if is_cjk(chars[i]) {
            let start = i;
            while i < chars.len() && is_cjk(chars[i]) {
                i += 1;
            }
            let cjk_run: String = chars[start..i].iter().collect();
            for piece in dictionary.get_or_insert_with(jieba_instance).cut(&cjk_run, true) {
                let t = piece.trim();
                if !t.is_empty() {
                    raw_tokens.push(t.to_string());
                }
            }
        } else if chars[i].is_ascii_alphanumeric() {
            let start = i;
            while i < chars.len() {
                let c = chars[i];
                if c.is_ascii_alphanumeric() || c == '_' || c == '%' {
                    i += 1;
                } else if (c == '.' || c == '-' || c == '/' || c == ':' || c == '\'')
                    && i + 1 < chars.len()
                    && chars[i + 1].is_ascii_alphanumeric()
                {
                    // Keep versions (`v2.0`, `1.5.0`), hyphenated words (`Mid-pregnancy`, `multi-entry`),
                    // contractions (`don't`), and short unit ratios (`kb/s`) intact
                    i += 1;
                } else {
                    break;
                }
            }
            let latin_run: String = chars[start..i].iter().collect();
            if !latin_run.is_empty() {
                raw_tokens.push(latin_run);
            }
        } else {
            // Punctuation / symbol token
            raw_tokens.push(chars[i].to_string());
            i += 1;
        }
    }

    merge_natural_phrases(raw_tokens)
}

fn is_en_unit(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "ms" | "sec" | "secs" | "second" | "seconds" | "min" | "mins" | "minute" | "minutes"
            | "hr" | "hrs" | "hour" | "hours" | "day" | "days" | "week" | "weeks"
            | "month" | "months" | "year" | "years" | "px" | "fps" | "hz"
            | "kb" | "mb" | "gb" | "tb" | "kib" | "mib" | "gib"
    )
}

fn is_common_en_trigram(a: &str, b: &str, c: &str) -> bool {
    matches!(
        (
            a.to_ascii_lowercase().as_str(),
            b.to_ascii_lowercase().as_str(),
            c.to_ascii_lowercase().as_str()
        ),
        ("as", "well", "as")
            | ("in", "order", "to")
            | ("side", "by", "side")
            | ("step", "by", "step")
            | ("copy", "and", "paste")
            | ("cut", "and", "paste")
            | ("drag", "and", "drop")
            | ("out", "of", "the")
            | ("a", "lot", "of")
            | ("in", "front", "of")
            | ("as", "soon", "as")
            | ("more", "or", "less")
    )
}

fn is_common_en_bigram(a: &str, b: &str) -> bool {
    matches!(
        (a.to_ascii_lowercase().as_str(), b.to_ascii_lowercase().as_str()),
        ("open", "source")
            | ("real", "time")
            | ("machine", "learning")
            | ("deep", "learning")
            | ("artificial", "intelligence")
            | ("large", "language")
            | ("language", "model")
            | ("operating", "system")
            | ("user", "interface")
            | ("user", "experience")
            | ("dark", "mode")
            | ("light", "mode")
            | ("high", "resolution")
            | ("screen", "capture")
            | ("frame", "rate")
            | ("source", "code")
            | ("command", "line")
            | ("file", "system")
            | ("pull", "request")
            | ("release", "notes")
            | ("change", "log")
            | ("bug", "fix")
            | ("full", "screen")
            | ("one", "click")
            | ("auto", "save")
            | ("hot", "key")
            | ("scroll", "bar")
            | ("less", "than")
            | ("more", "than")
            | ("at", "least")
            | ("at", "most")
            | ("such", "as")
            | ("based", "on")
            | ("according", "to")
            | ("due", "to")
            | ("instead", "of")
            | ("up", "to")
            | ("out", "of")
            | ("so", "far")
            | ("for", "example")
            | ("in", "addition")
            | ("by", "default")
            | ("on", "demand")
            | ("in", "place")
            | ("real", "world")
            | ("high", "speed")
            | ("low", "latency")
            | ("fast", "mode")
            | ("api", "key")
            | ("west", "lake")
            | ("vinegar", "fish")
            | ("github", "copilot")
            | ("tool", "calling")
            | ("access", "control")
            | ("preview", "improvements")
    )
}

/// Post-pass: bind `number + Chinese/English unit` and common natural English collocations/phrases
/// so L1 offline droplets stay cohesive without needing any LLM call!
fn merge_natural_phrases(raw_tokens: Vec<String>) -> Vec<String> {
    let mut merged: Vec<String> = Vec::with_capacity(raw_tokens.len());
    let mut idx = 0;
    while idx < raw_tokens.len() {
        let cur = &raw_tokens[idx];
        if is_pure_number(cur) {
            if idx + 2 < raw_tokens.len()
                && raw_tokens[idx + 1] == "个"
                && matches!(raw_tokens[idx + 2].as_str(), "月" | "小时" | "人" | "星期")
            {
                merged.push(format!("{}{}{}", cur, raw_tokens[idx + 1], raw_tokens[idx + 2]));
                idx += 3;
                continue;
            }
            if idx + 1 < raw_tokens.len() && is_quantity_unit(&raw_tokens[idx + 1]) {
                merged.push(format!("{}{}", cur, raw_tokens[idx + 1]));
                idx += 2;
                continue;
            }
            // English `11 hours ago` / `24 MB` / `60 fps`
            if idx + 2 < raw_tokens.len()
                && is_en_unit(&raw_tokens[idx + 1])
                && raw_tokens[idx + 2].eq_ignore_ascii_case("ago")
            {
                merged.push(format!("{} {} {}", cur, raw_tokens[idx + 1], raw_tokens[idx + 2]));
                idx += 3;
                continue;
            }
            if idx + 1 < raw_tokens.len() && is_en_unit(&raw_tokens[idx + 1]) {
                merged.push(format!("{} {}", cur, raw_tokens[idx + 1]));
                idx += 2;
                continue;
            }
        }

        // Bind Chinese prefix `第` + number (`第` + `1` -> `第1`)
        if cur == "第" && idx + 1 < raw_tokens.len() && is_pure_number(&raw_tokens[idx + 1]) {
            let mut combined = format!("{}{}", cur, raw_tokens[idx + 1]);
            idx += 2;
            if idx < raw_tokens.len() && is_quantity_unit(&raw_tokens[idx]) {
                combined.push_str(&raw_tokens[idx]);
                idx += 1;
            }
            merged.push(combined);
            continue;
        }

        // Bind common natural English 3-word and 2-word phrases offline
        if idx + 2 < raw_tokens.len()
            && is_common_en_trigram(cur, &raw_tokens[idx + 1], &raw_tokens[idx + 2])
        {
            merged.push(format!("{} {} {}", cur, raw_tokens[idx + 1], raw_tokens[idx + 2]));
            idx += 3;
            continue;
        }
        if idx + 1 < raw_tokens.len() && is_common_en_bigram(cur, &raw_tokens[idx + 1]) {
            merged.push(format!("{} {}", cur, raw_tokens[idx + 1]));
            idx += 2;
            continue;
        }

        merged.push(cur.clone());
        idx += 1;
    }

    merged
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairInput {
    #[serde(default)]
    pub src: Vec<String>,
    #[serde(default)]
    pub dst: Vec<String>,
    pub id: usize,
    pub original: String,
    pub translated: String,
}

/// L2 AI Phrase Alignment DTO: each aligned pair maps an exact original phrase to its semantic translated phrase.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlignedPhraseUnit {
    pub orig: String,
    pub trans: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlignedPairDto {
    pub id: usize,
    #[serde(default)]
    pub links: Vec<(Vec<usize>, Vec<usize>)>,
    #[serde(default)]
    pub units: Vec<AlignedPhraseUnit>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_l1_chinese_compound_phrases_and_units() {
        let sample = r#"11 "孕中期妈妈千里寻夫"系剧本 12 出口涨超1300% 13 甲亢哥吃西湖醋鱼后空翻 15 上市不到1月降价千元"#;
        let tokens = segment_text_l1(sample);
        assert!(tokens.contains(&"孕中期".to_string()), "tokens: {tokens:?}");
        assert!(tokens.contains(&"后空翻".to_string()), "tokens: {tokens:?}");
        assert!(tokens.contains(&"西湖醋鱼".to_string()), "tokens: {tokens:?}");
        assert!(tokens.contains(&"1月".to_string()), "tokens: {tokens:?}");
        assert!(tokens.contains(&"1300%".to_string()), "tokens: {tokens:?}");
        assert!(tokens.contains(&"千元".to_string()), "tokens: {tokens:?}");

        let en_sample = "Updated 11 hours ago: open source real time tool calling side by side (24 MB)";
        let en_tokens = segment_text_l1(en_sample);
        assert!(en_tokens.contains(&"11 hours ago".to_string()), "en: {en_tokens:?}");
        assert!(en_tokens.contains(&"open source".to_string()), "en: {en_tokens:?}");
        assert!(en_tokens.contains(&"real time".to_string()), "en: {en_tokens:?}");
        assert!(en_tokens.contains(&"side by side".to_string()), "en: {en_tokens:?}");
        assert!(en_tokens.contains(&"24 MB".to_string()), "en: {en_tokens:?}");
    }
}

#[derive(Debug,Serialize)]
#[serde(rename_all="camelCase")]
pub struct TokenSpan{ text:String,utf16_start:usize,utf16_end:usize }

// Merge rules change whitespace only. Walk source and tokens together, never search repeated words.
pub fn spans(input:&str)->Vec<TokenSpan>{
 let mut chars=input.char_indices().peekable();
 let mut pos=0;
 let mut result=Vec::new();
 for token in segment_text_l1(input){
 let mut start=None;
 let mut end=0;
 for c in token.chars().filter(|c|!c.is_whitespace()){
 while chars.peek().is_some_and(|(_,ch)|ch.is_whitespace()){pos+=chars.next().unwrap().1.len_utf16()}
 let Some((byte,ch))=chars.next() else{return vec![]};
 if c!=ch{return vec![]}
 start.get_or_insert((byte,pos));
 pos+=ch.len_utf16(); end=byte+ch.len_utf8();
 }
 if let Some((byte,utf16_start))=start{result.push(TokenSpan{text:input[byte..end].into(),utf16_start,utf16_end:pos});}
 }
 result
}
#[test]
fn spans_preserve_source(){
 for raw in ["😀中 A  A","  11   hours ago\r\n\t1.2.3","项目开发能力","https://example.com/a?q=1","👩‍👩‍👧‍👦"]{
 let v:Vec<_>=raw.encode_utf16().collect();let tokens=spans(raw);assert!(!tokens.is_empty());
 for t in tokens{assert_eq!(String::from_utf16(&v[t.utf16_start..t.utf16_end]).unwrap(),t.text)}
 }
 assert_eq!(spans("😀中 A  A").last().unwrap().utf16_start,7);
}
