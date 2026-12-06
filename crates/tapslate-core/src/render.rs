//! Draws translations back over the image (port of OverlayRenderer.kt): erase each paragraph with its own
//! background colour, then typeset the translation in the same box with matching colour, weight, alignment and
//! pitch; one size per text style; shrink-to-fit; RTL sources reflow from their column's left edge.
use crate::img::{self, dist, is_cjk, lum, px, Rect, RectF};
use crate::layout::{is_rtl, Para};
use crate::text::{self, Al, Laid};
use image::RgbaImage;
use std::collections::{HashMap, HashSet};

struct Plan { fill: RectF, uniform: bool, bg: u32, fg: u32, laid: Laid, x: f32, y: f32, radius: f32, size: f32 }

pub struct Rendered { pub image: RgbaImage, pub log: Vec<String> }

struct Ctx<'a> { src: &'a RgbaImage, lang: &'a str, ink_median: f32, log: Vec<String> }

fn core_height(src: &RgbaImage, b: &Rect, bg: u32) -> i32 {
    let (w, h) = (src.width() as i32, src.height() as i32);
    let t = b.t.clamp(0, h - 1); let bt = (b.b - 1).clamp(t, h - 1); let l = b.l.clamp(0, w - 1); let r = (b.r - 1).clamp(l, w - 1);
    let step = 1.max((r - l) / 200);
    let cnt: Vec<i32> = (0..=(bt - t)).map(|i| { let mut n = 0; let mut x = l; while x <= r { if dist(px(src, x, t + i), bg) > 70 { n += 1; } x += step; } n }).collect();
    let peak = *cnt.iter().max().unwrap_or(&0); if peak == 0 { return 0; }
    let rows: Vec<usize> = (0..cnt.len()).filter(|&i| cnt[i] as f32 >= peak as f32 * 0.45).collect();
    (rows.last().unwrap() - rows.first().unwrap() + 1) as i32
}

fn core_sample(t: &str) -> Option<&'static str> {
    let any = |a: char, b: char| t.chars().any(|c| (a..=b).contains(&c));
    if any('\u{0E00}', '\u{0E7F}') { Some("กนบ") } else if any('\u{0400}', '\u{04FF}') { Some("аон") }
    else if any('\u{0370}', '\u{03FF}') { Some("αον") } else if any('\u{0900}', '\u{097F}') { Some("कनब") } else { None }
}

/// A glyph whose height matches what OCR measures as a line in that script.
pub fn ref_glyph(t: &str) -> &'static str {
    let any = |a: char, b: char| t.chars().any(|c| (a..=b).contains(&c));
    if any('\u{AC00}', '\u{D7AF}') { "한" }
    else if t.chars().any(is_cjk) { "国" }
    else if any('\u{0E00}', '\u{0E7F}') {
        let above = t.chars().any(|c| "\u{0E31}\u{0E34}\u{0E35}\u{0E36}\u{0E37}\u{0E47}\u{0E48}\u{0E49}\u{0E4A}\u{0E4B}\u{0E4C}".contains(c));
        let below = t.chars().any(|c| "\u{0E38}\u{0E39}\u{0E3A}\u{0E0E}\u{0E0F}\u{0E24}\u{0E26}".contains(c));
        match (above, below) { (true, true) => "ที่ญุ", (true, false) => "ที่", (false, true) => "กุ", _ => "กา" }
    }
    else if any('\u{0900}', '\u{097F}') { "कि" } else if any('\u{0980}', '\u{09FF}') { "কি" }
    else if any('\u{0600}', '\u{06FF}') { "بلج" } else if any('\u{0590}', '\u{05FF}') { "של" } else { "Hg" }
}

fn ink_h(s: &str, lang: &str) -> f32 { text::ink_bounds(s, lang, 100.0).map(|(a, b)| b - a).unwrap_or(0.0) }

