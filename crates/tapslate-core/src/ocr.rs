//! PaddleOCR through ONNX Runtime: DB text detection + CTC recognition, with script recognisers for
//! Korean, Cyrillic, Thai, Arabic and Devanagari (port of the Android app's PaddleOcr.kt).
use crate::img::{is_letter, is_letter_or_digit, is_mark, Rect};
use anyhow::{anyhow, Result};
use image::{imageops::FilterType, RgbaImage};
use ort::session::{builder::GraphOptimizationLevel, Session};
use ort::value::Tensor;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Line { pub text: String, pub bx: Rect, pub score: f32, pub script: String }

pub const SCRIPTS: [&str; 5] = ["korean", "eslav", "th", "arabic", "devanagari"];

/// Which detector / main recogniser files to use (the phone's small models, or PP-OCRv6 medium).
#[derive(Clone, Debug)]
pub struct Models { pub dir: PathBuf, pub det: PathBuf, pub main: PathBuf }

impl Models {
    /// `dir` holds det.onnx, rec_main.onnx and the script models with their .txt dictionaries.
    pub fn small(dir: &Path) -> Self { Models { dir: dir.into(), det: dir.join("det.onnx"), main: dir.join("rec_main.onnx") } }
    /// PP-OCRv6 medium det/rec in `medium` (det.onnx, rec_main.onnx); dictionaries and script models from `dir`.
    pub fn medium(dir: &Path, medium: &Path) -> Self { Models { dir: dir.into(), det: medium.join("det.onnx"), main: medium.join("rec_main.onnx") } }
}

/// One ONNX Runtime session shared by every thread. ORT's `Run` is thread-safe; the Rust wrapper only takes
/// `&mut self` to tie output lifetimes to the session, so concurrent runs go through an `UnsafeCell`.
/// Sharing one session (instead of a pool of copies) keeps a single set of weights in memory.
pub struct Shared(std::cell::UnsafeCell<Session>);
unsafe impl Sync for Shared {}
unsafe impl Send for Shared {}
impl Shared {
    #[allow(clippy::mut_from_ref)]
    fn get(&self) -> &mut Session { unsafe { &mut *self.0.get() } }
}
type Sess = Arc<Shared>;

/// Session options for low memory: no CPU arena (activations go back to the allocator, and so to the OS,
/// after every run) and no memory-pattern pre-planning (it keeps per-shape buffers alive).
fn build_session(path: &Path, threads: usize) -> Result<Session> {
    use ort::execution_providers::CPUExecutionProvider;
    Ok(Session::builder()?
        .with_optimization_level(GraphOptimizationLevel::Level3)?
        .with_execution_providers([CPUExecutionProvider::default().with_arena_allocator(false).build()])?
        .with_memory_pattern(false)?
        .with_intra_threads(threads)?.with_inter_threads(1)?
        .commit_from_file(path)?)
}

fn env_num(k: &str, d: usize) -> usize { std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d) }
/// Parallel sessions for the main recogniser, threads per session, lines per batch (tunable for benchmarks).
fn cores() -> usize { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) }
/// Defaults follow the core count so small laptops (4 cores) are not oversubscribed; 6 / 8 on 8+ cores.
fn pool_n() -> usize { env_num("TAPSLATE_POOL", cores().clamp(2, 6)) }
fn det_threads() -> usize { env_num("TAPSLATE_DET_THREADS", cores().min(8)) }
fn rec_threads() -> usize { env_num("TAPSLATE_THREADS", 1) }
fn batch_n() -> usize { env_num("TAPSLATE_BATCH", 4) }

pub struct Ocr {
    models: Models,
    sessions: Mutex<HashMap<String, Sess>>,
    /// Recognitions in flight, and when the last one ended: sessions are dropped after an idle spell.
    busy: AtomicUsize,
    last_used: Mutex<Instant>,
    dicts: Mutex<HashMap<String, Arc<Vec<String>>>>,
    last_script: Mutex<Option<String>>,
    pub det_limit: u32,
    pub last_timing: Mutex<String>,
}

