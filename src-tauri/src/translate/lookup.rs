use super::{build_http_client, try_clients5_batch};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    sentence: String,
    selected: String,
    utf16_start: usize,
    utf16_end: usize,
    target_lang: String,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gloss {
    contextual_translation: String,
    literal_translation: String,
    candidates: Vec<String>,
    phonetic: String,
    pos_gloss: Vec<String>,
}

// Reject stale selections and offsets inside surrogate pairs. Only send the nearby context.
fn mark(s: &Selection) -> Option<(String, char, char)> {
    let utf: Vec<u16> = s.sentence.encode_utf16().collect();
    let selected = String::from_utf16(utf.get(s.utf16_start..s.utf16_end)?).ok()?;
    if selected != s.selected || selected.trim().is_empty() || selected.chars().count() > 120 {
        return None;
    }
    let (a, b) = [('【', '】'), ('⟦', '⟧'), ('⟪', '⟫')]
        .into_iter()
        .find(|&(a, b)| !s.sentence.contains([a, b]))?;
    let left = String::from_utf16(&utf[..s.utf16_start]).ok()?;
    let right = String::from_utf16(&utf[s.utf16_end..]).ok()?;
    let edge = |c: &char| !"。！？!?\n".contains(*c);
    let before: Vec<_> = left.chars().rev().take(79).take_while(edge).collect();
    let after: String = right.chars().take(79).take_while(edge).collect();
    Some((
        format!(
            "{}{a}{selected}{b}{after}",
            before.into_iter().rev().collect::<String>()
        ),
        a,
        b,
    ))
}
fn extract(value: &str, a: char, b: char, selected: &str) -> Option<String> {
    let mut marks = vec![(a, b)];
    if a == '【' {
        marks.extend([('[', ']'), ('【', ']'), ('[', '】'), ('［', '］')]);
    }
    for (open, close) in marks {
        if value.matches(open).count() != 1 || value.matches(close).count() != 1 {
            continue;
        }
        let Some((_, tail)) = value.split_once(open) else {
            continue;
        };
        let Some((word, _)) = tail.split_once(close) else {
            continue;
        };
        let word = word.trim();
        if !word.is_empty()
            && !word.eq_ignore_ascii_case(selected)
            && word.chars().count() <= selected.chars().count() * 4 + 12
        {
            return Some(word.to_string());
        }
    }
    None
}
fn dictionary(v: &Value) -> Gloss {
    let mut g = Gloss::default();
    for seg in v[0].as_array().into_iter().flatten() {
        if let Some(text) = seg[0].as_str() {
            g.literal_translation.push_str(text)
        } else if let Some(pronunciation) = seg[3].as_str() {
            g.phonetic = pronunciation.chars().take(80).collect()
        }
    }
    for block in v[1].as_array().into_iter().flatten().take(8) {
        let mut terms = Vec::new();
        for term in block[1]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(16)
        {
            if term.is_empty() || term.len() > 128 {
                continue;
            }
            if terms.len() < 3 {
                terms.push(term);
            }
            if g.candidates.len() < 16 && !g.candidates.iter().any(|x| x == term) {
                g.candidates.push(term.into());
            }
        }
        if !terms.is_empty() && g.pos_gloss.len() < 2 {
            g.pos_gloss.push(format!(
                "{} {}",
                block[0].as_str().unwrap_or(""),
                terms.join("、")
            ));
        }
    }
    g
}

pub async fn lookup(s: Selection, proxy: &str) -> Result<Gloss, String> {
    if s.sentence.len() > 64000 {
        return Err("段落过长".into());
    }
    let (text, a, b) = mark(&s).ok_or("选区已变更")?;
    let target = match s.target_lang.as_str() {
        "zh" => "zh-CN",
        "en" => "en",
        "ja" => "ja",
        "ko" => "ko",
        _ => return Err("不支持的目标语言".into()),
    };
    let client = build_http_client(proxy, 5)?;
    let texts = [text];
    let context = try_clients5_batch(&client, &texts, target);
    let literal = async {
        let response = client
            .get("https://translate.googleapis.com/translate_a/single")
            .timeout(Duration::from_millis(2200))
            .query(&[
                ("client", "gtx"),
                ("sl", "auto"),
                ("tl", target),
                ("dt", "t"),
                ("dt", "bd"),
                ("dt", "rm"),
                ("q", s.selected.as_str()),
            ])
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?;
        Some(dictionary(&response.json::<Value>().await.ok()?))
    };
    let (translated, dict) = tokio::join!(context, literal);
    let mut g = dict.unwrap_or_default();
    if let Some(result) = translated.ok().and_then(|v| v.into_iter().next()) {
        if !s.sentence.contains(['[', ']', '［', '］']) || result.contains(a) && result.contains(b)
        {
            g.contextual_translation = extract(&result, a, b, &s.selected).unwrap_or_default();
        }
    }
    Ok(g)
}

