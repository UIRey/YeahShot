use crate::ocr::OcrLineBox;
use crate::stitch::crop_inpaint;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensitiveBoxDto {
    /// Coordinates relative to the cropped selection in physical pixels
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Category key: "phone" | "email" | "idcard" | "ip" | "secret" | "amount"
    pub category: String,
    /// Human-readable Chinese label (e.g. "手机号")
    pub label: String,
    /// Masked preview snippet (never logs raw full PII)
    pub masked_text: String,
}

#[derive(Debug, Clone)]
struct SpanMatch {
    start: usize,
    end: usize,
    category: &'static str,
    label: &'static str,
}

fn visual_char_weight(c: char) -> f32 {
    if c.is_ascii() {
        if c == ' ' || c == '.' || c == ',' || c == ':' || c == ';' || c == 'i' || c == 'l' || c == '!' {
            0.58
        } else if c == '@' || c == 'W' || c == 'M' {
            1.25
        } else {
            1.0
        }
    } else {
        // CJK full-width glyph occupies ~1.95x Latin digit width
        1.95
    }
}

fn mask_snippet(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() <= 4 {
        return "****".to_string();
    }
    let head: String = chars.iter().take(2).collect();
    let tail: String = chars.iter().rev().take(2).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{head}****{tail}")
}

fn is_word_ascii(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_email_local(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')
}

fn is_secret_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'=')
}