pub trait Cancel: Sync + Send { fn cancelled(&self) -> bool; }
impl Cancel for std::sync::atomic::AtomicBool { fn cancelled(&self) -> bool { self.load(std::sync::atomic::Ordering::Relaxed) } }
pub struct Never; impl Cancel for Never { fn cancelled(&self) -> bool { false } }

#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "cancelled") } }
impl std::error::Error for Cancelled {}
pub fn check(c: &dyn Cancel) -> Result<()> { if c.cancelled() { Err(Cancelled.into()) } else { Ok(()) } }

impl Ocr {
    pub fn new(models: Models) -> Self {
        Ocr { models, sessions: Mutex::new(HashMap::new()), busy: AtomicUsize::new(0), last_used: Mutex::new(Instant::now()), dicts: Mutex::new(HashMap::new()), last_script: Mutex::new(None), det_limit: std::env::var("TAPSLATE_DET_LIMIT").ok().and_then(|v| v.parse().ok()).unwrap_or(1600), last_timing: Mutex::new(String::new()) }
    }

    fn path(&self, name: &str) -> PathBuf {
        match name { "det" => self.models.det.clone(), "rec_main" => self.models.main.clone(), n => self.models.dir.join(format!("{n}.onnx")) }
    }

    /// The shared session of model `name`, loaded on first use.
    fn session(&self, name: &str) -> Result<Sess> {
        if let Some(s) = self.sessions.lock().unwrap().get(name) { return Ok(s.clone()); }
        let threads = if name == "det" { det_threads() } else { rec_threads() };
        let s = build_session(&self.path(name), threads).map_err(|e| anyhow!("load {name}: {e}"))?;
        let s = Arc::new(Shared(std::cell::UnsafeCell::new(s)));
        // Two threads may race to load the same model: keep whichever landed first.
        Ok(self.sessions.lock().unwrap().entry(name.into()).or_insert(s).clone())
    }

    /// Drops every loaded model when nothing has run for `idle`; returns true when something was freed.
    /// Reloading det + rec_main costs ~0.2 s on an M4, so it is done again lazily on the next scan.
    pub fn unload_if_idle(&self, idle: Duration) -> bool {
        if self.busy.load(Ordering::SeqCst) > 0 || self.last_used.lock().unwrap().elapsed() < idle { return false; }
        self.unload()
    }
    pub fn unload(&self) -> bool {
        let mut m = self.sessions.lock().unwrap();
        let had = !m.is_empty(); m.clear(); self.dicts.lock().unwrap().clear(); had
    }
    pub fn loaded(&self) -> usize { self.sessions.lock().unwrap().len() }

    fn dict(&self, name: &str) -> Result<Arc<Vec<String>>> {
        if let Some(d) = self.dicts.lock().unwrap().get(name) { return Ok(d.clone()); }
        let txt = std::fs::read_to_string(self.models.dir.join(format!("{name}.txt")))?;
        let mut v = vec![String::new()];
        // Tolerate CRLF dictionaries (git autocrlf on Windows): a stray \r would end up in every glyph.
        v.extend(txt.split('\n').map(|s| s.strip_suffix('\r').unwrap_or(s).to_string()));
        v.push(" ".into());
        let v = Arc::new(v);
        self.dicts.lock().unwrap().insert(name.into(), v.clone());
        Ok(v)
    }

    /// Loads the detector and the main recogniser ahead of a scan (script models load only when a page needs them).
    pub fn warm(&self) -> Result<()> {
        *self.last_used.lock().unwrap() = Instant::now();
        std::thread::scope(|s| {
            let a = s.spawn(|| self.session("det").map(|_| ()));
            let b = s.spawn(|| { self.dict("rec_main")?; self.session("rec_main").map(|_| ()) });
            a.join().unwrap_or(Ok(()))?; b.join().unwrap_or(Ok(()))
        })
    }