use crate::segment::{AlignedPairDto, PairInput};

pub fn parse_links(json: &str, pairs: &[PairInput]) -> Result<Vec<AlignedPairDto>, String> {
    let rows: Vec<Value> = serde_json::from_str(json).map_err(|_| "对齐数据无效")?;
    let mut out = vec![];
    for row in rows {
        let Some(id) = row["id"].as_u64() else {
            continue;
        };
        let Some(pair) = pairs.iter().find(|p| p.id as u64 == id) else {
            continue;
        };
        let mut links = vec![];
        let valid = |items: &[usize], n: usize| {
            !items.is_empty()
                && items.len() <= 8
                && items.iter().all(|&i| i < n)
                && items.windows(2).all(|w| w[0] < w[1])
        };
        for edge in row["links"].as_array().into_iter().flatten() {
            let Ok((a, b)) = serde_json::from_value::<(Vec<usize>, Vec<usize>)>(edge.clone())
            else {
                continue;
            };
            if !valid(&a, pair.src.len()) || !valid(&b, pair.dst.len()) {
                continue;
            }
            if (pair.src.len().max(pair.dst.len()) > 3)
                && a.len() * 10 > pair.src.len() * 7
                && b.len() * 10 > pair.dst.len() * 7
            {
                continue;
            }
            links.push((a, b));
        }
        if !links.is_empty() {
            out.push(AlignedPairDto {
                id: pair.id,
                links,
                units: vec![],
            })
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indices() {
        let p = PairInput {
            id: 1,
            src: vec!["echo".into(); 4],
            dst: vec!["重复".into(); 4],
            original: String::new(),
            translated: String::new(),
        };
        let data = r#"[{"id":1,"links":[[[2],[3]],[[0,1],[0]],[[5],[0]],[[0,1,2],[1,2,3]],[[0],[-1]],null]}]"#;
        let links = parse_links(data, &[p]).unwrap();
        assert_eq!(links[0].links, [(vec![2], vec![3]), (vec![0, 1], vec![0])]);
        assert!(parse_links("broken", &[]).is_err());
    }
    #[test]
    fn offsets() {
        let mut s = Selection {
            sentence: format!("{}【😀run{}", "长".repeat(300), "文".repeat(300)),
            selected: "run".into(),
            utf16_start: 303,
            utf16_end: 306,
            target_lang: "zh".into(),
        };
        let (text, a, b) = mark(&s).unwrap();
        assert!(text.contains("⟦run⟧") && text.chars().count() <= 280);
        assert_eq!(extract("程序⟦运行⟧", a, b, "run").as_deref(), Some("运行"));
        assert_eq!(
            extract("程序【运行]", '【', '】', "run").as_deref(),
            Some("运行")
        );
        assert!(extract("[run]", '【', '】', "run").is_none());
        s.utf16_start = 302;
        assert!(mark(&s).is_none());
    }
    #[test]
    fn senses() {
        let data = serde_json::json!([
            [
                ["收费", "charge", null, null, 10],
                [null, null, "Shōufèi", "CHärj"]
            ],
            [
                ["noun", ["收费", "费用", "费用"]],
                ["verb", ["收费", "充电"]]
            ]
        ]);
        let g = dictionary(&data);
        assert_eq!(g.phonetic, "CHärj");
        assert_eq!(g.candidates, ["收费", "费用", "充电"]);
        assert_eq!(g.pos_gloss.len(), 2);
        assert!(dictionary(&Value::Null).literal_translation.is_empty());
    }
}