fn find_sensitive_spans(text: &str, enabled: &HashSet<&str>) -> Vec<SpanMatch> {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut out: Vec<SpanMatch> = Vec::new();
    let allow = |cat: &str| enabled.is_empty() || enabled.contains(cat);

    // 1. API Keys / Secrets (check first so long tokens don't fragment into phone/ID numbers)
    if allow("secret") {
        let prefixes: [&[u8]; 8] = [
            b"sk-",
            b"ghp_",
            b"gho_",
            b"ghu_",
            b"AKIA",
            b"AIza",
            b"xoxb-",
            b"eyJhbGci",
        ];
        let mut i = 0usize;
        while i < n {
            let mut matched_prefix = None;
            for p in prefixes {
                if i + p.len() <= n && &bytes[i..i + p.len()] == p {
                    let left_ok = i == 0 || !is_word_ascii(bytes[i - 1]);
                    if left_ok {
                        matched_prefix = Some(p.len());
                        break;
                    }
                }
            }
            if let Some(plen) = matched_prefix {
                let mut j = i + plen;
                while j < n && is_secret_char(bytes[j]) {
                    j += 1;
                }
                if j - i >= 14 {
                    out.push(SpanMatch {
                        start: i,
                        end: j,
                        category: "secret",
                        label: "密钥/Token",
                    });
                    i = j;
                    continue;
                }
            }
            i += 1;
        }
    }

    // 2. Email addresses
    if allow("email") {
        for i in 0..n {
            if bytes[i] == b'@' {
                let mut l = i;
                while l > 0 && is_email_local(bytes[l - 1]) {
                    l -= 1;
                }
                let mut r = i + 1;
                while r < n && is_email_domain(bytes[r]) {
                    r += 1;
                }
                while r > i + 1 && bytes[r - 1] == b'.' {
                    r -= 1;
                }
                if l < i && r > i + 3 {
                    let domain = &bytes[i + 1..r];
                    if let Some(dot) = domain.iter().rposition(|&b| b == b'.') {
                        let tld_len = domain.len().saturating_sub(dot + 1);
                        if dot >= 1 && (2..=12).contains(&tld_len) {
                            out.push(SpanMatch {
                                start: l,
                                end: r,
                                category: "email",
                                label: "邮箱",
                            });
                        }
                    }
                }
            }
        }
    }

    // 3. IPv4 addresses (optionally with :port)
    if allow("ip") {
        let mut i = 0usize;
        while i < n {
            if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_digit()) {
                let mut pos = i;
                let mut octets = 0usize;
                let mut valid = true;
                while octets < 4 {
                    let d_start = pos;
                    while pos < n && bytes[pos].is_ascii_digit() {
                        pos += 1;
                    }
                    let d_len = pos - d_start;
                    if d_len == 0 || d_len > 3 {
                        valid = false;
                        break;
                    }
                    let val: u32 = text[d_start..pos].parse().unwrap_or(999);
                    if val > 255 {
                        valid = false;
                        break;
                    }
                    octets += 1;
                    if octets < 4 {
                        if pos < n && bytes[pos] == b'.' {
                            pos += 1;
                        } else {
                            valid = false;
                            break;
                        }
                    }
                }
                if valid && (pos == n || (!bytes[pos].is_ascii_digit() && bytes[pos] != b'.')) {
                    // Optional :port
                    if pos < n && bytes[pos] == b':' {
                        let p_start = pos + 1;
                        let mut p_end = p_start;
                        while p_end < n && bytes[p_end].is_ascii_digit() {
                            p_end += 1;
                        }
                        if p_end > p_start && p_end - p_start <= 5 {
                            pos = p_end;
                        }
                    }
                    out.push(SpanMatch {
                        start: i,
                        end: pos,
                        category: "ip",
                        label: "IP 地址",
                    });
                    i = pos;
                    continue;
                }
            }
            i += 1;
        }
    }

    // 4. CN 18-digit ID card & 16-19 digit Bank Card
    if allow("idcard") {
        let mut i = 0usize;
        while i < n {
            if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_digit()) {
                let mut j = i;
                let mut digits = 0usize;
                while j < n && (bytes[j].is_ascii_digit() || matches!(bytes[j], b' ' | b'-')) {
                    if bytes[j].is_ascii_digit() {
                        digits += 1;
                    }
                    j += 1;
                }
                // Trailing X/x for 18th char of CN ID
                if digits == 17 && j < n && matches!(bytes[j], b'X' | b'x') {
                    digits += 1;
                    j += 1;
                }
                while j > i && matches!(bytes[j - 1], b' ' | b'-') {
                    j -= 1;
                }
                if digits == 18 {
                    let clean: String = text[i..j].chars().filter(|c| c.is_ascii_alphanumeric()).collect();
                    let year_ok = clean.len() == 18
                        && (&clean[6..8] == "19" || &clean[6..8] == "20");
                    if year_ok {
                        out.push(SpanMatch {
                            start: i,
                            end: j,
                            category: "idcard",
                            label: "身份证号",
                        });
                        i = j;
                        continue;
                    }
                }
                if (16..=19).contains(&digits) && !matches!(bytes[j.saturating_sub(1)], b'X' | b'x') {
                    out.push(SpanMatch {
                        start: i,
                        end: j,
                        category: "idcard",
                        label: "银行卡/证件",
                    });
                    i = j;
                    continue;
                }
            }
            i += 1;
        }
    }

    // 5. CN 11-digit mobile phone (supports 13812345678, 138-1234-5678, 138 1234 5678)
    if allow("phone") {
        let mut i = 0usize;
        while i < n {
            if bytes[i] == b'1'
                && i + 1 < n
                && (b'3'..=b'9').contains(&bytes[i + 1])
                && (i == 0 || !bytes[i - 1].is_ascii_digit())
            {
                let mut j = i;
                let mut digits = 0usize;
                while j < n && digits < 11 {
                    if bytes[j].is_ascii_digit() {
                        digits += 1;
                        j += 1;
                    } else if matches!(bytes[j], b'-' | b' ') && digits > 0 && digits < 11 {
                        j += 1;
                    } else {
                        break;
                    }
                }
                let right_ok = j == n || !bytes[j].is_ascii_digit();
                if digits == 11 && right_ok {
                    out.push(SpanMatch {
                        start: i,
                        end: j,
                        category: "phone",
                        label: "手机号",
                    });
                    i = j;
                    continue;
                }
            }
            i += 1;
        }
    }

    // 6. Currency amounts (¥ / ￥ / $ followed by digits, or digits + 元)
    if allow("amount") {
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut ci = 0usize;
        while ci < chars.len() {
            let (byte_start, ch) = chars[ci];
            if matches!(ch, '¥' | '￥' | '$' | '€' | '£') {
                let mut cj = ci + 1;
                while cj < chars.len() && chars[cj].1 == ' ' {
                    cj += 1;
                }
                let num_start = cj;
                let mut has_digit = false;
                while cj < chars.len()
                    && (chars[cj].1.is_ascii_digit() || matches!(chars[cj].1, ',' | '.'))
                {
                    if chars[cj].1.is_ascii_digit() {
                        has_digit = true;
                    }
                    cj += 1;
                }
                if has_digit && cj > num_start {
                    let byte_end = if cj < chars.len() { chars[cj].0 } else { n };
                    out.push(SpanMatch {
                        start: byte_start,
                        end: byte_end,
                        category: "amount",
                        label: "金额",
                    });
                    ci = cj;
                    continue;
                }
            }
            ci += 1;
        }
    }

    // Sort by start offset and deduplicate overlapping spans (keep earliest / longest priority match)
    out.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| b.end.cmp(&a.end)));
    let mut merged: Vec<SpanMatch> = Vec::new();
    for m in out {
        if let Some(last) = merged.last() {
            if m.start < last.end {
                continue;
            }
        }
        merged.push(m);
    }
    merged
}