pub fn render(src: &RgbaImage, paras: &mut [Para], translations: &[String], lang: &str) -> Rendered {
    let mut out = src.clone();
    snap_columns(paras);
    for p in paras.iter_mut() { p.reflow_left = None; }
    let flow: Vec<usize> = (0..paras.len()).filter(|&i| {
        let t = translations.get(i).map(|s| s.as_str()).unwrap_or("");
        is_rtl(paras[i].read_text.as_deref().unwrap_or(&paras[i].text())) && !t.trim().is_empty() && !is_rtl(t)
    }).collect();
    let mut seen = HashSet::new();
    for &start in &flow {
        if !seen.insert(start) { continue; }
        let mut col = vec![start]; let mut k = 0;
        while k < col.len() {
            let p = paras[col[k]].bx(); let h = paras[col[k]].line_height(); k += 1;
            for &j in &flow { if !seen.contains(&j) {
                let q = paras[j].bx();
                if (q.r - p.r).abs() <= h * 3 && q.t - p.b < h * 4 && p.t - q.b < h * 4 { seen.insert(j); col.push(j); }
            } }
        }
        let left = col.iter().map(|&i| paras[i].bx().l).min().unwrap();
        if col.len() == 1 && paras[start].lines.len() < 2 { continue; }
        for &i in &col { paras[i].reflow_left = Some(left); }
    }
    let mut cx = Ctx { src, lang, ink_median: 0.0, log: vec![] };
    let metrics: Vec<(f32, usize)> = paras.iter().map(|p| measure(src, p)).collect();
    let fgs: Vec<(u32, f32)> = paras.iter().map(|p| foreground(src, p, background(src, &RectF::from(&p.bx())).0)).collect();
    let ink_colors: Vec<u32> = fgs.iter().map(|f| f.0).collect();
    cx.ink_median = if paras.len() >= 4 || paras.iter().any(|p| p.read_text.is_some()) { let mut v: Vec<f32> = fgs.iter().map(|f| f.1).collect(); v.sort_by(|a, b| a.partial_cmp(b).unwrap()); v[v.len() / 2] } else { 0.0 };
    let norm = harmonized_line_heights(&metrics.iter().map(|m| m.0).collect::<Vec<_>>(), paras, &ink_colors);
    let paras: &[Para] = paras;
    let plan_of = |cx: &mut Ctx, i: usize, cap: f32, floor: f32| -> Option<Plan> {
        let t = translations.get(i).map(|s| s.trim()).unwrap_or("");
        if t.is_empty() || !t.chars().any(img::is_letter) || same(t, &paras[i].text()) || same(t, paras[i].read_text.as_deref().unwrap_or("")) { return None; }
        Some(plan(cx, &paras[i], t, paras, norm[i], metrics[i], cap, floor))
    };
    let first: Vec<Option<Plan>> = (0..paras.len()).map(|i| plan_of(&mut cx, i, f32::MAX, 0.0)).collect();
    let key: Vec<String> = (0..paras.len()).map(|i| format!("{}:{}", norm[i].round() as i32, ink_colors[i] & 0xC0C0C0)).collect();
    let mut target: HashMap<String, f32> = HashMap::new();
    for k in key.iter().collect::<HashSet<_>>() {
        let mut sizes: Vec<f32> = (0..paras.len()).filter(|&i| &key[i] == k).filter_map(|i| first[i].as_ref().map(|p| p.size)).collect();
        sizes.sort_by(|a, b| a.partial_cmp(b).unwrap());
        if sizes.len() >= 2 { target.insert(k.clone(), sizes[0].max(sizes[sizes.len() / 2] * 0.8)); }
    }
    let mut second: Vec<Option<Plan>> = vec![];
    for (i, p0) in first.into_iter().enumerate() {
        let Some(p0) = p0 else { second.push(None); continue };
        let Some(&t) = target.get(&key[i]) else { second.push(Some(p0)); continue };
        let np = if p0.size > t * 1.03 { plan_of(&mut cx, i, t, 0.0).unwrap_or(p0) }
            else if p0.size < t * 0.97 { match plan_of(&mut cx, i, t, t) { Some(q) if q.size > p0.size => q, _ => p0 } }
            else { p0 };
        second.push(Some(np));
    }
    // Table-column harmonisation: single-line labels of one column share one size.
    let col: Vec<Vec<usize>> = (0..paras.len()).map(|i| {
        let p = &paras[i];
        if second[i].is_none() || p.lines.len() != 1 { return vec![]; }
        let pb = p.bx();
        (0..paras.len()).filter(|&j| {
            let q = &paras[j]; let qb = q.bx();
            second[j].is_some() && q.lines.len() == 1 && (((qb.l - pb.l).abs() as f32) <= norm[i] * 0.5 || (qb.cx() - pb.cx()).abs() <= norm[i] * 0.5)
                && norm[j] >= norm[i] / 1.3 && norm[j] <= norm[i] * 1.3 && dist(ink_colors[i], ink_colors[j]) < 60 && ((qb.cy() - pb.cy()).abs()) < norm[i] * 12.0
        }).collect()
    }).collect();
    let sizes2: Vec<Option<f32>> = second.iter().map(|p| p.as_ref().map(|p| p.size)).collect();
    let mut plans: Vec<Plan> = vec![];
    for (i, p1) in second.into_iter().enumerate() {
        let Some(p1) = p1 else { continue };
        let g = &col[i];
        if g.len() < 3 { plans.push(p1); continue; }
        let mut gs: Vec<f32> = g.iter().map(|&j| sizes2[j].unwrap()).collect(); gs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let med = gs[g.len() / 2];
        let np = if p1.size < med * 0.9 { match plan_of(&mut cx, i, med * 1.02, med) { Some(q) if q.size > p1.size => q, _ => p1 } }
            else if p1.size > med * 1.12 && p1.size < med * 1.5 { plan_of(&mut cx, i, med * 1.02, 0.0).unwrap_or(p1) } else { p1 };
        plans.push(np);
    }
    for p in &plans { if p.uniform { fill_rect(&mut out, &p.fill, p.bg, 0.0) } else { fill_rect(&mut out, &p.fill, p.bg, p.radius) } }
    for p in &plans { text::draw(&mut out, &p.laid, p.x, p.y, p.fg); }
    Rendered { image: out, log: cx.log }
}

