//! Lines → paragraphs (port of LayoutGrouper.kt).
use crate::engine::OcrLine;
use crate::img::{is_cjk, Rect};

#[derive(Clone, Debug)]
pub struct Para { pub lines: Vec<OcrLine>, pub read_text: Option<String>, pub reflow_left: Option<i32> }

impl Para {
    pub fn bx(&self) -> Rect { self.lines.iter().skip(1).fold(self.lines[0].bx, |a, l| a.union(&l.bx)) }
    pub fn line_height(&self) -> i32 { let mut h: Vec<i32> = self.lines.iter().map(|l| l.bx.h()).collect(); h.sort(); h[self.lines.len() / 2] }
    pub fn text(&self) -> String { join(&self.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>()) }
}

/// Joins wrapped lines: no space between CJK, de-hyphenates Latin words, single space otherwise.
pub fn join(lines: &[&str]) -> String {
    let mut sb = String::new();
    for raw in lines {
        let l = raw.trim(); if l.is_empty() { continue; }
        if sb.is_empty() { sb.push_str(l); continue; }
        let prev = sb.chars().last().unwrap(); let next = l.chars().next().unwrap();
        let prev2 = sb.chars().rev().nth(1);
        if prev == '-' && prev2.map_or(false, |c| c.is_alphabetic()) && next.is_lowercase() { sb.pop(); sb.push_str(l); }
        else if is_cjk(prev) || is_cjk(next) { sb.push_str(l); }
        else { sb.push(' '); sb.push_str(l); }
    }
    sb
}

pub fn is_rtl(t: &str) -> bool {
    let r = t.chars().filter(|&c| ('\u{0590}'..='\u{08FF}').contains(&c) || ('\u{FB1D}'..='\u{FDFF}').contains(&c) || ('\u{FE70}'..='\u{FEFF}').contains(&c)).count();
    r * 2 > t.chars().filter(|c| c.is_alphabetic()).count()
}

fn ch(c: u32, s: u32) -> i32 { ((c >> s) & 0xFF) as i32 }
fn ink_dist(a: u32, b: u32) -> i32 { (ch(a, 16) - ch(b, 16)).abs() + (ch(a, 8) - ch(b, 8)).abs() + (ch(a, 0) - ch(b, 0)).abs() }
fn lum(c: u32) -> f32 { 0.3 * ch(c, 16) as f32 + 0.59 * ch(c, 8) as f32 + 0.11 * ch(c, 0) as f32 }

pub fn group(lines: &[OcrLine], geometric: bool) -> Vec<Para> {
    let mut paras: Vec<Para> = vec![];
    let mut sorted = lines.to_vec(); sorted.sort_by_key(|l| (l.bx.t, l.bx.l));
    for l in sorted {
        let target = (0..paras.len()).filter(|&i| if geometric { continues_geo(&paras[i], &l) } else { continues(&paras[i], &l) })
            .min_by_key(|&i| l.bx.t - paras[i].lines.last().unwrap().bx.b);
        match target { Some(i) => paras[i].lines.push(l), None => paras.push(Para { lines: vec![l], read_text: None, reflow_left: None }) }
    }
    paras.sort_by_key(|p| { let b = p.bx(); (b.t / 8, b.l) });
    paras
}

fn continues_geo(p: &Para, l: &OcrLine) -> bool {
    let prev = p.lines.last().unwrap(); let h = p.line_height() as f32;
    let ratio = l.bx.h() as f32 / h;
    if !(0.55..=1.8).contains(&ratio) { return false; }
    let gap = (l.bx.t - prev.bx.b) as f32;
    if gap > 1.2 * h || gap < -0.35 * h { return false; }
    let pb = p.bx();
    let rtl = is_rtl(&l.text) || is_rtl(&prev.text);
    if rtl { if ((l.bx.r - pb.r).abs() as f32) > 0.9 * h { return false; } }
    else if ((l.bx.l - pb.l).abs() as f32) > 0.9 * h { return false; }
    if prev.ink != 0 && l.ink != 0 && (lum(prev.ink) - lum(l.ink)).abs() > 70.0 && (ratio < 0.95 || (l.bx.h() as f32 > 1.05 * prev.bx.h() as f32 && lum(l.ink) > lum(prev.ink))) { return false; }
    if (prev.bx.w() as f32) < 6.0 * h { return false; }
    prev.bx.w() as f32 >= 0.55 * pb.w().max(l.bx.w()) as f32
}

fn continues(p: &Para, l: &OcrLine) -> bool {
    let prev = p.lines.last().unwrap();
    let h = prev.bx.h() as f32;
    let ratio = l.bx.h() as f32 / h;
    let tight = ((l.bx.t - prev.bx.b) as f32) < 0.6 * h && ((l.bx.l - prev.bx.l).abs() as f32) < 0.5 * h && prev.bx.w() as f32 > 10.0 * h;
    if ratio < 0.84 || (ratio > 1.2 && !(tight && ratio < 1.45)) { return false; }
    let Some(first) = l.text.chars().next() else { return false };
    let lower = first.is_lowercase();
    let run_on = lower && ((l.bx.l - prev.bx.l).abs() as f32) < 0.5 * h && ((l.bx.t - prev.bx.b) as f32) < 1.0 * h && prev.bx.w() as f32 > 8.0 * h;
    if !run_on && prev.ink != 0 && l.ink != 0 && ink_dist(prev.ink, l.ink) > 90 && (ratio < 0.94 || ratio > 1.06) { return false; }
    let gap = (l.bx.t - prev.bx.b) as f32;
    if gap > (if lower { 1.4 } else { 1.1 }) * h || gap < -0.3 * h { return false; }
    let pb = p.bx();
    let dl = (l.bx.l - pb.l) as f32;
    if dl.abs() > 1.2 * h && !(lower && dl > 0.0 && dl < 4.0 * h) { return false; }
    if l.bx.r as f32 > pb.r as f32 + 2.0 * h && p.lines.len() > 1 { return false; }
    if (prev.bx.w() as f32) < 6.0 * h { return false; }
    if p.lines.len() > 1 && (prev.bx.r as f32) < pb.r as f32 - 2.5 * h { return false; }
    let Some(end) = prev.text.chars().last() else { return false };
    if matches!(end, '.' | '。' | ':' | '：') && first.is_uppercase() && (prev.bx.r as f32) < pb.r as f32 - 1.5 * h { return false; }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_handles_cjk_hyphen_and_latin() {
        assert_eq!(join(&["你好", "世界"]), "你好世界");
        assert_eq!(join(&["trans-", "lation"]), "translation");
        assert_eq!(join(&["Hello", "world"]), "Hello world");
    }

    #[test]
    fn rtl_detection() {
        assert!(is_rtl("مرحبا بالعالم"));
        assert!(!is_rtl("Hello world"));
    }
}