/// Runs deterministic offline sensitive-info detection over OCR line boxes and computes
/// tight per-span physical bounding boxes using CJK/ASCII proportional glyph widths.
pub fn detect_sensitive_boxes(
    lines: &[OcrLineBox],
    categories: &[String],
) -> Vec<SensitiveBoxDto> {
    let enabled: HashSet<&str> = categories.iter().map(|s| s.as_str()).collect();
    let mut results = Vec::new();

    for line in lines {
        if line.text.trim().is_empty() || line.width <= 2.0 || line.height <= 2.0 {
            continue;
        }
        let matches = find_sensitive_spans(&line.text, &enabled);
        if matches.is_empty() {
            continue;
        }

        // Precompute cumulative visual weights by byte offset
        let mut cum: Vec<(usize, f32)> = Vec::with_capacity(line.text.len() + 1);
        let mut total_w = 0.0f32;
        for (bi, ch) in line.text.char_indices() {
            cum.push((bi, total_w));
            total_w += visual_char_weight(ch);
        }
        cum.push((line.text.len(), total_w));
        if total_w <= 0.01 {
            continue;
        }

        let weight_at = |byte_idx: usize| -> f32 {
            match cum.binary_search_by_key(&byte_idx, |&(b, _)| b) {
                Ok(i) => cum[i].1,
                Err(i) => cum[i.min(cum.len() - 1)].1,
            }
        };

        let pad_x = (line.height * 0.14).clamp(2.0, 6.0);
        let pad_y = (line.height * 0.10).clamp(1.5, 4.0);

        for m in matches {
            let w0 = weight_at(m.start);
            let w1 = weight_at(m.end);
            let rx0 = (line.x + line.width * (w0 / total_w) - pad_x).max(0.0);
            let rx1 = line.x + line.width * (w1 / total_w) + pad_x;
            let ry0 = (line.y - pad_y).max(0.0);
            let rh = line.height + pad_y * 2.0;
            let rw = (rx1 - rx0).max(12.0);
            results.push(SensitiveBoxDto {
                x: rx0,
                y: ry0,
                width: rw,
                height: rh,
                category: m.category.to_string(),
                label: m.label.to_string(),
                masked_text: mask_snippet(&line.text[m.start..m.end]),
            });
        }
    }

    results
}

