//! OCR clean-up on top of PaddleOCR (port of OcrEngine.kt + IconTrim.kt): icons and list markers trimmed off
//! lines, line boxes tightened to the measured ink, and the "vision" decision for Arabic/Thai/Devanagari.
use crate::img::{self, dist, is_letter, is_letter_or_digit, px, Rect};
use crate::ocr::{Cancel, Ocr};
use anyhow::Result;
use image::RgbaImage;
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct OcrLine { pub text: String, pub bx: Rect, pub block: usize, pub confidence: f32, pub ink: u32 }

pub struct OcrResult { pub lines: Vec<OcrLine>, pub garbled: bool, pub debug: String }

static VISION_SCRIPT: Lazy<Regex> = Lazy::new(|| Regex::new("[\u{0600}-\u{06FF}\u{0750}-\u{077F}\u{08A0}-\u{08FF}\u{FB50}-\u{FDFF}\u{FE70}-\u{FEFF}\u{0E00}-\u{0E7F}\u{0900}-\u{097F}]").unwrap());
static ICON_HEAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[A-Za-z]\s+[^\x00-\x7F]").unwrap());
static PADDLE_MARK: Lazy<Regex> = Lazy::new(|| Regex::new("^(\\d{1,3}[.)]\\s*[\u{25b2}\u{25b4}\u{2022}\u{00b7}]?|[\u{25b2}\u{25b4}\u{2022}\u{00b7}])\\s*\\p{L}").unwrap());

pub fn recognize(ocr: &Ocr, bmp: &RgbaImage, cancel: &dyn Cancel) -> Result<OcrResult> {
    if bmp.width() == 0 || bmp.height() == 0 {
        return Ok(OcrResult { lines: vec![], garbled: false, debug: String::new() });
    }
    let lines = ocr.recognize(bmp, cancel)?;
    let mut debug = ocr.last_timing.lock().map(|g| g.clone()).unwrap_or_default() + "\n";
    for l in &lines { debug += &format!("R {} {} {:.2} [{}]\n", l.bx.short(), l.script, l.score, l.text); }
    let mut out = vec![];
    let mut hs: Vec<i32> = lines.iter().map(|l| l.bx.h()).collect(); hs.sort();
    let med_h = if hs.is_empty() { 0 } else { hs[hs.len() / 2] };
    for (i, l) in lines.iter().enumerate() {
        let mut t = l.text.trim().to_string(); let mut bx = l.bx;
        if t.is_empty() { continue; }
        if t.chars().count() <= 2 && (bx.h() as f32) < med_h as f32 * 0.55 && bx.w() < med_h { continue; }
        if let Some(m) = PADDLE_MARK.find(&t) {
            // match includes the first letter (no look-ahead in this regex engine): drop it from the marker
            let mv: String = { let s = m.as_str(); let last = s.chars().last().unwrap(); s[..s.len() - last.len_utf8()].to_string() };
            let rest = t[mv.len()..].trim().to_string();
            if rest.chars().any(is_letter) {
                let share = mv.trim_end().chars().count() as f32 / t.chars().count() as f32;
                if let Some(x) = marker_end(bmp, &bx, share) { bx = Rect::new(x, bx.t, bx.r, bx.b); t = rest; }
            }
        }
        t = strip_marks(&t);
        let icon_head = ICON_HEAD.is_match(&t);
        if icon_head { t = t[1..].trim_start().to_string(); }
        if !t.chars().any(is_letter) { continue; }
        if let Some((t2, b2)) = icon_trim(bmp, &t, bx, icon_head) {
            let t3 = strip_marks(&t2);
            if t3.chars().any(is_letter) {
                let lb = line_box(bmp, &t3, b2);
                out.push(OcrLine { text: t3, bx: lb, block: i, confidence: l.score, ink: ink_color(bmp, &b2) });
            }
        }
    }
    let from_vision = lines.iter().any(|l| l.script == "vision");
    let texts: Vec<&str> = lines.iter().map(|l| l.text.trim()).filter(|t| !t.is_empty()).collect();
    let vis = texts.iter().filter(|t| VISION_SCRIPT.find_iter(t).count() >= 3).count();
    let garbled = !from_vision && vis >= 1;
    if garbled { debug += &format!("vision-script lines {}/{}\n", vis, texts.len()); }
    Ok(OcrResult { lines: out, garbled, debug })
}

