//! OCR → paragraphs → one LLM call with context → translations typeset in place (port of LlmOverlayProvider.kt).
use crate::engine;
use crate::layout::{self, Para};
use crate::llm::{self, LlmConfig};
use crate::ocr::{check, Cancel, Ocr};
use anyhow::Result;
use image::RgbaImage;
use once_cell::sync::Lazy;
use regex::Regex;
use std::time::Instant;

pub struct Output {
    pub image: RgbaImage,
    /// Source and translation of each paragraph in reading order.
    pub items: Vec<(String, String)>,
    pub ocr_ms: u128, pub llm_ms: u128, pub render_ms: u128,
    pub vision: bool,
    pub debug: String,
}

#[derive(Debug)]
pub struct NoText;
impl std::fmt::Display for NoText { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("no_text") } }
impl std::error::Error for NoText {}

/// OCR only (for benchmarks and debugging).
pub fn ocr_paras(ocr: &Ocr, src: &RgbaImage, cancel: &dyn Cancel) -> Result<(Vec<Para>, bool, String)> {
    let r = engine::recognize(ocr, src, cancel)?;
    let lines: Vec<_> = r.lines.into_iter().filter(|l| r.garbled || l.text.chars().any(crate::img::is_letter)).collect();
    Ok((layout::group(&lines, r.garbled), r.garbled, r.debug))
}

static CHROME: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[\s>›»•●·→<‹«]+|[\s>›»•●·→<‹«]+$").unwrap());

pub fn translate(ocr: &Ocr, src: &RgbaImage, target: &str, cfg: &LlmConfig, cancel: &dyn Cancel) -> Result<Output> {
    let t0 = Instant::now();
    let (mut paras, garbled, mut debug) = ocr_paras(ocr, src, cancel)?;
    check(cancel)?;
    if paras.is_empty() { return Err(NoText.into()); }
    let ocr_ms = t0.elapsed().as_millis();
    let t1 = Instant::now();
    let vision = if garbled { Some(llm::vision(src, &paras.iter().map(|p| p.bx()).collect::<Vec<_>>())) } else { None };
    let cjk_target = target.starts_with("zh") || target.starts_with("ja") || target.starts_with("ko");
    let limits: Vec<usize> = paras.iter().map(|p| {
        let t = p.text();
        if p.lines.len() != 1 || t.chars().count() > 80 { 0 } else {
            let lh = p.lines[0].bx.h().max(8) as f32;
            let room = (p.bx().w() as f32 * 1.4).min(src.width() as f32 * 0.98 - p.bx().l as f32);
            ((room / (lh * if cjk_target { 0.95 } else { 0.5 })) as usize).max(2)
        }
    }).collect();
    let texts: Vec<String> = paras.iter().map(|p| p.text()).collect();
    let tr = llm::translate(&texts, llm::english_name_of(target), cfg, vision.as_ref(), Some(&limits), cancel)?;
    let llm_ms = t1.elapsed().as_millis();
    let translations: Vec<String> = if vision.is_none() { tr.texts.clone() } else {
        fix_dollar(&tr.texts.iter().map(|t| CHROME.replace_all(t, "").to_string()).collect::<Vec<_>>(), &texts, &tr.sources)
    };
    if vision.is_some() { for (i, p) in paras.iter_mut().enumerate() { if let Some(s) = tr.sources.get(i) { if !s.trim().is_empty() { p.read_text = Some(s.clone()); } } } }
    check(cancel)?;
    let t2 = Instant::now();
    let r = crate::render::render(src, &mut paras, &translations, target);
    let render_ms = t2.elapsed().as_millis();
    for (i, p) in paras.iter().enumerate() { debug += &format!("P {} [{}] -> [{}]\n", p.bx().short(), p.read_text.clone().unwrap_or_else(|| p.text()), translations.get(i).cloned().unwrap_or_default()); }
    debug += &r.log.join("\n");
    let items = paras.iter().enumerate().map(|(i, p)| (p.read_text.clone().unwrap_or_else(|| p.text()), translations.get(i).cloned().unwrap_or_default())).collect();
    Ok(Output { image: r.image, items, ocr_ms, llm_ms, render_ms, vision: garbled, debug })
}

/// "$BTC" read from a small strip as "SBTC": restore the dollar sign when "BTC" stands alone elsewhere.
fn fix_dollar(ts: &[String], ocr: &[String], sources: &[String]) -> Vec<String> {
    let word = Regex::new(r"[A-Z][A-Z0-9]{1,9}").unwrap();
    let words = |l: &[&String]| -> std::collections::HashSet<String> { l.iter().flat_map(|t| word.find_iter(t).map(|m| m.as_str().to_string()).collect::<Vec<_>>()).collect() };
    let ocr_words = words(&ocr.iter().collect::<Vec<_>>());
    let all = words(&ocr.iter().chain(ts.iter()).chain(sources.iter()).collect::<Vec<_>>());
    let bad = Regex::new(r"(^|[^A-Za-z$])S([A-Z][A-Z0-9]{1,9})\b").unwrap();
    ts.iter().map(|t| bad.replace_all(t, |c: &regex::Captures| {
        let w = &c[2]; let whole = format!("S{w}");
        if all.contains(w) && !ocr_words.contains(&whole) { format!("{}${}", &c[1], w) } else { c[0].to_string() }
    }).to_string()).collect()
}