fn fill_rect(img: &mut RgbaImage, r: &RectF, c: u32, radius: f32) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let (x0, y0, x1, y1) = (r.l.floor() as i32, r.t.floor() as i32, r.r.ceil() as i32, r.b.ceil() as i32);
    let col = [img::red(c) as u8, img::green(c) as u8, img::blue(c) as u8];
    for y in y0.max(0)..y1.min(h) { for x in x0.max(0)..x1.min(w) {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let mut cov = ((fx.min(r.r) - (fx - 1.0).max(r.l)).clamp(0.0, 1.0)) * ((fy.min(r.b) - (fy - 1.0).max(r.t)).clamp(0.0, 1.0));
        if radius > 0.5 {
            let cxr = if fx < r.l + radius { r.l + radius } else if fx > r.r - radius { r.r - radius } else { fx };
            let cyr = if fy < r.t + radius { r.t + radius } else if fy > r.b - radius { r.b - radius } else { fy };
            let d = ((fx - cxr).powi(2) + (fy - cyr).powi(2)).sqrt();
            cov *= (radius + 0.5 - d).clamp(0.0, 1.0);
        }
        if cov <= 0.0 { continue; }
        let p = img.get_pixel_mut(x as u32, y as u32);
        for k in 0..3 { p.0[k] = (col[k] as f32 * cov + p.0[k] as f32 * (1.0 - cov)).round() as u8; }
    } }
}