/// Seamless Push-Pull inpainting for user eraser brush strokes on a cropped RGBA patch.
/// `points` are in patch-local pixel coordinates; `radius` is brush radius in physical pixels.
pub fn inpaint_brush_patch(
    rgba: &mut [u8],
    w: usize,
    h: usize,
    points: &[(f32, f32)],
    radius: f32,
) -> usize {
    if w < 2 || h < 2 || rgba.len() < w * h * 4 || points.is_empty() {
        return 0;
    }
    let r = radius.clamp(2.0, 120.0);
    let r2 = r * r;
    let mut mask = vec![0u8; w * h];

    let mut stamp_segment = |ax: f32, ay: f32, bx: f32, by: f32| {
        let min_x = (ax.min(bx) - r - 1.0).floor().max(0.0) as usize;
        let max_x = ((ax.max(bx) + r + 1.0).ceil() as usize).min(w.saturating_sub(1));
        let min_y = (ay.min(by) - r - 1.0).floor().max(0.0) as usize;
        let max_y = ((ay.max(by) + r + 1.0).ceil() as usize).min(h.saturating_sub(1));
        let vx = bx - ax;
        let vy = by - ay;
        let len2 = vx * vx + vy * vy;

        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            let row = y * w;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let t = if len2 > 1e-4 {
                    (((px - ax) * vx + (py - ay) * vy) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let cx = ax + vx * t;
                let cy = ay + vy * t;
                let dx = px - cx;
                let dy = py - cy;
                if dx * dx + dy * dy <= r2 {
                    mask[row + x] = 1;
                }
            }
        }
    };

    if points.len() == 1 {
        stamp_segment(points[0].0, points[0].1, points[0].0, points[0].1);
    } else {
        for seg in points.windows(2) {
            stamp_segment(seg[0].0, seg[0].1, seg[1].0, seg[1].1);
        }
    }

    // Reuse battle-tested Push-Pull Gaussian pyramid inpainting from Panorama Stitcher!
    let filled = crop_inpaint::inpaint_holes_push_pull(rgba, &mask, &mask, w, h);

    // Subtle 3x3 cross smooth along the 1px mask perimeter so erased strokes blend seamlessly
    if filled > 0 {
        let snap = rgba.to_vec();
        for y in 1..h.saturating_sub(1) {
            let row = y * w;
            for x in 1..w.saturating_sub(1) {
                let i = row + x;
                if mask[i] == 0 {
                    continue;
                }
                let touches_edge = mask[i - 1] == 0
                    || mask[i + 1] == 0
                    || mask[i - w] == 0
                    || mask[i + w] == 0;
                if !touches_edge {
                    continue;
                }
                let p = i * 4;
                let pl = (i - 1) * 4;
                let pr = (i + 1) * 4;
                let pu = (i - w) * 4;
                let pd = (i + w) * 4;
                for ch in 0..3 {
                    let v = (snap[p + ch] as u32 * 2
                        + snap[pl + ch] as u32
                        + snap[pr + ch] as u32
                        + snap[pu + ch] as u32
                        + snap[pd + ch] as u32
                        + 3)
                        / 6;
                    rgba[p + ch] = v as u8;
                }
                rgba[p + 3] = 255;
            }
        }
    }

    // The context ring is input only. An opaque rectangle would resurrect
    // earlier strokes anywhere their context rectangles overlap.
    for (pixel, covered) in rgba.chunks_exact_mut(4).zip(mask) {
        if covered == 0 { pixel.fill(0); }
    }
    filled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_sensitive_boxes_mixed_cjk_and_pii() {
        let lines = vec![
            OcrLineBox {
                x: 10.0,
                y: 20.0,
                width: 400.0,
                height: 22.0,
                text: "手机 13812345678 邮箱 alice.wu@example.com".to_string(),
            },
            OcrLineBox {
                x: 10.0,
                y: 50.0,
                width: 460.0,
                height: 22.0,
                text: "主机 192.168.10.42:8080 Key sk-proj1234567890abcdef".to_string(),
            },
            OcrLineBox {
                x: 10.0,
                y: 80.0,
                width: 420.0,
                height: 22.0,
                text: "身份证 34010219950618123X 实付 ¥1,288.50".to_string(),
            },
        ];

        let boxes = detect_sensitive_boxes(&lines, &[]);
        let cats: Vec<&str> = boxes.iter().map(|b| b.category.as_str()).collect();
        assert_eq!(cats, vec!["phone", "email", "ip", "secret", "idcard", "amount"]);
        // Phone box should lie strictly left of email box on line 1
        assert!(boxes[0].x + boxes[0].width < boxes[1].x + 12.0);
        // Secret should not be truncated
        assert_eq!(boxes[3].masked_text, "sk****ef");
    }

    #[test]
    fn test_inpaint_brush_patch_heals_red_dot_on_solid_bg() {
        let (w, h) = (64usize, 64usize);
        let mut rgba = vec![0u8; w * h * 4];
        for px in rgba.chunks_exact_mut(4) {
            px[0] = 240;
            px[1] = 245;
            px[2] = 250;
            px[3] = 255;
        }
        // Draw bright red notification dot in the center
        for y in 28..36 {
            for x in 28..36 {
                let i = (y * w + x) * 4;
                rgba[i] = 239;
                rgba[i + 1] = 68;
                rgba[i + 2] = 68;
            }
        }

        let filled = inpaint_brush_patch(&mut rgba, w, h, &[(32.0, 32.0)], 7.0);
        assert!(filled > 100);
        assert_eq!(rgba[3], 0);
        let mut next = vec![255; w*h*4];
        inpaint_brush_patch(&mut next, w,h,&[(44.,32.)],7.);
        assert_eq!(next[(32*w+32)*4+3],0);
        assert_eq!(next[(32*w+44)*4+3],255);
        // Center pixel should now smoothly match the #F0F5FA background!
        let c = (32 * w + 32) * 4;
        assert!((rgba[c] as i16 - 240).abs() <= 4);
        assert!((rgba[c + 1] as i16 - 245).abs() <= 4);
        assert!((rgba[c + 2] as i16 - 250).abs() <= 4);
    }
}
