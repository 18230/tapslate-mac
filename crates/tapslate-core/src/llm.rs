//! OpenAI-compatible chat-completions client: one call translates every paragraph of the region with context
//! (port of LlmClient.kt, same prompts).
use crate::img::Rect;
use anyhow::{anyhow, bail, Result};
use base64::Engine;
use image::{GrayImage, RgbaImage};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::time::Duration;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct LlmConfig { pub base_url: String, pub api_key: String, pub model: String }

impl LlmConfig {
    pub fn is_complete(&self) -> bool { !self.base_url.trim().is_empty() && !self.api_key.trim().is_empty() && !self.model.trim().is_empty() }
    /// Reads a key=value file with baseUrl / apiKey / model (developer test config; never bundled).
    pub fn from_properties(path: &std::path::Path) -> Option<Self> {
        let txt = std::fs::read_to_string(path).ok()?;
        let mut c = LlmConfig::default();
        for l in txt.lines() { if let Some((k, v)) = l.split_once('=') { match k.trim() {
            "baseUrl" => c.base_url = v.trim().into(), "apiKey" => c.api_key = v.trim().into(), "model" => c.model = v.trim().into(), _ => {}
        } } }
        Some(c)
    }
}

/// Error shown to the user; `fatal` = configuration problem, retrying will not help.
#[derive(Debug)]
pub struct LlmError { pub msg: String, pub fatal: bool }
impl std::fmt::Display for LlmError { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str(&self.msg) } }
impl std::error::Error for LlmError {}

const MAX_ITEMS: usize = 200;
const MAX_CHARS: usize = 9000;

pub struct Vision { pub jpeg: Vec<u8> }