fn marker_end(bmp: &RgbaImage, e: &Rect, share: f32) -> Option<i32> {
    let (w, h) = (bmp.width() as i32, bmp.height() as i32);
    let l = e.l.clamp(0, w - 1); let r = (e.r - 1).clamp(l, w - 1); let t = e.t.clamp(0, h - 1); let b = (e.b - 1).clamp(t, h - 1);
    let bg = px(bmp, l, t);
    let busy: Vec<bool> = (0..=(r - l)).map(|i| { let mut y = t; while y <= b { if dist(px(bmp, l + i, y), bg) > 80 { return true; } y += 1.max((b - t) / 16); } false }).collect();
    let guess = (busy.len() as f32 * share) as i32; let reach = ((busy.len() as f32 * share * 1.8) as usize).min(busy.len() - 1);
    let mut best: Option<i32> = None; let mut i = 1usize;
    while i <= reach {
        if !busy[i] && busy[i - 1] {
            let mut j = i; while j < busy.len() && !busy[j] { j += 1; }
            if j < busy.len() && j - i >= 2 && best.map_or(true, |bb| (j as i32 - guess).abs() < (bb - guess).abs()) { best = Some(j as i32); }
            i = j;
        } else { i += 1; }
    }
    best.map(|x| l + x)
}

fn bg_around(bmp: &RgbaImage, b: &Rect) -> u32 {
    let mut keys = vec![];
    for y in [b.t - 3, b.b + 2] { let mut x = b.l.max(0); while x < b.r.min(bmp.width() as i32) { keys.push(px(bmp, x, y) & 0xF8F8F8); x += 3; } }
    img::mode(keys.into_iter()).unwrap_or(0)
}

/// Detector boxes carry an unclip margin; measure the ink rows and convert to the line height the renderer expects.
fn line_box(bmp: &RgbaImage, text: &str, bx: Rect) -> Rect {
    if bx.h() < 8 || bx.w() < bx.h() { return bx; }
    if text.chars().any(|c| ('\u{0590}'..='\u{06FF}').contains(&c) || ('\u{0900}'..='\u{09FF}').contains(&c) || ('\u{0E00}'..='\u{0E7F}').contains(&c)) { return bx; }
    let bg = bg_around(bmp, &bx);
    let (w, h) = (bmp.width() as i32, bmp.height() as i32);
    let l = bx.l.clamp(0, w - 1); let r = (bx.r - 1).clamp(l, w - 1); let t = bx.t.clamp(0, h - 1); let b = (bx.b - 1).clamp(t, h - 1);
    let step = 1.max((r - l) / 300);
    let ink_row = |y: i32| { let mut n = 0; let mut x = l; while x <= r { if dist(px(bmp, x, y), bg) > 90 { n += 1; if n >= 2 { return true; } } x += step; } false };
    let rows: Vec<bool> = (0..=(b - t)).map(|k| ink_row(t + k)).collect();
    let join = 2.max((bx.h() as f32 * 0.12) as i32);
    let (mut ba, mut bb, mut a, mut last) = (-1i32, -1i32, -1i32, -1i32);
    for (k, &on) in rows.iter().enumerate() { let k = k as i32; if on {
        if a < 0 || k - last - 1 > join { a = k; }
        last = k;
        if last - a > bb - ba { ba = a; bb = last; }
    } }
    if ba < 0 { return bx; }
    let top = t + ba; let bot = t + bb; let ink = (bot - top + 1) as f32;
    if ink < 4.0 || ink > bx.h() as f32 * 0.98 { return bx; }
    let Some((tt, tb)) = crate::text::ink_bounds(text, "", 100.0) else { return bx };
    let rf = crate::render::ref_glyph(text);
    let Some((rt, rb)) = crate::text::ink_bounds(rf, "", 100.0) else { return bx };
    let (th, rh) = (tb - tt, rb - rt);
    if th <= 0.0 || rh <= 0.0 { return bx; }
    let lh = (ink * rh / th).clamp(ink * 0.6, bx.h() as f32);
    let cy = (top + bot + 1) as f32 / 2.0 - ((tt + tb) / 2.0 - (rt + rb) / 2.0) * ink / th;
    Rect::new(bx.l, (cy - lh / 2.0) as i32, bx.r, (cy + lh / 2.0) as i32)
}

