//! Font discovery, text measurement and layout (cosmic-text), the desktop counterpart of Android's
//! Paint / StaticLayout. One shared FontSystem; every call locks it briefly.
use cosmic_text::{Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap};
use image::RgbaImage;
use once_cell::sync::Lazy;
use std::sync::Mutex;

pub struct Fonts { fs: FontSystem, cache: SwashCache, families: Vec<String>, weights: std::collections::HashMap<String, Vec<u16>> }

static FONTS: Lazy<Mutex<Fonts>> = Lazy::new(|| {
    let mut db = cosmic_text::fontdb::Database::new();
    db.load_system_fonts();
    #[cfg(target_os = "macos")]
    {
        // PingFang ships as a downloadable system asset outside the standard font folders.
        if let Ok(rd) = std::fs::read_dir("/System/Library/AssetsV2") {
            for d in rd.flatten() {
                if !d.file_name().to_string_lossy().starts_with("com_apple_MobileAsset_Font") { continue; }
                if let Ok(assets) = std::fs::read_dir(d.path()) { for a in assets.flatten() {
                    let p = a.path().join("AssetData/PingFang.ttc");
                    if p.exists() { let _ = db.load_font_file(p); }
                } }
            }
        }
    }
    let mut weights: std::collections::HashMap<String, Vec<u16>> = std::collections::HashMap::new();
    for f in db.faces() { if f.style != cosmic_text::fontdb::Style::Normal { continue; } for (n, _) in &f.families { weights.entry(n.clone()).or_default().push(f.weight.0); } }
    let mut families: Vec<String> = db.faces().flat_map(|f| f.families.iter().map(|(n, _)| n.clone())).collect();
    families.sort(); families.dedup();
    let fs = FontSystem::new_with_locale_and_db("en-US".into(), db);
    Mutex::new(Fonts { fs, cache: SwashCache::new(), families, weights })
});

pub fn warm() { let _ = FONTS.lock().unwrap().families.len(); }