fn measure(src: &RgbaImage, p: &Para) -> (f32, usize) {
    let mut heights = vec![]; let mut count = 0;
    let (w, hh) = (src.width() as i32, src.height() as i32);
    for line in &p.lines {
        let b = line.bx; let h = b.h();
        let bg = background(src, &RectF::from(&b)).0;
        let x0 = ((b.l as f32 + b.w() as f32 * 0.3) as i32).clamp(0, w - 1); let x1 = (b.r - 1).clamp(x0, w - 1);
        let t = b.t.clamp(0, hh - 1); let bt = (b.b - 1).clamp(t, hh - 1);
        let step = 1.max((x1 - x0) / 150);
        let rows: Vec<bool> = (0..=(bt - t)).map(|i| { let mut n = 0; let mut x = x0; while x <= x1 { if dist(px(src, x, t + i), bg) > 70 { n += 1; } x += step; } n >= 2 }).collect();
        let mut runs: Vec<(usize, usize)> = vec![]; let mut i = 0;
        while i < rows.len() {
            if !rows[i] { i += 1; continue; }
            let (mut j, mut gap, mut end) = (i, 0, i);
            while j < rows.len() { if rows[j] { end = j; gap = 0 } else { gap += 1; if gap > 2.max(h / 12) { break; } } j += 1; }
            runs.push((i, end)); i = end + 1;
        }
        let tall: Vec<f32> = runs.iter().map(|r| (r.1 - r.0 + 1) as f32).collect();
        let max_run = tall.iter().cloned().fold(f32::MIN, f32::max); let max_run = if tall.is_empty() { h as f32 } else { max_run };
        let real: Vec<f32> = tall.iter().cloned().filter(|&x| x >= max_run * 0.45).collect();
        let k = if real.len() >= 2 && real.iter().all(|&x| x >= h as f32 * 0.3) { real.len().clamp(1, 8) } else { 1 };
        let mut eff = h as f32 / k as f32;
        if let Some(main) = runs.iter().max_by_key(|r| r.1 - r.0) {
            if k == 1 && max_run < h as f32 * 0.7 && left_ink_taller(src, &b, bg, t + main.0 as i32, t + main.1 as i32) { eff = max_run / 0.86; }
        }
        heights.push(eff); count += k;
    }
    heights.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (heights[heights.len() / 2], count)
}

fn left_ink_taller(src: &RgbaImage, b: &Rect, bg: u32, tt: i32, tb: i32) -> bool {
    let text_ink = (tb - tt + 1) as f32;
    let w = src.width() as i32;
    let x0 = b.l.clamp(0, w - 1); let x1 = ((b.l as f32 + b.w() as f32 * 0.25) as i32).clamp(x0, w - 1);
    let (mut top, mut bottom) = (-1, -1);
    for y in b.t.max(0)..b.b.min(src.height() as i32) { let mut x = x0; while x <= x1 { if dist(px(src, x, y), bg) > 70 { if top < 0 { top = y; } bottom = y; break; } x += 2; } }
    top >= 0 && (bottom - top + 1) as f32 > text_ink * 1.3 && (top as f32) < tt as f32 - text_ink * 0.1 && bottom as f32 > tb as f32 + text_ink * 0.1
}

fn snap_columns(paras: &mut [Para]) {
    let singles: Vec<usize> = (0..paras.len()).filter(|&i| paras[i].lines.len() == 1).collect();
    for &p in &singles {
        let b = paras[p].lines[0].bx; let h = b.h();
        let peers: Vec<i32> = singles.iter().filter(|&&o| o != p).map(|&o| paras[o].lines[0].bx)
            .filter(|ob| ((ob.h() - h).abs() as f32) < h as f32 * 0.35 && ob.l > b.l + 3 && (ob.l as f32) < b.l as f32 + h as f32 * 1.2).map(|ob| ob.l).collect();
        if peers.len() < 3 { continue; }
        if singles.iter().any(|&o| o != p && (paras[o].lines[0].bx.l - b.l).abs() <= 3) { continue; }
        let mut ps = peers.clone(); ps.sort(); let col = ps[ps.len() / 2];
        if peers.iter().filter(|&&l| (l - col).abs() <= 4.max(h / 8)).count() >= 3 && col < b.r - h { paras[p].lines[0].bx.l = col; }
    }
}