fn system_prompt(lang: &str) -> String { format!(r#"You are a professional app and web localizer. The user message is a JSON object mapping ids to text that OCR read from ONE region of a computer screenshot, in reading order (top to bottom, left to right). The source language can be anything and may be mixed. Translate every value into {lang}.
How to translate:
- First read ALL items together to understand what screen this is (settings page, article, chat, shop, game…). Use that context for every item: consistent terminology, the right sense of ambiguous words, and the standard wording that major apps use in {lang} for buttons, menus, tabs and system settings.
- Short items are usually UI labels, buttons or menu entries: keep them short and idiomatic (e.g. a button stays a short verb phrase). Long items are running text: translate naturally and fluently, faithful to the meaning.
- Each translation is drawn back in the space of its original, so prefer the more concise of equally good wordings.
- Return an item unchanged if it is already in {lang}, or is only a number, price, time, date, URL, email, file name, code, username or hashtag.
- Brand, app and product names: if the name is written in Latin letters (e.g. "WLAN", "ColorOS", "WeChat"), keep it unchanged. If it is in another script, give the name that app stores and major apps show in {lang}: its official {lang} name if it has one (百度地图 = Baidu Maps, 哔哩哔哩 = Bilibili), the translation if the name is made of ordinary words (帮助与反馈 = Help & feedback, 查找 = Find), otherwise a romanization (代练通 = Dailiantong). Never leave an app or menu name in a script {lang} readers cannot read, and never replace a name with an unrelated word.
- Some items may be OCR noise rather than text (random symbols, fragments of icons or images, e.g. "5,4>いA:L)L/A"): return those unchanged. Never invent text that is not there.
- Keep numbers, units, punctuation style and placeholders correct for {lang}. Write digits exactly as the source does (0-9 stays 0-9; never switch to Arabic-Indic, Devanagari or other numerals). Silently fix obvious OCR errors (wrong letters, missing spaces, a search icon read as a leading "Q", look-alike characters such as 顶 for 项). A user's display name or nickname next to an avatar is a username: keep it unchanged. OCR sometimes drops a vowel sign or accent and turns one word into another (Hindi "कॉफ़ी" coffee read as "काफ़ी" enough): when an item, above all a page heading, makes no sense next to the rest of the screen, read it as the word the context shows it must be. Space on screen is tight: each translation must fit where the original was. For UI text (menu items, settings subtitles, buttons, tabs, hints) use the shortest wording a native app in {lang} would use, e.g. "Install the new ColorOS version to experience the latest features" -> "Get the latest ColorOS features"; never drop meaning from article or post text. The JSON may carry a "_max" object mapping ids to the most characters that fit in that item's space: for UI items stay within it by choosing shorter wording; never output a "_max" key.
Output ONLY a JSON object with exactly the same ids, each mapped to its translation as a plain string. Never merge, split, drop or reorder ids. No explanations."#) }

fn vision_prompt(lang: &str) -> String { system_prompt(lang) + "\n" + &format!(r#"IMPORTANT: this screen is in a script the OCR cannot read (for example Russian, Ukrainian, Greek, Thai or Hebrew), so the OCR values are garbled; use them only as a hint of length. The attached image is a list of strips cut from the screenshot: the strip tagged with a red label [N] holds the real text of id N. For each id, read the text in strip [N] (all of its lines), then translate that text completely into {lang}. If strip [N] holds an icon, logo or picture rather than text, return the id's value unchanged. A "$" right before letters or digits (a cashtag or a price such as $BTC or $5) is a dollar sign: keep it as "$" in both src and t, never read it as the letter "S". Leave arrows, chevrons, dots and toggles out of both src and t. Consecutive strips are often the wrapped lines of ONE title or sentence: translate the whole sentence once and split the translation across those ids in order, so that reading them in sequence gives the correct translation with nothing repeated. Output a JSON object mapping each id to {{"src": the text you read in strip [N], "t": its translation into {lang}}}. The "t" value must be in {lang}, never in the source language. A word cut off at the right edge of the screen (a link such as "Узнать боль…") is a truncated UI word: complete it from context ("Узнать больше" = learn more) before translating, never translate the fragment literally."#) }

/// One image listing every box as its own numbered strip: 26 px lines, 900 px wide, grey JPEG q60.
pub fn vision(src: &RgbaImage, boxes: &[Rect]) -> Vision {
    let (line_h, tag_w, max_w, gap) = (26f32, 66i32, 900i32, 7i32);
    let crops: Vec<(Rect, f32, i32)> = boxes.iter().map(|b0| {
        let pad = ((b0.h().min(80) as f32 * 0.12) as i32).max(2);
        let b = Rect::new((b0.l - pad).max(0), (b0.t - pad).max(0), (b0.r + pad).min(src.width() as i32), (b0.b + pad).min(src.height() as i32));
        let lines = (b0.h() as f32 / (b0.h() as f32).min(80.0)).max(1.0);
        let mut k = line_h * lines / b.h().max(1) as f32;
        if b.w() as f32 * k > (max_w - tag_w) as f32 { k = (max_w - tag_w) as f32 / b.w() as f32; }
        (b, k, (line_h as i32).max((b.h() as f32 * k) as i32))
    }).collect();
    let total = (crops.iter().map(|c| c.2 + gap).sum::<i32>() + gap).min(6000);
    // Composed in RGB (red tags), then greyscaled: the tags stay a darker grey block with white digits.
    let mut out = RgbaImage::from_pixel(max_w as u32, total as u32, image::Rgba([128, 128, 128, 255]));
    let mut y = gap;
    for (i, (b, k, h)) in crops.iter().enumerate() {
        if y + h > total { break; }
        for yy in y..y + h { for xx in 0..tag_w - 8 { out.put_pixel(xx as u32, yy as u32, image::Rgba([200, 0, 0, 255])); } }
        let tag = crate::text::layout(&format!("[{}]", i + 1), "en", 200.0, 20.0, 24.0, crate::text::Al::Left, true);
        crate::text::draw(&mut out, &tag, 8.0, y as f32 + *h as f32 / 2.0 - 12.0, 0xFFFFFF);
        let c = crate::img::crop(src, *b);
        let nw = ((b.w() as f32 * k).round() as u32).max(1); let nh = ((b.h() as f32 * k).round() as u32).max(1);
        let s = image::imageops::resize(&c, nw, nh, image::imageops::FilterType::Triangle);
        image::imageops::overlay(&mut out, &s, tag_w as i64, y as i64);
        y += h + gap;
    }
    let grey: GrayImage = image::DynamicImage::ImageRgba8(out).to_luma8();
    let mut bytes = vec![];
    let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 60).encode_image(&grey);
    Vision { jpeg: bytes }
}

pub struct Translation { pub texts: Vec<String>, pub sources: Vec<String> }

/// Translates `texts` into `lang_name` (English name of the target language). `limits`: "_max" per item (0 = none).
pub fn english_name_of(code: &str) -> &'static str { crate::langs::english_name(code) }

fn endpoint_url(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.ends_with("/chat/completions") { base.to_string() } else { format!("{base}/chat/completions") }
}

/// Sends a lightweight chat completion request to verify endpoint URL, model, and API key.
pub fn test_connection(cfg: &LlmConfig) -> Result<()> {
    if !cfg.is_complete() { return Err(LlmError { msg: "llm_config".into(), fatal: true }.into()); }
    let url = endpoint_url(&cfg.base_url);
    let body = json!({
        "model": cfg.model.trim(),
        "temperature": 0,
        "max_tokens": 16,
        "stream": false,
        "messages": [{"role": "user", "content": "Reply with OK."}]
    });
    let mut resp = AGENT_TEST
        .post(&url)
        .header("Authorization", &format!("Bearer {}", cfg.api_key.trim()))
        .send_json(&body)
        .map_err(|e| LlmError { msg: format!("network: {e}"), fatal: false })?;
    let code = resp.status().as_u16();
    let text = resp.body_mut().with_config().limit(2 << 20).read_to_string()
        .map_err(|e| LlmError { msg: format!("network: {e}"), fatal: false })?;
    if !(200..300).contains(&code) {
        let hint = match code { 401 | 403 => "auth", 404 => "not_found", 429 => "rate", 500..=599 => "server", _ => "" };
        let detail = serde_json::from_str::<Value>(&text).ok()
            .and_then(|v| v.pointer("/error/message").and_then(|m| m.as_str()).map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty());
        let msg = match detail {
            Some(d) => format!("http {code} {hint}: {d}"),
            None => format!("http {code} {hint}"),
        };
        return Err(LlmError { msg, fatal: true }.into());
    }
    let root: Value = serde_json::from_str(&text).map_err(|_| anyhow!("bad model output"))?;
    root.pointer("/choices/0/message").ok_or_else(|| anyhow!("empty"))?;
    Ok(())
}

pub fn translate(texts: &[String], lang_name: &str, cfg: &LlmConfig, vision: Option<&Vision>, limits: Option<&[usize]>, cancel: &dyn crate::ocr::Cancel) -> Result<Translation> {
    if !cfg.is_complete() { return Err(LlmError { msg: "llm_config".into(), fatal: true }.into()); }
    let url = endpoint_url(&cfg.base_url);
    let mut chunks: Vec<std::ops::Range<usize>> = vec![]; let (mut start, mut chars) = (0, 0);
    for (i, t) in texts.iter().enumerate() {
        if i > start && (i - start >= MAX_ITEMS || chars + t.len() > MAX_CHARS) { chunks.push(start..i); start = i; chars = 0; }
        chars += t.len();
    }
    chunks.push(start..texts.len());
    let results: Vec<Result<Vec<(String, String)>>> = std::thread::scope(|s| {
        let hs: Vec<_> = chunks.iter().map(|r| { let url = &url; s.spawn(move || {
            let lim = limits.map(|l| &l[r.clone()]);
            call_with_retry(url, cfg, lang_name, &texts[r.clone()], vision, lim, cancel)
        }) }).collect();
        hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(anyhow!("thread")))).collect()
    });
    crate::ocr::check(cancel)?;
    let mut out = Translation { texts: vec![], sources: vec![] };
    for r in results { for (t, s) in r? { out.texts.push(t); out.sources.push(s); } }
    Ok(out)
}

static AGENT_TEST: Lazy<ureq::Agent> = Lazy::new(|| {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .build()
        .into()
});

static AGENT_TEXT: Lazy<ureq::Agent> = Lazy::new(|| {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .build()
        .into()
});

static AGENT_VISION: Lazy<ureq::Agent> = Lazy::new(|| {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(90)))
        .http_status_as_error(false)
        .build()
        .into()
});