fn pick(f: &Fonts, cands: &[&'static str]) -> Option<&'static str> { cands.iter().copied().find(|c| f.families.iter().any(|x| x == c)) }

/// Font family for a piece of text, by its dominant script (target language decides CJK flavour).
fn family_for(f: &Fonts, text: &str, lang: &str) -> Option<&'static str> {
    let has = |a: u32, b: u32| text.chars().any(|c| (a..=b).contains(&(c as u32)));
    let cjk = has(0x4E00, 0x9FFF) || has(0x3040, 0x30FF) || has(0xAC00, 0xD7AF);
    if cjk || lang.starts_with("zh") || lang.starts_with("ja") || lang.starts_with("ko") {
        if has(0xAC00, 0xD7AF) || lang.starts_with("ko") { return pick(f, &["Apple SD Gothic Neo", "Malgun Gothic", "Noto Sans CJK KR"]); }
        if has(0x3040, 0x30FF) || lang.starts_with("ja") { return pick(f, &["Hiragino Sans", "Hiragino Kaku Gothic ProN", "Yu Gothic UI", "Meiryo", "Noto Sans CJK JP"]); }
        if lang == "zh-Hant" { return pick(f, &["PingFang TC", "Microsoft JhengHei UI", "Microsoft JhengHei", "Noto Sans CJK TC"]); }
        return pick(f, &["PingFang SC", "Hiragino Sans GB", "Microsoft YaHei UI", "Microsoft YaHei", "Noto Sans CJK SC"]);
    }
    if has(0x0600, 0x06FF) { return pick(f, &["SF Arabic", "Geeza Pro", "Segoe UI", "Noto Sans Arabic"]); }
    if has(0x0590, 0x05FF) { return pick(f, &["SF Hebrew", "Arial Hebrew", "Segoe UI"]); }
    if has(0x0E00, 0x0E7F) { return pick(f, &["Thonburi", "Leelawadee UI", "Noto Sans Thai"]); }
    if has(0x0900, 0x097F) { return pick(f, &["Kohinoor Devanagari", "Nirmala UI", "Noto Sans Devanagari"]); }
    pick(f, &["Helvetica Neue", "Segoe UI", "Arial", "Noto Sans"])
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Al { Left, Center, Right }

/// A laid-out paragraph: total height, per-line (left, width) and the shaped buffer.
pub struct Laid { pub buf: Buffer, pub width: f32, pub height: f32, pub lines: Vec<(f32, f32)>, pub size: f32 }
impl Laid {
    pub fn line_count(&self) -> usize { self.lines.len() }
    pub fn min_left(&self) -> f32 { self.lines.iter().map(|l| l.0).fold(f32::MAX, f32::min).min(self.width) }
    pub fn max_right(&self) -> f32 { self.lines.iter().map(|l| l.0 + l.1).fold(0.0, f32::max) }
    pub fn max_line(&self) -> f32 { self.lines.iter().map(|l| l.1).fold(0.0, f32::max) }
}

/// Natural line height (ascent + descent) as a share of the font size, close to Android's default fonts.
pub const NATURAL: f32 = 1.2;

pub fn layout(text: &str, lang: &str, width: f32, size: f32, line_h: f32, align: Al, bold: bool) -> Laid {
    let mut g = FONTS.lock().unwrap();
    let fam = family_for(&g, text, lang);
    let f = &mut *g;
    let mut buf = Buffer::new(&mut f.fs, Metrics::new(size.max(1.0), line_h.max(1.0)));
    buf.set_wrap(&mut f.fs, Wrap::WordOrGlyph);
    buf.set_size(&mut f.fs, Some(width.max(1.0)), None);
    let mut attrs = Attrs::new();
    if let Some(n) = fam { attrs = attrs.family(Family::Name(n)); }
    // The family's own face closest to the wanted weight (PingFang tops out at Semibold), so Latin runs never
    // fall back to another font just because an exact weight is missing.
    let want: u16 = if bold { 700 } else { 400 };
    let w = fam.and_then(|n| f.weights.get(n)).and_then(|ws| ws.iter().copied().min_by_key(|&x| ((x as i32 - want as i32).abs(), if bold { -(x as i32) } else { x as i32 }))).unwrap_or(want);
    attrs = attrs.weight(Weight(w));
    buf.set_text(&mut f.fs, text, &attrs, Shaping::Advanced);
    let a = match align { Al::Left => None, Al::Center => Some(Align::Center), Al::Right => Some(Align::Right) };
    for l in buf.lines.iter_mut() { l.set_align(a); }
    buf.shape_until_scroll(&mut f.fs, false);
    let mut lines = vec![]; let mut height = 0f32;
    for run in buf.layout_runs() {
        let left = run.glyphs.iter().map(|g| g.x).fold(f32::MAX, f32::min);
        let left = if left == f32::MAX { 0.0 } else { left };
        lines.push((left, run.line_w));
        height = height.max(run.line_top + run.line_height);
    }
    Laid { buf, width, height, lines, size }
}

/// True if a line break falls inside a word (Wrap::WordOrGlyph had to break a word that did not fit).
pub fn breaks_words(l: &Laid) -> bool {
    let runs: Vec<_> = l.buf.layout_runs().collect();
    for w in runs.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if a.line_i != b.line_i { continue; }
        let (Some(ga), Some(gb)) = (a.glyphs.last(), b.glyphs.first()) else { continue };
        let text = a.text;
        let ca = text[..ga.end].chars().last(); let cb = text[gb.start..].chars().next();
        if let (Some(ca), Some(cb)) = (ca, cb) {
            if crate::img::is_letter(ca) && crate::img::is_letter(cb) && !crate::img::is_cjk(ca) && !crate::img::is_cjk(cb) && !('\u{0E00}'..='\u{0E7F}').contains(&ca) { return true; }
        }
    }
    false
}

/// Width of the text on one line.
pub fn measure(text: &str, lang: &str, size: f32, bold: bool) -> f32 {
    layout(text, lang, 1.0e6, size, size * NATURAL, Al::Left, bold).max_line()
}

/// Ink bounds of `text` drawn at `size` (top, bottom relative to the baseline; y grows downward).
pub fn ink_bounds(text: &str, lang: &str, size: f32) -> Option<(f32, f32)> {
    let l = layout(text, lang, 1.0e6, size, size * NATURAL, Al::Left, false);
    let base = l.buf.layout_runs().next().map(|r| r.line_y)?;
    let mut g = FONTS.lock().unwrap(); let f = &mut *g;
    let (mut top, mut bot) = (i32::MAX, i32::MIN);
    l.buf.draw(&mut f.fs, &mut f.cache, Color::rgb(0, 0, 0), |_x, y, _w, h, c| {
        if c.a() > 40 { top = top.min(y); bot = bot.max(y + h as i32); }
    });
    if top == i32::MAX { return None; }
    Some((top as f32 - base, bot as f32 - base))
}

/// Draws a laid-out paragraph with its top-left at (x, y) in `img`.
pub fn draw(img: &mut RgbaImage, l: &Laid, x: f32, y: f32, color: u32) {
    let mut g = FONTS.lock().unwrap(); let f = &mut *g;
    let (iw, ih) = (img.width() as i32, img.height() as i32);
    let col = Color::rgb(crate::img::red(color) as u8, crate::img::green(color) as u8, crate::img::blue(color) as u8);
    let (ox, oy) = (x.round() as i32, y.round() as i32);
    l.buf.draw(&mut f.fs, &mut f.cache, col, |px, py, w, h, c| {
        let a = c.a() as u32; if a == 0 { return; }
        for yy in 0..h as i32 { for xx in 0..w as i32 {
            let (X, Y) = (ox + px + xx, oy + py + yy);
            if X < 0 || Y < 0 || X >= iw || Y >= ih { continue; }
            let p = img.get_pixel_mut(X as u32, Y as u32);
            let blend = |d: u8, s: u8| ((s as u32 * a + d as u32 * (255 - a)) / 255) as u8;
            p.0 = [blend(p.0[0], c.r()), blend(p.0[1], c.g()), blend(p.0[2], c.b()), 255];
        } }
    });
}