fn harmonized_line_heights(lh_in: &[f32], paras: &[Para], ink: &[u32]) -> Vec<f32> {
    let mut lh = lh_in.to_vec();
    let singles: Vec<usize> = (0..paras.len()).filter(|&i| paras[i].lines.len() == 1).collect();
    for &i in &singles {
        let col: Vec<usize> = singles.iter().copied().filter(|&j| ((paras[j].bx().l - paras[i].bx().l).abs() as f32) <= 6f32.max(lh_in[i] * 1.4)
            && lh_in[j] >= lh_in[i] / 1.18 && lh_in[j] <= lh_in[i] * 1.18 && dist(ink[i], ink[j]) < 60).collect();
        if col.len() < 3 { continue; }
        let mut v: Vec<f32> = col.iter().map(|&j| lh_in[j]).collect(); v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let med = v[v.len() / 2];
        if lh_in[i] >= med / 1.15 && lh_in[i] <= med * 1.15 { lh[i] = med; }
    }
    let mut order: Vec<usize> = (0..lh.len()).collect(); order.sort_by(|&a, &b| lh[a].partial_cmp(&lh[b]).unwrap());
    let mut out = vec![0f32; lh.len()]; let mut i = 0;
    while i < order.len() {
        let mut j = i; while j + 1 < order.len() && lh[order[j + 1]] <= lh[order[i]] * 1.12 { j += 1; }
        let med = lh[order[(i + j + 1) / 2].min(order[j])]; let g: Vec<f32> = (i..=j).map(|k| lh[order[k]]).collect(); let med = { let _ = med; g[g.len() / 2] };
        for k in i..=j { out[order[k]] = med; }
        i = j + 1;
    }
    out
}

fn same(a: &str, b: &str) -> bool { let n = |s: &str| s.chars().filter(|&c| img::is_letter_or_digit(c)).flat_map(|c| c.to_lowercase()).collect::<String>(); n(a) == n(b) }

fn lay(text: &str, lang: &str, width: f32, size: f32, pitch: f32, base: f32, al: Al, bold: bool) -> Laid {
    let natural = size * text::NATURAL;
    let lh = natural.max(pitch * (size / base));
    text::layout(text, lang, width, size, lh, al, bold)
}

fn fit(text: &str, lang: &str, w: f32, h: f32, base: f32, pitch: f32, lh: f32, al: Al, bold: bool, min_k: f32) -> Option<f32> {
    let ok = |s: f32| {
        let l = lay(text, lang, w, s, pitch, base, al, bold);
        let k = s / base;
        let allowed = 1.max(((h - lh * k) / (pitch * k)) as i32 + 1) as usize;
        l.line_count() <= allowed && l.max_line() <= w + 0.5
    };
    if ok(base) { return Some(base); }
    let (mut lo, mut hi) = (base * min_k, base);
    if !ok(lo) { return None; }
    for _ in 0..7 { let mid = (lo + hi) / 2.0; if ok(mid) { lo = mid } else { hi = mid } }
    Some(lo)
}

fn alignment(p: &Para, screen_w: i32, all: &[Para]) -> Al {
    let b = p.bx(); let sw = screen_w as f32; let lh = p.line_height() as f32;
    if p.lines.len() > 1 {
        let ls: Vec<f32> = p.lines.iter().map(|l| l.bx.l as f32).collect(); let cs: Vec<f32> = p.lines.iter().map(|l| l.bx.cx()).collect(); let rs: Vec<f32> = p.lines.iter().map(|l| l.bx.r as f32).collect();
        let spread = |v: &[f32]| v.iter().cloned().fold(f32::MIN, f32::max) - v.iter().cloned().fold(f32::MAX, f32::min);
        if spread(&cs) < lh * 0.6 && spread(&ls) > lh * 1.2 && spread(&rs) > lh * 1.2 && (b.cx() - sw / 2.0).abs() < sw * 0.04 && b.l as f32 > sw * 0.06 { Al::Center } else { Al::Left }
    } else {
        let cx = b.cx();
        if (cx - sw / 2.0).abs() < sw * 0.025 && b.l as f32 > sw * 0.12 && !all.iter().any(|o| !std::ptr::eq(o, p) && (o.bx().l - b.l).abs() <= 6.max(p.line_height() / 4)) { Al::Center }
        else if ((screen_w - b.r) as f32) < sw * 0.13 && b.l as f32 > sw * 0.55 { Al::Right } else { Al::Left }
    }
}