const HEAD_MARKS: &str = "|丨｜";
const TAIL_MARKS: &str = "〉》>›»|丨｜";
static RE_Q: Lazy<Regex> = Lazy::new(|| Regex::new("^Q([\u{4E00}-\u{9FFF}\u{3040}-\u{30FF}\u{AC00}-\u{D7AF}])").unwrap());
static RE_LC: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[a-z] (\p{Lu})").unwrap());
static RE_HEAD: Lazy<Regex> = Lazy::new(|| Regex::new("^[、ぐくヽ`'‘,·•]+\\s*").unwrap());
static RE_DATE: Lazy<Regex> = Lazy::new(|| Regex::new("^\\d[月日号年个次点岁]").unwrap());

/// Chevrons and caret bars that OCR glues onto labels ("已关闭〉", "|暗色模式").
pub fn strip_marks(t: &str) -> String {
    let mut s: String = t.trim().to_string();
    while s.chars().count() > 1 && HEAD_MARKS.contains(s.chars().next().unwrap()) { s = s.chars().skip(1).collect::<String>().trim().to_string(); }
    while s.chars().count() > 1 && TAIL_MARKS.contains(s.chars().last().unwrap()) { let mut c: Vec<char> = s.chars().collect(); c.pop(); s = c.into_iter().collect::<String>().trim().to_string(); }
    s = RE_Q.replace(&s, "$1").to_string();
    s = RE_LC.replace(&s, "$1").to_string();
    s = RE_HEAD.replace(&s, "").to_string();
    let c: Vec<char> = s.chars().collect();
    if c.len() > 2 && c[0].is_ascii_digit() && !c[1].is_ascii_digit() && (0x4E00..=0x9FFF).contains(&(c[1] as u32)) && (0x4E00..=0x9FFF).contains(&(c[2] as u32)) && !RE_DATE.is_match(&s) {
        s = c[1..].iter().collect();
    }
    s
}

// ---- IconTrim ----
fn latin(c: char) -> bool { c.is_ascii_alphabetic() || (0xC0..=0x24F).contains(&(c as u32)) || (0x400..=0x4FF).contains(&(c as u32)) }
fn stray_head(s0: &str) -> bool {
    let s: Vec<char> = s0.trim().chars().collect(); if s.len() < 2 { return false; }
    let tok: Vec<char> = s0.trim().split(' ').next().unwrap_or("").chars().collect();
    !is_letter_or_digit(s[0]) || (s[0].is_lowercase() && s[1].is_uppercase()) || (tok.len() == 1 && s.len() > 2 && s[0].is_lowercase())
        || (tok.len() <= 2 && tok.iter().any(|&c| !is_letter_or_digit(c))) || (!latin(s[0]) && latin(s[1]) && s[1].is_uppercase())
}
fn drop_head(s0: &str) -> String {
    let s = s0.trim(); let tok = s.split(' ').next().unwrap_or("");
    if s.contains(' ') && tok.chars().count() <= 2 { s.splitn(2, ' ').nth(1).unwrap_or("").trim().to_string() }
    else { s.chars().skip(1).collect::<String>().trim_start_matches(|c: char| !is_letter_or_digit(c) && c != '(' && c != '"').to_string() }
}
const TAIL_GLYPHS: &str = "vV>xX›»oO";
fn stray_tail(s0: &str) -> bool {
    let s = s0.trim(); if s.chars().count() < 2 { return false; }
    let tok = s.rsplit(' ').next().unwrap_or("");
    (tok.chars().count() <= 2 && !tok.chars().any(is_letter_or_digit)) || (s.contains(' ') && tok.chars().count() == 1 && TAIL_GLYPHS.contains(tok))
}
fn drop_tail(s0: &str) -> String { let s = s0.trim(); match s.rfind(' ') { Some(i) => s[..i].trim().to_string(), None => s.to_string() } }

fn border_color(bmp: &RgbaImage, b: &Rect) -> u32 {
    let (w, h) = (bmp.width() as i32, bmp.height() as i32);
    let l = (b.l - 2).clamp(0, w - 1); let r = (b.r + 1).clamp(0, w - 1); let t = (b.t - 2).clamp(0, h - 1); let bt = (b.b + 1).clamp(0, h - 1);
    let step = 1.max((r - l) / 60); let mut keys = vec![]; let mut x = l;
    while x <= r { keys.push(px(bmp, x, t) & 0xF0F0F0); keys.push(px(bmp, x, bt) & 0xF0F0F0); x += step; }
    img::mode(keys.into_iter()).unwrap_or(0xFFFFFF)
}