fn call_with_retry(url: &str, cfg: &LlmConfig, lang: &str, items: &[String], vision: Option<&Vision>, limits: Option<&[usize]>, cancel: &dyn crate::ocr::Cancel) -> Result<Vec<(String, String)>> {
    let delays_ms = [400u64, 1000];
    let mut attempt = 0usize;
    loop {
        match call(url, cfg, lang, items, vision, limits, cancel) {
            Ok(v) => return Ok(v),
            Err(e) => {
                if attempt >= delays_ms.len()
                    || e.downcast_ref::<crate::ocr::Cancelled>().is_some()
                    || e.downcast_ref::<LlmError>().map_or(false, |x| x.fatal)
                {
                    return Err(e);
                }
                std::thread::sleep(Duration::from_millis(delays_ms[attempt]));
                attempt += 1;
            }
        }
    }
}

fn call(url: &str, cfg: &LlmConfig, lang: &str, items: &[String], vision: Option<&Vision>, limits: Option<&[usize]>, cancel: &dyn crate::ocr::Cancel) -> Result<Vec<(String, String)>> {
    crate::ocr::check(cancel)?;
    let mut obj = Map::new();
    for (i, t) in items.iter().enumerate() { obj.insert((i + 1).to_string(), Value::String(t.clone())); }
    let content = match vision {
        None => {
            if let Some(l) = limits { if l.len() == items.len() {
                let m: Map<String, Value> = l.iter().enumerate().filter(|(_, n)| **n > 0).map(|(i, n)| ((i + 1).to_string(), json!(n))).collect();
                if !m.is_empty() { obj.insert("_max".into(), Value::Object(m)); }
            } }
            Value::String(Value::Object(obj).to_string())
        }
        Some(v) => json!([
            {"type": "text", "text": Value::Object(obj).to_string()},
            {"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(&v.jpeg))}}
        ]),
    };
    let body = json!({
        "model": cfg.model.trim(), "temperature": 0, "stream": false,
        "messages": [
            {"role": "system", "content": if vision.is_none() { system_prompt(lang) } else { vision_prompt(lang) }},
            {"role": "user", "content": content}
        ]
    });
    let agent = if vision.is_none() { &*AGENT_TEXT } else { &*AGENT_VISION };
    let resp = agent.post(url).header("Authorization", &format!("Bearer {}", cfg.api_key.trim())).send_json(&body);
    crate::ocr::check(cancel)?;
    let mut resp = match resp { Ok(r) => r, Err(e) => return Err(LlmError { msg: format!("network: {e}"), fatal: false }.into()) };
    let code = resp.status().as_u16();
    let text = resp.body_mut().with_config().limit(20 << 20).read_to_string().map_err(|e| LlmError { msg: format!("network: {e}"), fatal: false })?;
    if !(200..300).contains(&code) {
        let hint = match code { 401 | 403 => "auth", 404 => "not_found", 429 => "rate", 500..=599 => "server", _ => "" };
        let fatal = !matches!(code, 408 | 429 | 500..=599);
        let detail = serde_json::from_str::<Value>(&text).ok()
            .and_then(|v| v.pointer("/error/message").and_then(|m| m.as_str()).map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty());
        let msg = match detail {
            Some(d) => format!("http {code} {hint}: {d}"),
            None => format!("http {code} {hint}"),
        };
        return Err(LlmError { msg, fatal }.into());
    }
    parse(&text, items)
}

static THINK: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)<think>.*?</think>").unwrap());
static LOOSE: Lazy<Regex> = Lazy::new(|| Regex::new(r#""(\d+)"\s*:\s*\{\s*"src"\s*:\s*"((?:[^"\\]|\\.)*)"\s*,\s*"t"\s*:\s*"((?:[^"\\]|\\.)*)""#).unwrap());

/// Pulls the model's text out of the response and maps ids back to items. Returns (translation, source read by vision).
pub fn parse(response: &str, items: &[String]) -> Result<Vec<(String, String)>> {
    let root: Value = serde_json::from_str(response).map_err(|_| anyhow!("parse"))?;
    let msg = root.pointer("/choices/0/message").ok_or_else(|| anyhow!("empty"))?;
    let mut content = match msg.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter(|p| p.get("type").and_then(|t| t.as_str()) == Some("text")).filter_map(|p| p.get("text").and_then(|t| t.as_str())).collect(),
        _ => String::new(),
    };
    content = THINK.replace_all(&content, "").trim().to_string();
    let (s, e) = (content.find('{'), content.rfind('}'));
    let obj: Option<Map<String, Value>> = match (s, e) { (Some(s), Some(e)) if e > s => serde_json::from_str(&content[s..=e]).ok(), _ => None };
    let un = |x: &str| serde_json::from_str::<String>(&format!("\"{x}\"")).unwrap_or_else(|_| x.to_string());
    let loose: std::collections::HashMap<String, (String, String)> = LOOSE.captures_iter(&content).map(|m| (m[1].to_string(), (un(&m[2]), un(&m[3])))).collect();
    if obj.is_none() && loose.is_empty() { bail!("bad model output"); }
    Ok(items.iter().enumerate().map(|(i, it)| {
        let id = (i + 1).to_string();
        let (t, src) = match obj.as_ref().and_then(|o| o.get(&id)) {
            Some(Value::Object(o)) => (o.get("t").and_then(|v| v.as_str()).unwrap_or("").to_string(), o.get("src").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            Some(Value::String(s)) => (s.clone(), String::new()),
            _ => loose.get(&id).cloned().map(|(s, t)| (t, s)).unwrap_or_default(),
        };
        if t.trim().is_empty() { (it.clone(), String::new()) } else { (t, src) }
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_strips_think_and_markdown_wrapper() {
        let resp = serde_json::json!({
            "choices": [{
                "message": {
                    "content": "<think>reasoning</think>\n```json\n{\"1\": \"你好\", \"2\": \"世界\"}\n```"
                }
            }]
        }).to_string();
        let out = parse(&resp, &["Hello".into(), "World".into()]).unwrap();
        assert_eq!(out[0].0, "你好");
        assert_eq!(out[1].0, "世界");
    }

    #[test]
    fn parse_falls_back_to_source_when_missing() {
        let resp = serde_json::json!({
            "choices": [{
                "message": { "content": "{\"1\": \"已翻译\"}" }
            }]
        }).to_string();
        let out = parse(&resp, &["One".into(), "Two".into()]).unwrap();
        assert_eq!(out[0].0, "已翻译");
        assert_eq!(out[1].0, "Two");
    }

    #[test]
    fn test_connection_rejects_incomplete_config() {
        let cfg = LlmConfig { base_url: "".into(), api_key: "k".into(), model: "m".into() };
        let err = test_connection(&cfg).unwrap_err();
        assert_eq!(err.to_string(), "llm_config");
        assert_eq!(endpoint_url("https://api.example.com/v1/"), "https://api.example.com/v1/chat/completions");
        assert_eq!(endpoint_url("https://api.example.com/v1/chat/completions"), "https://api.example.com/v1/chat/completions");
    }
}