fn plan(cx: &mut Ctx, p: &Para, text_in: &str, all: &[Para], norm_lh: f32, m: (f32, usize), cap: f32, floor: f32) -> Plan {
    let src = cx.src; let lang = cx.lang;
    let (W, H) = (src.width() as i32, src.height() as i32);
    let bx0 = p.bx(); let bx = match p.reflow_left { Some(l) => Rect::new(l, bx0.t, bx0.r, bx0.b), None => bx0 };
    let lh = m.0.max(6.0); let visual_lines = m.1;
    let pad_x = 2f32.max(lh * 0.18); let pad_y = 2f32.max(lh * 0.14);
    let mut region = RectF { l: bx.l as f32 - pad_x, t: bx.t as f32 - pad_y, r: bx.r as f32 + pad_x, b: bx.b as f32 + pad_y }; region.clamp_to(W as u32, H as u32);
    let (bg, uniform) = background(src, &region);
    let (fg, ink) = foreground(src, p, bg);
    let bold = ink > 0.30 && (cx.ink_median == 0.0 || ink > cx.ink_median * 1.3);
    let src_text = p.read_text.clone().unwrap_or_else(|| p.text());
    let sample = ref_glyph(&src_text);
    let ref_h = ink_h(sample, "").max(1.0);
    let base0 = core_sample(&src_text).and_then(|cs| {
        let mut cores: Vec<i32> = p.lines.iter().map(|l| core_height(src, &l.bx, bg)).filter(|&c| c > 0).collect(); cores.sort();
        let crh = ink_h(cs, "");
        if cores.is_empty() || crh == 0.0 { None } else { Some(cores[cores.len() / 2] as f32 * 100.0 / crh) }
    });
    let hi = lh.max(norm_lh);
    let base = base0.unwrap_or(norm_lh * 100.0 / ref_h).clamp(hi * 0.7, hi * 1.3).max(floor).min(cap);
    let pitch = if visual_lines > 1 { (bx.h() as f32 - lh) / (visual_lines - 1) as f32 } else { base * 1.3 };
    let align0 = if p.reflow_left.is_some() { Al::Left } else { alignment(p, W, all) };
    let gap_min = lh * 0.6; let edge = gap_min.max(W as f32 * 0.04);
    // In a cropped region the crop edge is not a screen edge: allow growth up to the crop border.
    let edge = edge.min(gap_min);
    let (mut left_lim, mut right_lim) = (edge, W as f32 - edge);
    for o in all { if std::ptr::eq(o, p) { continue; } for l in &o.lines {
        let ob = l.bx; let overlap = ob.b.min(bx.b) - ob.t.max(bx.t);
        if (overlap as f32) < ob.h().min(bx.h()) as f32 * 0.4 { continue; }
        if ob.l >= bx.r { right_lim = right_lim.min(ob.l as f32 - gap_min); }
        if ob.r <= bx.l { left_lim = left_lim.max(ob.r as f32 + gap_min); }
    } }
    right_lim = right_lim.min(free_right(src, &bx, bg, right_lim as i32) - gap_min);
    left_lim = left_lim.max(free_left(src, &bx, bg, left_lim as i32) + gap_min);
    right_lim = right_lim.max(bx.r as f32); left_lim = left_lim.min(bx.l as f32);
    let box_w = bx.w() as f32;
    let anchored_right = align0 == Al::Left && p.lines.len() == 1 && bx.l as f32 > W as f32 * 0.45 && right_lim - (bx.r as f32) < lh * 0.6 && bx.l as f32 - left_lim > lh * 2.0;
    let align0b = if anchored_right { Al::Right } else { align0 };
    let rtl = text_in.chars().find(|&c| c.is_alphabetic()).map_or(false, |c| is_rtl(&c.to_string()));
    let right_anchored = if rtl { align0b != Al::Center } else { align0b == Al::Right };
    let align = if rtl && align0b != Al::Center { Al::Left } else { align0b };
    let avail = match align { Al::Center => 2.0 * (bx.cx() - left_lim).min(right_lim - bx.cx()), _ => if right_anchored { bx.r as f32 - left_lim } else { right_lim - bx.l as f32 } }.max(box_w);
    let room_below = if uniform { (free_below(src, &bx, bg, ((bx.b as f32 + lh * 2.5) as i32).min(H - 1)) - bx.b as f32 - pad_y - lh * 0.3).max(0.0) } else { 0.0 };
    let multi = visual_lines > 1;
    let mut width; let mut height = bx.h() as f32; let mut size; let mut wrapped = false;
    let mut line_pitch = if multi { pitch } else { base * 1.2 };
    let text = text_in;
    if !multi {
        let natural = text::measure(text, lang, base, bold);
        if natural <= box_w * 1.02 { width = box_w.max(natural * 1.02 + 2.0); size = base; }
        else {
            width = avail.min(natural + 1.0).max(box_w);
            let one_line = (base * width / natural).min(base);
            let long_text = text.chars().filter(|&c| c == ' ').count() >= 3 || text.chars().filter(|&c| is_cjk(c)).count() >= 12;
            if one_line >= base * 0.6 || room_below < lh * 0.9 || !long_text {
                size = one_line.max(base * 0.42);
                width = width.max(text::measure(text, lang, size, bold) * 1.02 + 2.0);
            } else {
                wrapped = true; height = lh + room_below.min(lh * 1.2); line_pitch = base * 1.12;
                size = fit(text, lang, width, height, base, line_pitch, lh, align, bold, 0.45).unwrap_or(base * 0.45);
                if text::breaks_words(&lay(text, lang, width, size, line_pitch, base, align, bold)) || size < one_line * 1.08 {
                    wrapped = false; height = bx.h() as f32; line_pitch = base * 1.2;
                    size = one_line.max(base * 0.42);
                    width = width.max(text::measure(text, lang, size, bold) * 1.02 + 2.0);
                }
            }
        }
    } else {
        width = avail.min(box_w * 1.04).max(box_w);
        height += room_below.min(lh * 0.8).max(0.0);
        size = fit(text, lang, width, height, base, pitch, lh, align, bold, 0.42).unwrap_or(base * 0.42);
    }
    let mut laid = lay(text, lang, width, size, line_pitch, base, align, bold);
    let max_h = height + lh * 0.3;
    while (multi || wrapped) && laid.height > max_h && size > base * 0.34 { size *= 0.94; laid = lay(text, lang, width, size, line_pitch, base, align, bold); }
    let nat = size * text::NATURAL;
    let x = match align { Al::Center => bx.cx() - width / 2.0, _ => if right_anchored { bx.r as f32 - width } else { bx.l as f32 } };
    let y = if wrapped { bx.t as f32 - (laid.height - lh - room_below.min(lh * 1.2)).max(0.0) / 2.0 }
        else if multi { bx.t as f32 + ((lh - nat) / 2.0).max(0.0) * (size / base) }
        else { bx.cy() - laid.height / 2.0 };
    cx.log.push(format!("plan [{text}] box={} lh={lh:.1} norm={norm_lh:.1} k={visual_lines} base={base:.1} size={size:.1} uni={uniform} L={} R={} al={align:?} w={} h={} lines={} lay={:.0}",
        bx.short(), left_lim as i32, right_lim as i32, width as i32, height as i32, laid.line_count(), laid.height));
    let used = RectF { l: x + laid.min_left(), t: y, r: x + laid.max_right(), b: y + laid.height };
    let mut fill = region; fill.union(&RectF { l: used.l - pad_x, t: used.t - pad_y, r: used.r + pad_x, b: used.b + pad_y }); fill.clamp_to(W as u32, H as u32);
    Plan { fill, uniform, bg, fg, laid, x, y, radius: lh * 0.25, size }
}

