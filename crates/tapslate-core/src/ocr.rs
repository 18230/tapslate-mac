//! On-device OCR via macOS Vision (`VNRecognizeTextRequest`).
use crate::img::Rect;
use anyhow::Result;
use image::RgbaImage;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Line {
    pub text: String,
    pub bx: Rect,
    pub score: f32,
    pub script: String,
}

/// Kept for API compatibility with the CLI and desktop app; macOS Vision uses system frameworks.
#[derive(Clone, Debug, Default)]
pub struct Models {
    pub dir: PathBuf,
    pub det: PathBuf,
    pub main: PathBuf,
}

impl Models {
    pub fn small(dir: &Path) -> Self {
        Models { dir: dir.into(), det: dir.join("det.onnx"), main: dir.join("rec_main.onnx") }
    }
    pub fn medium(dir: &Path, medium: &Path) -> Self {
        Models { dir: dir.into(), det: medium.join("det.onnx"), main: medium.join("rec_main.onnx") }
    }
    pub fn system() -> Self {
        Self::default()
    }
}

pub trait Cancel: Sync + Send {
    fn cancelled(&self) -> bool;
}
impl Cancel for std::sync::atomic::AtomicBool {
    fn cancelled(&self) -> bool {
        self.load(std::sync::atomic::Ordering::Relaxed)
    }
}
pub struct Never;
impl Cancel for Never {
    fn cancelled(&self) -> bool {
        false
    }
}

#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "cancelled")
    }
}
impl std::error::Error for Cancelled {}

pub fn check(c: &dyn Cancel) -> Result<()> {
    if c.cancelled() { Err(Cancelled.into()) } else { Ok(()) }
}

pub struct Ocr {
    _models: Models,
    fast: bool,
    pub last_timing: Mutex<String>,
}

impl Ocr {
    pub fn new(models: Models) -> Self {
        let fast = std::env::var("TAPSLATE_VISION_FAST").map(|v| v == "1" || v.eq_ignore_ascii_case("true")).unwrap_or(false);
        Ocr { _models: models, fast, last_timing: Mutex::new(String::new()) }
    }

    pub fn warm(&self) -> Result<()> {
        Ok(())
    }

    pub fn unload_if_idle(&self, _idle: Duration) -> bool {
        false
    }

    pub fn unload(&self) -> bool {
        false
    }

    pub fn loaded(&self) -> usize {
        0
    }

    pub fn recognize(&self, img: &RgbaImage, cancel: &dyn Cancel) -> Result<Vec<Line>> {
        check(cancel)?;
        if img.width() == 0 || img.height() == 0 {
            return Ok(vec![]);
        }
        let t0 = Instant::now();
        let mut lines = recognize_platform(img, self.fast)?;
        check(cancel)?;
        lines.sort_by_key(|r| (r.bx.t / 10, r.bx.l));
        if let Ok(mut timing) = self.last_timing.lock() {
            *timing = format!("vision={}ms boxes={}", t0.elapsed().as_millis(), lines.len());
        }
        Ok(lines)
    }
}

#[cfg(target_os = "macos")]
mod mac_vision {
    use super::Line;
    use crate::img::Rect;
    use anyhow::{anyhow, Result};
    use image::RgbaImage;
    use std::ffi::CStr;
    use std::os::raw::c_char;

    #[repr(C)]
    struct TapslateVisionLine {
        text: *mut c_char,
        l: i32,
        t: i32,
        r: i32,
        b: i32,
        score: f32,
    }

    #[repr(C)]
    struct TapslateVisionResult {
        lines: *mut TapslateVisionLine,
        count: usize,
        error: *mut c_char,
    }

    extern "C" {
        fn tapslate_vision_recognize(rgba: *const u8, width: i32, height: i32, fast: i32) -> TapslateVisionResult;
        fn tapslate_vision_free(res: TapslateVisionResult);
    }

    struct Guard(TapslateVisionResult);
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                tapslate_vision_free(TapslateVisionResult {
                    lines: self.0.lines,
                    count: self.0.count,
                    error: self.0.error,
                });
            }
        }
    }

    pub fn recognize(img: &RgbaImage, fast: bool) -> Result<Vec<Line>> {
        let w = i32::try_from(img.width()).map_err(|_| anyhow!("image too wide"))?;
        let h = i32::try_from(img.height()).map_err(|_| anyhow!("image too tall"))?;
        let raw = img.as_raw();
        let res = Guard(unsafe { tapslate_vision_recognize(raw.as_ptr(), w, h, if fast { 1 } else { 0 }) });
        if !res.0.error.is_null() {
            let msg = unsafe { CStr::from_ptr(res.0.error) }.to_string_lossy().into_owned();
            return Err(anyhow!("macOS Vision OCR: {msg}"));
        }
        let mut out = Vec::with_capacity(res.0.count);
        if !res.0.lines.is_null() && res.0.count > 0 {
            let slice = unsafe { std::slice::from_raw_parts(res.0.lines, res.0.count) };
            for item in slice {
                if item.text.is_null() {
                    continue;
                }
                let text = unsafe { CStr::from_ptr(item.text) }.to_string_lossy().into_owned();
                if text.trim().is_empty() {
                    continue;
                }
                out.push(Line {
                    text,
                    bx: Rect::new(item.l, item.t, item.r, item.b),
                    score: item.score,
                    script: "vision".into(),
                });
            }
        }
        Ok(out)
    }
}

#[cfg(target_os = "macos")]
fn recognize_platform(img: &RgbaImage, fast: bool) -> Result<Vec<Line>> {
    mac_vision::recognize(img, fast)
}

#[cfg(not(target_os = "macos"))]
fn recognize_platform(_img: &RgbaImage, _fast: bool) -> Result<Vec<Line>> {
    Err(anyhow::anyhow!("macOS Vision OCR is only available on macOS"))
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn macos_vision_ocr_recognizes_rendered_text() {
        let mut img = RgbaImage::from_pixel(600, 180, image::Rgba([255, 255, 255, 255]));
        let l1 = crate::text::layout("Hello Tapslate", "en", 560.0, 32.0, 40.0, crate::text::Al::Left, false);
        let l2 = crate::text::layout("屏幕翻译测试", "zh-Hans", 560.0, 32.0, 40.0, crate::text::Al::Left, false);
        crate::text::draw(&mut img, &l1, 24.0, 24.0, 0x111111);
        crate::text::draw(&mut img, &l2, 24.0, 96.0, 0x111111);

        let ocr = Ocr::new(Models::system());
        let lines = ocr.recognize(&img, &Never).expect("vision ocr failed");
        let joined: String = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" | ");
        assert!(joined.contains("Hello") && joined.contains("Tapslate"), "unexpected english ocr: {joined}");
        assert!(joined.contains("屏幕") || joined.contains("翻译"), "unexpected chinese ocr: {joined}");
        for l in &lines {
            assert!(l.bx.l >= 0 && l.bx.t >= 0 && l.bx.r <= 600 && l.bx.b <= 180);
            assert!(l.bx.w() > 0 && l.bx.h() > 0);
            assert!(l.score > 0.0);
        }
        let eng = crate::engine::recognize(&ocr, &img, &Never).expect("engine recognize failed");
        assert!(!eng.garbled);
        assert!(!eng.lines.is_empty());
    }
}