pub fn icon_trim(bmp: &RgbaImage, text: &str, bx: Rect, pixels_only: bool) -> Option<(String, Rect)> {
    let h = bx.h();
    if h < 6 || bx.w() < h * 2 { return Some((text.to_string(), bx)); }
    let bg = border_color(bmp, &bx);
    let (w, hh) = (bmp.width() as i32, bmp.height() as i32);
    let l = bx.l.clamp(0, w - 1); let r = (bx.r - 1).clamp(l, w - 1); let t = bx.t.clamp(0, hh - 1); let b = (bx.b - 1).clamp(t, hh - 1);
    let busy: Vec<bool> = (0..=(r - l)).map(|i| { let step = 1.max((b - t) / 16); let mut y = t; while y <= b { if dist(px(bmp, l + i, y), bg) > 60 { return true; } y += step; } false }).collect();
    let mut out = bx; let mut s = text.to_string();
    let hf = h as f32;
    // leading blob
    if let Some(start) = busy.iter().position(|&x| x) {
        let mut end = start; while end + 1 < busy.len() && busy[end + 1] { end += 1; }
        let mut gap_end = end + 1; while gap_end < busy.len() && !busy[gap_end] { gap_end += 1; }
        let blob_w = (end - start + 1) as f32; let gap = (gap_end - end - 1) as f32;
        let stray = !pixels_only && stray_head(&s);
        let max_w = hf * if stray { 2.2 } else if gap >= hf * 0.5 { 2.0 } else { 1.3 };
        if gap_end < busy.len() && blob_w <= max_w && !(pixels_only && gap < hf * 0.8) && (gap >= hf * 0.4 || (stray && gap >= hf * 0.15)) {
            out.l = l + gap_end as i32; if stray { s = drop_head(&s); }
        }
    }
    // trailing blob
    if let Some(last_busy) = busy.iter().rposition(|&x| x) {
        let mut start = last_busy; while start > 0 && busy[start - 1] { start -= 1; }
        let mut gs = start as i32 - 1; while gs >= 0 && !busy[gs as usize] { gs -= 1; }
        let blob_w = (last_busy - start + 1) as f32; let gap = (start as i32 - gs - 1) as f32;
        if !(gs < 0 || l + gs < out.l + h || blob_w > hf * 1.1) {
            let stray = !pixels_only && stray_tail(&s);
            let st = s.trim().to_string(); let tok = st.rsplit(' ').next().unwrap_or("");
            let keep = (pixels_only && gap < hf * 0.8) || (!stray && st.contains(' ') && tok.chars().count() == 1 && tok.chars().next().map_or(false, is_letter));
            if !keep && (gap >= hf * 0.4 || (stray && gap >= hf * 0.15)) { out.r = l + gs + 1; if stray { s = drop_tail(&s); } }
        }
    }
    let s = s.trim().to_string();
    if pixels_only { return Some((if s.is_empty() { text.to_string() } else { s }, out)); }
    if !s.chars().any(is_letter) { return None; }
    Some((s, out))
}

pub fn ink_color(bmp: &RgbaImage, b: &Rect) -> u32 {
    let bg = border_color(bmp, b);
    let (w, h) = (bmp.width() as i32, bmp.height() as i32);
    let l = b.l.clamp(0, w - 1); let r = (b.r - 1).clamp(l, w - 1); let t = b.t.clamp(0, h - 1); let bt = (b.b - 1).clamp(t, h - 1);
    let (sx, sy) = (1.max((r - l) / 120), 1.max((bt - t) / 16));
    let mut counts: HashMap<u32, u32> = HashMap::new();
    let mut y = t; while y <= bt { let mut x = l; while x <= r { let c = px(bmp, x, y); if dist(c, bg) > 90 { *counts.entry(c & 0xE0E0E0).or_insert(0) += 1; } x += sx; } y += sy; }
    0xFF00_0000 | counts.into_iter().max_by_key(|(k, v)| (*v, *k)).map(|(k, _)| k).unwrap_or(0)
}