    pub fn recognize(&self, img: &RgbaImage, cancel: &dyn Cancel) -> Result<Vec<Line>> {
        struct Busy<'a>(&'a Ocr);
        impl Drop for Busy<'_> { fn drop(&mut self) { *self.0.last_used.lock().unwrap() = Instant::now(); self.0.busy.fetch_sub(1, Ordering::SeqCst); } }
        self.busy.fetch_add(1, Ordering::SeqCst);
        let _busy = Busy(self);
        self.recognize_inner(img, cancel)
    }

    fn recognize_inner(&self, img: &RgbaImage, cancel: &dyn Cancel) -> Result<Vec<Line>> {
        let t0 = Instant::now();
        let boxes = self.detect(img)?;
        check(cancel)?;
        let t1 = Instant::now();
        let ms = |a: Instant| a.elapsed().as_millis();
        let mut picked = "-".to_string(); let mut early = false; let mut reread = 0usize;
        let long: Vec<usize> = (0..boxes.len()).filter(|&i| boxes[i].w() >= boxes[i].h() * 3).collect();
        let mut by_w0 = long.clone(); by_w0.sort_by_key(|&i| boxes[i].w());
        let probe: Vec<usize> = if by_w0.len() >= 6 {
            let n = by_w0.len(); let mut p = vec![by_w0[n - 1], by_w0[n - 2], by_w0[n / 2], by_w0[n / 2 - 1]]; p.dedup(); p
        } else { vec![] };
        let mut out: Vec<Option<Line>> = vec![None; boxes.len()];
        if !probe.is_empty() {
            let clipped: Vec<Rect> = boxes.iter().enumerate().map(|(i, b)| if probe.contains(&i) { clip(b) } else { *b }).collect();
            let pr = self.rec(img, &probe.iter().map(|&i| clipped[i]).collect::<Vec<_>>(), "main")?;
            let pq: Vec<f64> = (0..probe.len()).map(|k| quality(&pr[k].0, pr[k].1, &clipped[probe[k]])).collect();
            let bad_k: Vec<usize> = (0..probe.len()).filter(|&k| looks_bad(&pr[k].0, pr[k].1, &clipped[probe[k]]) || pq[k] < 0.6).collect();
            if bad_k.len() >= 2 {
                check(cancel)?;
                let avg = bad_k.iter().map(|&k| pq[k]).sum::<f64>() / bad_k.len() as f64;
                if let Some(best) = self.pick_script(img, &clipped, &bad_k.iter().map(|&k| probe[k]).collect::<Vec<_>>(), avg)? {
                    early = true; picked = best.clone();
                    let sr = self.rec(img, &boxes, &best)?;
                    let mut weak = vec![];
                    for i in 0..boxes.len() {
                        let qs = quality(&sr[i].0, sr[i].1, &boxes[i]);
                        out[i] = Some(Line { text: sr[i].0.clone(), bx: boxes[i], score: sr[i].1, script: best.clone() });
                        let t = &sr[i].0;
                        if qs < 0.9 && (t.trim().is_empty() || (boxes[i].w() as f32 >= boxes[i].h() as f32 * 1.6 && t.chars().any(is_letter))) { weak.push(i); }
                    }
                    reread = weak.len();
                    check(cancel)?;
                    let mr = self.rec(img, &weak.iter().map(|&i| boxes[i]).collect::<Vec<_>>(), "main")?;
                    for (k, &i) in weak.iter().enumerate() {
                        let qm = quality(&mr[k].0, mr[k].1, &boxes[i]); let cur = out[i].as_ref().unwrap();
                        if qm > quality(&cur.text, cur.score, &boxes[i]) + 0.03 { out[i] = Some(Line { text: mr[k].0.clone(), bx: boxes[i], score: mr[k].1, script: "main".into() }); }
                    }
                }
            }
        }
        if !early {
            let todo: Vec<usize> = (0..boxes.len()).filter(|&i| out[i].is_none()).collect();
            let main = self.rec(img, &todo.iter().map(|&i| boxes[i]).collect::<Vec<_>>(), "main")?;
            for (k, &i) in todo.iter().enumerate() { out[i] = Some(Line { text: main[k].0.clone(), bx: boxes[i], score: main[k].1, script: "main".into() }); }
        }
        let t2 = Instant::now();
        let mut res: Vec<Line> = out.into_iter().map(|l| l.unwrap()).collect();
        if !early {
            let bad: Vec<usize> = (0..res.len()).filter(|&i| looks_bad(&res[i].text, res[i].score, &res[i].bx)).collect();
            let bad_long: Vec<usize> = long.iter().copied().filter(|i| bad.contains(i)).collect();
            if bad_long.len() >= 3 && bad_long.len() as f32 >= long.len() as f32 * 0.1 {
                check(cancel)?;
                let mut by_w = bad_long.clone(); by_w.sort_by_key(|&i| boxes[i].w());
                let mut sample = vec![by_w[by_w.len() / 2], *by_w.last().unwrap()]; sample.dedup();
                let avg = sample.iter().map(|&i| quality(&res[i].text, res[i].score, &boxes[i])).sum::<f64>() / sample.len() as f64;
                if let Some(best) = self.pick_script(img, &boxes, &sample, avg)? {
                    picked = best.clone();
                    let cand: Vec<usize> = (0..res.len()).filter(|&i| bad.contains(&i) || short_for(&res[i].text, &boxes[i])
                        || (res[i].text.chars().any(is_letter) && quality(&res[i].text, res[i].score, &boxes[i]) < 0.95)).collect();
                    reread = cand.len();
                    let r = self.rec(img, &cand.iter().map(|&i| boxes[i]).collect::<Vec<_>>(), &best)?;
                    for (k, &i) in cand.iter().enumerate() {
                        let qs = quality(&r[k].0, r[k].1, &boxes[i]); let qm = quality(&res[i].text, res[i].score, &boxes[i]);
                        if qs > qm + if bad.contains(&i) { 0.0 } else { 0.03 } { res[i] = Line { text: r[k].0.clone(), bx: boxes[i], score: r[k].1, script: best.clone() }; }
                    }
                }
            }
        }
        let run_us = RUN_US.swap(0, std::sync::atomic::Ordering::Relaxed);
        *self.last_timing.lock().unwrap() = format!("recrun_sum={}ms det={}ms rec={}ms script[{}{}]={}ms reread={} boxes={}",
            run_us / 1000, (t1 - t0).as_millis(), (t2 - t1).as_millis(), picked, if early { ",early" } else { "" }, ms(t2), reread, boxes.len());
        Ok(res)
    }

    fn pick_script(&self, img: &RgbaImage, boxes: &[Rect], sample: &[usize], main_score: f64) -> Result<Option<String>> {
        let mut order: Vec<String> = vec![];
        if let Some(s) = self.last_script.lock().unwrap().clone() { order.push(s); }
        for s in SCRIPTS { if !order.iter().any(|o| o == s) { order.push(s.into()); } }
        let sb: Vec<Rect> = sample.iter().map(|&i| boxes[i]).collect();
        let scores: Vec<f64> = std::thread::scope(|sc| {
            let hs: Vec<_> = order.iter().map(|s| { let sb = &sb; sc.spawn(move || {
                self.rec(img, sb, s).map(|r| r.iter().enumerate().map(|(k, (t, p))| quality(t, *p, &sb[k])).sum::<f64>() / sb.len().max(1) as f64).unwrap_or(0.0)
            }) }).collect();
            hs.into_iter().map(|h| h.join().unwrap_or(0.0)).collect()
        });
        let mut best = None; let mut best_score = main_score + 0.1;
        for (k, s) in order.iter().enumerate() { if scores[k] > best_score { best = Some(s.clone()); best_score = scores[k]; } }
        if let Some(b) = &best { *self.last_script.lock().unwrap() = Some(b.clone()); }
        Ok(best)
    }

    // ---- detection (DB) ----
    fn detect(&self, img: &RgbaImage) -> Result<Vec<Rect>> {
        let (W, H) = (img.width() as i32, img.height() as i32);
        let s = (self.det_limit as f32 / W.max(H) as f32).min(1.0);
        let w = 32.max(((W as f32 * s / 32.0).round() as i32) * 32) as u32; let h = 32.max(((H as f32 * s / 32.0).round() as i32) * 32) as u32;
        let small = image::imageops::resize(img, w, h, FilterType::Triangle);
        let plane = (w * h) as usize;
        let mut arr = vec![0f32; 3 * plane];
        for (i, p) in small.pixels().enumerate() {
            let [r, g, b, _] = p.0;
            arr[i] = ((b as f32 / 255.0) - 0.485) / 0.229;
            arr[plane + i] = ((g as f32 / 255.0) - 0.456) / 0.224;
            arr[2 * plane + i] = ((r as f32 / 255.0) - 0.406) / 0.225;
        }
        let prob: Vec<f32> = {
            let sess = self.session("det")?; let sess = sess.get();
            let x = Tensor::from_array(([1usize, 3, h as usize, w as usize], arr))?;
            let out = sess.run(ort::inputs!["x" => x])?;
            let (_, d) = out[0].try_extract_tensor::<f32>()?; d.to_vec()
        };
        let (w, h) = (w as i32, h as i32);
        let mut label = vec![0i32; plane]; let mut stack: Vec<usize> = Vec::with_capacity(4096);
        let mut out = vec![]; let mut id = 0;
        for start in 0..plane {
            if label[start] != 0 || prob[start] <= 0.2 { continue; }
            id += 1; stack.clear(); stack.push(start); label[start] = id;
            let (mut x0, mut x1, mut y0, mut y1) = (w, -1, h, -1); let mut area = 0i32; let mut sum = 0f64;
            while let Some(p) = stack.pop() {
                let x = p as i32 % w; let y = p as i32 / w;
                area += 1; sum += prob[p] as f64;
                x0 = x0.min(x); x1 = x1.max(x); y0 = y0.min(y); y1 = y1.max(y);
                let mut push = |q: usize| { if label[q] == 0 && prob[q] > 0.2 { label[q] = id; stack.push(q); } };
                if x > 0 { push(p - 1); } if x < w - 1 { push(p + 1); }
                if y > 0 { push(p - w as usize); } if y < h - 1 { push(p + w as usize); }
            }
            let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
            if bw.min(bh) < 3 || sum / (area as f64) < 0.45 { continue; }
            let d = area as f32 * 1.4 / (2.0 * (bw + bh) as f32);
            let (sx, sy) = (W as f32 / w as f32, H as f32 / h as f32);
            let r = Rect::new((((x0 as f32 - d) * sx) as i32).max(0), (((y0 as f32 - d) * sy) as i32).max(0),
                (((x1 as f32 + 1.0 + d) * sx) as i32).min(W), (((y1 as f32 + 1.0 + d) * sy) as i32).min(H));
            if r.w() > 1 && r.h() > 1 { out.push(r); }
        }
        out.sort_by_key(|r| (r.t / 10, r.l));
        Ok(out)
    }

    // ---- recognition (CTC) ----
    fn rec(&self, img: &RgbaImage, boxes: &[Rect], model: &str) -> Result<Vec<(String, f32)>> {
        if boxes.is_empty() { return Ok(vec![]); }
        let name = format!("rec_{model}");
        let sess = self.session(&name)?; let chars = self.dict(if model == "main" { "rec_main" } else { &name })?;
        let crops: Vec<RgbaImage> = boxes.iter().map(|b| {
            let cw = b.w().max(1); let ch = b.h().max(1);
            let nw = ((48.0 * cw as f64 / ch as f64).ceil() as u32).clamp(1, 3200);
            let c = crate::img::crop(img, *b);
            image::imageops::resize(&c, nw, 48, FilterType::Triangle)
        }).collect();
        let mut order: Vec<usize> = (0..crops.len()).collect(); order.sort_by_key(|&i| crops[i].width());
        let batches: Vec<Vec<usize>> = order.chunks(batch_n()).map(|c| c.to_vec()).collect();
        let pool = pool_n().min(batches.len()).max(1);
        // Worker threads share the one session (concurrent Run calls), so weights are held once.
        let sessions: Vec<Sess> = vec![sess; pool];
        let results: Vec<Result<Vec<(usize, (String, f32))>>> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..sessions.len()).map(|k| { let (crops, batches, chars, sess) = (&crops, &batches, &chars, sessions[k].clone()); let n = sessions.len(); sc.spawn(move || -> Result<Vec<(usize, (String, f32))>> {
                let mut out = vec![];
                for idx in batches.iter().skip(k).step_by(n) { out.extend(run_batch(&sess, crops, idx, chars)?); }
                Ok(out)
            }) }).collect();
            hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(anyhow!("rec thread")))).collect()
        });
        let mut res = vec![(String::new(), 0f32); crops.len()];
        for r in results { for (i, v) in r? { res[i] = v; } }
        Ok(res)
    }
}

