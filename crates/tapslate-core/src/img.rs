//! Pixel helpers shared by OCR, layout and rendering. Colours are 0xRRGGBB.
use image::RgbaImage;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect { pub l: i32, pub t: i32, pub r: i32, pub b: i32 }

impl Rect {
    pub fn new(l: i32, t: i32, r: i32, b: i32) -> Self { Rect { l, t, r, b } }
    pub fn w(&self) -> i32 { self.r - self.l }
    pub fn h(&self) -> i32 { self.b - self.t }
    pub fn cx(&self) -> f32 { (self.l + self.r) as f32 / 2.0 }
    pub fn cy(&self) -> f32 { (self.t + self.b) as f32 / 2.0 }
    pub fn union(&self, o: &Rect) -> Rect { Rect::new(self.l.min(o.l), self.t.min(o.t), self.r.max(o.r), self.b.max(o.b)) }
    pub fn short(&self) -> String { format!("[{},{}][{},{}]", self.l, self.t, self.r, self.b) }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct RectF { pub l: f32, pub t: f32, pub r: f32, pub b: f32 }
impl RectF {
    pub fn from(r: &Rect) -> Self { RectF { l: r.l as f32, t: r.t as f32, r: r.r as f32, b: r.b as f32 } }
    pub fn union(&mut self, o: &RectF) { self.l = self.l.min(o.l); self.t = self.t.min(o.t); self.r = self.r.max(o.r); self.b = self.b.max(o.b); }
    pub fn clamp_to(&mut self, w: u32, h: u32) {
        let (w, h) = (w as f32, h as f32);
        self.l = self.l.clamp(0.0, w); self.r = self.r.clamp(0.0, w); self.t = self.t.clamp(0.0, h); self.b = self.b.clamp(0.0, h);
    }
}

#[inline]
pub fn px(img: &RgbaImage, x: i32, y: i32) -> u32 {
    if img.width() == 0 || img.height() == 0 { return 0; }
    let x = x.clamp(0, img.width() as i32 - 1) as u32; let y = y.clamp(0, img.height() as i32 - 1) as u32;
    let p = img.get_pixel(x, y).0;
    ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32
}
#[inline] pub fn red(c: u32) -> i32 { ((c >> 16) & 0xFF) as i32 }
#[inline] pub fn green(c: u32) -> i32 { ((c >> 8) & 0xFF) as i32 }
#[inline] pub fn blue(c: u32) -> i32 { (c & 0xFF) as i32 }
#[inline] pub fn rgb(r: i32, g: i32, b: i32) -> u32 { ((r.clamp(0, 255) as u32) << 16) | ((g.clamp(0, 255) as u32) << 8) | b.clamp(0, 255) as u32 }
#[inline] pub fn dist(a: u32, b: u32) -> i32 { (red(a) - red(b)).abs() + (green(a) - green(b)).abs() + (blue(a) - blue(b)).abs() }
pub fn lum(c: u32) -> f32 { (0.299 * red(c) as f32 + 0.587 * green(c) as f32 + 0.114 * blue(c) as f32) / 255.0 }

/// Most frequent key (after masking) among the samples.
pub fn mode(keys: impl Iterator<Item = u32>) -> Option<u32> {
    let mut m: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    for k in keys { *m.entry(k).or_insert(0) += 1; }
    m.into_iter().max_by_key(|(k, v)| (*v, *k)).map(|(k, _)| k)
}

pub fn crop(img: &RgbaImage, r: Rect) -> RgbaImage {
    if img.width() == 0 || img.height() == 0 { return RgbaImage::new(1, 1); }
    let (w, h) = (img.width() as i32, img.height() as i32);
    let l = r.l.clamp(0, w - 1) as u32; let t = r.t.clamp(0, h - 1) as u32;
    let cw = (r.r.clamp(0, w) as u32).saturating_sub(l).max(1);
    let ch = (r.b.clamp(0, h) as u32).saturating_sub(t).max(1);
    image::imageops::crop_imm(img, l, t, cw, ch).to_image()
}

/// Character class helpers (Kotlin's Char.isLetter etc.).
pub fn is_letter(c: char) -> bool { c.is_alphabetic() && !is_mark(c) }
pub fn is_letter_or_digit(c: char) -> bool { is_letter(c) || c.is_numeric() }
pub fn is_mark(c: char) -> bool {
    use unicode_general_category::{get_general_category, GeneralCategory::*};
    matches!(get_general_category(c), NonspacingMark | SpacingMark | EnclosingMark)
}
pub fn is_cjk(c: char) -> bool {
    let u = c as u32;
    (0x4E00..=0x9FFF).contains(&u) || (0x3400..=0x4DBF).contains(&u) || (0x3000..=0x303F).contains(&u) || (0x3040..=0x30FF).contains(&u)
        || (0xAC00..=0xD7AF).contains(&u) || (0xFF00..=0xFFEF).contains(&u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_size_image_does_not_panic() {
        let empty = RgbaImage::new(0, 0);
        assert_eq!(px(&empty, 0, 0), 0);
        let cropped = crop(&empty, Rect::new(-10, -10, 10, 10));
        assert_eq!(cropped.width(), 1);
        assert_eq!(cropped.height(), 1);
    }

    #[test]
    fn negative_rect_crop_clamps_safely() {
        let img = RgbaImage::from_pixel(20, 20, image::Rgba([10, 20, 30, 255]));
        let cropped = crop(&img, Rect::new(-5, -5, -1, -1));
        assert_eq!(cropped.width(), 1);
        assert_eq!(cropped.height(), 1);
        assert_eq!(px(&img, 100, 100), rgb(10, 20, 30));
    }
}