fn busy(c: u32, bg: u32) -> bool { dist(c, bg) > 60 }

fn free_right(src: &RgbaImage, bx: &Rect, bg: u32, limit: i32) -> f32 {
    let (w, h) = (src.width() as i32, src.height() as i32);
    let t = bx.t.clamp(0, h - 1); let b = (bx.b - 1).clamp(t, h - 1); let step = 1.max((b - t) / 12);
    let mut x = (bx.r + 3.max(bx.h() / 4)).min(w - 1);
    while x < limit.min(w - 1) { let mut y = t; while y <= b { if busy(px(src, x, y), bg) { return x as f32; } y += step; } x += 1; }
    limit as f32
}
fn free_left(src: &RgbaImage, bx: &Rect, bg: u32, limit: i32) -> f32 {
    let h = src.height() as i32;
    let t = bx.t.clamp(0, h - 1); let b = (bx.b - 1).clamp(t, h - 1); let step = 1.max((b - t) / 12);
    let mut x = (bx.l - 3.max(bx.h() / 4)).max(0);
    while x > limit.max(0) { let mut y = t; while y <= b { if busy(px(src, x, y), bg) { return x as f32; } y += step; } x -= 1; }
    limit as f32
}
fn free_below(src: &RgbaImage, bx: &Rect, bg: u32, limit: i32) -> f32 {
    let (w, h) = (src.width() as i32, src.height() as i32);
    let l = bx.l.clamp(0, w - 1); let r = (bx.r - 1).clamp(l, w - 1); let step = 1.max((r - l) / 60);
    let mut y = (bx.b + 3.max(bx.h() / 5)).min(h - 1);
    while y < limit { let mut x = l; while x <= r { if busy(px(src, x, y), bg) { return y as f32; } x += step; } y += 1; }
    limit as f32
}

