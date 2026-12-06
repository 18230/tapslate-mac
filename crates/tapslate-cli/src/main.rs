//! Headless test harness: tapslate-cli <in.png> <out.png|-> [--rect x,y,w,h] [--lang zh-Hans] [--models DIR]
//! [--medium DIR] [--ocr-only] [--bench N] [--debug]. LLM config comes from --llm FILE (key=value with
//! baseUrl/apiKey/model), default ~/.screentranslator/llm.properties. Prints timings.
use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use tapslate_core::{image, img::Rect, llm::LlmConfig, ocr::{Models, Never, Ocr}, pipeline};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut pos = vec![]; let mut rect = None; let mut lang = "zh-Hans".to_string();
    let mut models = PathBuf::from("models/ocr"); let mut medium: Option<PathBuf> = None;
    let mut ocr_only = false; let mut bench = 0usize; let mut debug = false; let mut hold = 0u64;
    let mut llm_file = PathBuf::from(std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default()).join(".screentranslator/llm.properties");
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let mut next = || { i += 1; args.get(i).cloned().unwrap_or_default() };
        match a.as_str() {
            "--rect" => {
                let raw = next();
                let v: Vec<i32> = raw.split(',').filter_map(|s| s.trim().parse().ok()).collect();
                if v.len() != 4 { bail!("--rect expects x,y,w,h (got {raw:?})"); }
                rect = Some(Rect::new(v[0], v[1], v[0] + v[2], v[1] + v[3]));
            }
            "--lang" => lang = next(), "--models" => models = next().into(), "--medium" => medium = Some(next().into()),
            "--llm" => llm_file = next().into(), "--ocr-only" => ocr_only = true, "--bench" => bench = next().parse()?, "--debug" => debug = true, "--hold" => hold = next().parse()?,
            _ => pos.push(a.clone()),
        }
        i += 1;
    }
    if pos.len() < 2 { bail!("usage: tapslate-cli <in.png> <out.png|-> [--rect x,y,w,h] [--lang zh-Hans] [--ocr-only] [--bench N]"); }
    let mut src = image::open(&pos[0]).with_context(|| pos[0].clone())?.to_rgba8();
    if let Some(r) = rect { src = tapslate_core::img::crop(&src, r); }
    let m = match &medium { Some(d) => Models::medium(&models, d), None => Models::small(&models) };
    let ocr = Ocr::new(m);
    let t = std::time::Instant::now(); ocr.warm()?; tapslate_core::text::warm();
    eprintln!("warm {} ms (models{})", t.elapsed().as_millis(), if medium.is_some() { " medium" } else { " small" });
    if ocr_only || bench > 0 {
        let n = bench.max(1); let mut times = vec![];
        let mut last = None;
        for _ in 0..n { let t = std::time::Instant::now(); let r = pipeline::ocr_paras(&ocr, &src, &Never)?; times.push(t.elapsed().as_millis()); last = Some(r); }
        let (paras, garbled, dbg) = last.unwrap();
        times.sort();
        println!("{{\"img\":\"{}\",\"size\":\"{}x{}\",\"ocr_ms_median\":{},\"ocr_ms_min\":{},\"paras\":{},\"vision\":{}}}", pos[0], src.width(), src.height(), times[times.len() / 2], times[0], paras.len(), garbled);
        if debug { eprintln!("{dbg}"); for p in &paras { eprintln!("P {} {}", p.bx().short(), p.text()); } }
        hold_after(&ocr, hold);
        return Ok(());
    }
    let cfg = LlmConfig::from_properties(&llm_file).context("LLM config file")?;
    let t = std::time::Instant::now();
    let out = pipeline::translate(&ocr, &src, &lang, &cfg, &Never)?;
    let total = t.elapsed().as_millis();
    if pos[1] != "-" {
        if pos[1].ends_with(".jpg") { tapslate_core::image::DynamicImage::ImageRgba8(out.image.clone()).to_rgb8().save(&pos[1])?; } else { out.image.save(&pos[1])?; }
    }
    println!("{{\"img\":\"{}\",\"size\":\"{}x{}\",\"ocr_ms\":{},\"llm_ms\":{},\"render_ms\":{},\"total_ms\":{},\"paras\":{},\"vision\":{}}}",
        pos[0], src.width(), src.height(), out.ocr_ms, out.llm_ms, out.render_ms, total, out.items.len(), out.vision);
    if debug { eprintln!("{}", out.debug); }
    drop(out);
    hold_after(&ocr, hold);
    Ok(())
}

/// Memory checks: drop every OCR session (as the app does after an idle minute) and wait so an outside
/// tool (footprint / Task Manager) can read the process.
fn hold_after(ocr: &Ocr, secs: u64) {
    if secs == 0 { return; }
    ocr.unload();
    eprintln!("unloaded; holding {secs} s");
    std::thread::sleep(std::time::Duration::from_secs(secs));
}