pub static RUN_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn run_batch(sess: &Sess, crops: &[RgbaImage], idx: &[usize], chars: &[String]) -> Result<Vec<(usize, (String, f32))>> {
    let mw = idx.iter().map(|&i| crops[i].width()).max().unwrap() as usize;
    let plane = 48 * mw;
    let mut arr = vec![0f32; idx.len() * 3 * plane];
    for (j, &i) in idx.iter().enumerate() {
        let c = &crops[i]; let cw = c.width() as usize; let base = j * 3 * plane;
        for y in 0..48usize { for x in 0..cw {
            let p = c.get_pixel(x as u32, y as u32).0; let o = y * mw + x;
            arr[base + o] = p[2] as f32 / 127.5 - 1.0;
            arr[base + plane + o] = p[1] as f32 / 127.5 - 1.0;
            arr[base + 2 * plane + o] = p[0] as f32 / 127.5 - 1.0;
        } }
    }
    let x = Tensor::from_array(([idx.len(), 3, 48, mw], arr))?;
    let s = sess.get();
    let t = Instant::now();
    let out = s.run(ort::inputs!["x" => x])?;
    RUN_US.fetch_add(t.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
    let (shape, fb) = out[0].try_extract_tensor::<f32>()?;
    let (t_n, c_n) = (shape[1] as usize, shape[2] as usize);
    let mut res = vec![];
    for (j, &i) in idx.iter().enumerate() {
        let mut sb = String::new(); let mut sc = 0f64; let mut n = 0; let mut prev = usize::MAX;
        for tt in 0..t_n {
            let off = (j * t_n + tt) * c_n;
            let row = &fb[off..off + c_n];
            let (mut bi, mut bv) = (0usize, f32::MIN);
            for (c, &v) in row.iter().enumerate() { if v > bv { bv = v; bi = c; } }
            if bi != 0 && bi != prev && bi < chars.len() { sb.push_str(&chars[bi]); sc += bv as f64; n += 1; }
            prev = bi;
        }
        res.push((i, (sb, if n > 0 { (sc / n as f64) as f32 } else { 0.0 })));
    }
    Ok(res)
}

fn clip(b: &Rect) -> Rect { Rect::new(b.l, b.t, b.r.min(b.l + b.h() * 10), b.b) }

fn looks_bad(text: &str, score: f32, bx: &Rect) -> bool {
    let t = text.trim();
    if t.is_empty() { return bx.w() > bx.h() * 2; }
    let len = t.chars().count();
    let letters = t.chars().filter(|&c| is_letter_or_digit(c)).count();
    score < 0.6 || (letters as f32) < len as f32 * 0.5 || (text.chars().filter(|&c| c == ' ').count() > len / 3 && len > 4)
}

fn short_for(text: &str, bx: &Rect) -> bool {
    let chars = text.chars().filter(|c| !c.is_whitespace()).count();
    (chars as f64) < bx.w() as f64 / bx.h().max(1) as f64 * 0.6
}

pub fn quality(text: &str, score: f32, bx: &Rect) -> f64 {
    let t = text.trim(); if t.is_empty() { return 0.0; }
    let chars = t.chars().filter(|c| !c.is_whitespace()).count();
    let good = t.chars().filter(|&c| is_letter_or_digit(c) || is_mark(c)).count() as f64 / chars.max(1) as f64;
    let expect = bx.w() as f64 / bx.h().max(1) as f64 * 0.6;
    let cover = (chars as f64 / expect.max(1.0)).min(1.0);
    score as f64 * good * cover
}