/// Dominant colour on a ring just outside the region, and whether the ring is flat enough to paint over.
fn background(src: &RgbaImage, r: &RectF) -> (u32, bool) {
    let (w, h) = (src.width() as i32, src.height() as i32);
    let l = ((r.l - 2.0) as i32).clamp(0, w - 1); let t = ((r.t - 2.0) as i32).clamp(0, h - 1);
    let rr = ((r.r + 1.0) as i32).clamp(0, w - 1); let b = ((r.b + 1.0) as i32).clamp(0, h - 1);
    let mut s = vec![]; let sx = 1.max((rr - l) / 120); let sy = 1.max((b - t) / 40);
    let mut x = l; while x <= rr { s.push(px(src, x, t)); s.push(px(src, x, b)); x += sx; }
    let mut y = t; while y <= b { s.push(px(src, l, y)); s.push(px(src, rr, y)); y += sy; }
    let bg = dominant(&s).unwrap_or(0xFFFFFF);
    let near = s.iter().filter(|&&c| dist(c, bg) < 28).count();
    (bg, near as f32 >= s.len() as f32 * 0.72)
}

fn foreground(src: &RgbaImage, p: &Para, bg: u32) -> (u32, f32) {
    let mut inks = vec![]; let mut total = 0;
    for line in &p.lines {
        let r = line.bx; let step = 1.max(((r.w() as f32 * r.h() as f32 / 1500.0).sqrt()) as i32);
        let mut y = r.t.max(0);
        while y < r.b.min(src.height() as i32) { let mut x = r.l.max(0); while x < r.r.min(src.width() as i32) { let c = px(src, x, y); total += 1; if dist(c, bg) > 70 { inks.push(c); } x += step; } y += step; }
    }
    let ink = if total == 0 { 0.0 } else { inks.len() as f32 / total as f32 };
    let dark = 0x1F1F1F; let white = 0xFFFFFF;
    let mut fg = dominant(&inks).unwrap_or(if lum(bg) > 0.5 { dark } else { white });
    if (lum(fg) - lum(bg)).abs() < 0.25 { fg = if lum(bg) > 0.5 { dark } else { white }; }
    (fg, ink)
}

fn dominant(px: &[u32]) -> Option<u32> {
    if px.is_empty() { return None; }
    let mut m: HashMap<u32, [u32; 4]> = HashMap::new();
    for &c in px {
        let k = ((img::red(c) as u32 >> 4) << 8) | ((img::green(c) as u32 >> 4) << 4) | (img::blue(c) as u32 >> 4);
        let a = m.entry(k).or_insert([0; 4]); a[0] += 1; a[1] += img::red(c) as u32; a[2] += img::green(c) as u32; a[3] += img::blue(c) as u32;
    }
    let best = m.values().max_by_key(|a| a[0]).unwrap();
    Some(img::rgb((best[1] / best[0]) as i32, (best[2] / best[0]) as i32, (best[3] / best[0]) as i32))
}
