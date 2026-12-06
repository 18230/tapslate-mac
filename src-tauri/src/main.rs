//! Tapslate Desktop: tray app, global shortcut, frozen-screen region selection, in-place translation.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod i18n;
mod settings;

use serde::Serialize;
use settings::Settings;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tapslate_core::image::{self, RgbaImage};
use tapslate_core::img::Rect;
use tapslate_core::ocr::{Models, Ocr};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

struct Shot { img: RgbaImage, png: Vec<u8> }

struct AppState {
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    ocr: Arc<Ocr>,
    shots: Mutex<Vec<Shot>>,
    results: Mutex<HashMap<String, Vec<u8>>>,
    cancel: Mutex<Arc<AtomicBool>>,
    job: AtomicU64,
    cap_gen: AtomicU64,
    open: AtomicBool,
}

#[derive(Serialize)]
struct TrResult { url: String, orig: String, items: Vec<(String, String)>, ocr_ms: u128, llm_ms: u128, total_ms: u128, vision: bool }

fn png_fast(img: &RgbaImage) -> Vec<u8> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let mut out = Vec::with_capacity((img.width() * img.height()) as usize);
    let _ = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::NoFilter)
        .write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgba8);
    out
}

#[cfg(target_os = "macos")]
mod mac {
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" { fn CGPreflightScreenCaptureAccess() -> bool; fn CGRequestScreenCaptureAccess() -> bool; }
    pub fn has_capture_access() -> bool { unsafe { CGPreflightScreenCaptureAccess() } }
    pub fn request_capture_access() -> bool { unsafe { CGRequestScreenCaptureAccess() } }
    /// Raises a window above the menu bar and the Dock (screen-saver level), on every Space.
    pub fn raise(w: &tauri::WebviewWindow) {
        use objc2::runtime::AnyObject;
        if let Ok(ns) = w.ns_window() {
            let ns = ns as *mut AnyObject;
            unsafe {
                let _: () = objc2::msg_send![ns, setLevel: 1000isize];
                // canJoinAllSpaces | stationary | fullScreenAuxiliary
                let _: () = objc2::msg_send![ns, setCollectionBehavior: (1usize << 0) | (1usize << 4) | (1usize << 8)];
            }
        }
    }
}

/// Hands freed heap pages back to the OS (the allocator keeps them cached otherwise).
fn trim_memory() {
    #[cfg(target_os = "macos")]
    {
        extern "C" { fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize; }
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0); }
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetProcessHeap() -> *mut std::ffi::c_void;
            fn HeapCompact(heap: *mut std::ffi::c_void, flags: u32) -> usize;
            fn GetCurrentProcess() -> *mut std::ffi::c_void;
            fn SetProcessWorkingSetSize(p: *mut std::ffi::c_void, min: usize, max: usize) -> i32;
        }
        unsafe { HeapCompact(GetProcessHeap(), 0); SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX); }
    }
}

fn close_overlays(app: &AppHandle) {
    let st = app.state::<AppState>();
    st.cancel.lock().unwrap().store(true, Ordering::Relaxed);
    for (label, w) in app.webview_windows() { if label.starts_with("overlay") { let _ = w.destroy(); } }
    // Give the frozen screenshots and result images back right away (they are tens of MB on a 4K display).
    *st.shots.lock().unwrap() = Vec::new();
    *st.results.lock().unwrap() = HashMap::new();
    st.open.store(false, Ordering::Relaxed);
    std::thread::spawn(|| { std::thread::sleep(std::time::Duration::from_millis(500)); trim_memory(); });
}

/// Freezes every display (or the active display in fullscreen mode) and opens the selection/translation overlay.
fn start_capture(app: &AppHandle) {
    launch_capture(app, false);
}

fn start_fullscreen_capture(app: &AppHandle) {
    launch_capture(app, true);
}

fn launch_capture(app: &AppHandle, auto_full: bool) {
    let st = app.state::<AppState>();
    if auto_full {
        if st.open.load(Ordering::Relaxed) { close_overlays(app); }
        st.open.store(true, Ordering::Relaxed);
    } else if st.open.swap(true, Ordering::Relaxed) {
        close_overlays(app);
        return;
    }
    let gen = st.cap_gen.fetch_add(1, Ordering::Relaxed) + 1;
    #[cfg(target_os = "macos")]
    if !mac::has_capture_access() {
        mac::request_capture_access();
        st.open.store(false, Ordering::Relaxed);
        open_settings(app, true);
        return;
    }
    let cursor = if auto_full { app.cursor_position().ok() } else { None };
    let tmons_hint = if auto_full { app.available_monitors().unwrap_or_default() } else { vec![] };
    let app = app.clone();
    std::thread::spawn(move || {
        if auto_full {
            // Give the menu-bar dropdown time to close before capturing the screen.
            std::thread::sleep(std::time::Duration::from_millis(160));
            let st = app.state::<AppState>();
            if !st.open.load(Ordering::Relaxed) || st.cap_gen.load(Ordering::Relaxed) != gen { return; }
        }
        let monitors = xcap::Monitor::all().unwrap_or_default();
        let target_monitors: Vec<&xcap::Monitor> = if auto_full && monitors.len() > 1 {
            let active_tmon = cursor.and_then(|c| {
                tmons_hint.iter().find(|m| {
                    let p = m.position(); let s = m.size();
                    c.x >= p.x as f64 && c.x < (p.x + s.width as i32) as f64 && c.y >= p.y as f64 && c.y < (p.y + s.height as i32) as f64
                })
            });
            let picked = active_tmon.and_then(|tm| {
                let s = tm.scale_factor(); let p = tm.position();
                let lx = (p.x as f64 / s) as i32; let ly = (p.y as f64 / s) as i32;
                monitors.iter().min_by_key(|m| {
                    let x = m.x().unwrap_or(0); let y = m.y().unwrap_or(0);
                    ((lx - x).abs() + (ly - y).abs()).min((p.x - x).abs() + (p.y - y).abs())
                })
            }).or_else(|| monitors.iter().find(|m| m.is_primary().unwrap_or(false))).or_else(|| monitors.first());
            picked.into_iter().collect()
        } else {
            monitors.iter().collect()
        };
        let mut caps = vec![];
        for m in target_monitors {
            if let Ok(img) = m.capture_image() {
                let x = m.x().unwrap_or(0); let y = m.y().unwrap_or(0);
                if let Some(img) = RgbaImage::from_raw(img.width(), img.height(), img.into_raw()) {
                    caps.push((x, y, img));
                }
            }
        }
        if caps.is_empty() {
            // Nothing could be read (Windows secure desktop / UAC prompt, protected content, a lost permission):
            // say so in Settings instead of failing silently.
            app.state::<AppState>().open.store(false, Ordering::Relaxed);
            eprintln!("[cap] no display could be captured ({} monitors)", monitors.len());
            let a2 = app.clone();
            let _ = app.run_on_main_thread(move || capture_failed(&a2));
            return;
        }
        let pngs: Vec<Vec<u8>> = std::thread::scope(|s| {
            let hs: Vec<_> = caps.iter().map(|(_, _, img)| s.spawn(move || png_fast(img))).collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let origins: Vec<(i32, i32, u32, u32)> = caps.iter().map(|c| (c.0, c.1, c.2.width(), c.2.height())).collect();
        // Move the captures into the shots (no second copy of every display).
        let shots: Vec<Shot> = caps.into_iter().zip(pngs).map(|(c, png)| Shot { img: c.2, png }).collect();
        {
            let st = app.state::<AppState>();
            if !st.open.load(Ordering::Relaxed) || st.cap_gen.load(Ordering::Relaxed) != gen { return; }
            *st.shots.lock().unwrap() = shots;
        }
        let a2 = app.clone();
        let _ = app.run_on_main_thread(move || {
            let st = a2.state::<AppState>();
            if !st.open.load(Ordering::Relaxed) || st.cap_gen.load(Ordering::Relaxed) != gen { return; }
            let tmons = a2.available_monitors().unwrap_or_default();
            for (i, (x, y, pw, ph)) in origins.iter().enumerate() {
                // Match the captured display to a window-system monitor (xcap reports points on macOS, pixels on Windows).
                let m = tmons.iter().min_by_key(|m| {
                    let s = m.scale_factor(); let p = m.position();
                    let lx = (p.x as f64 / s) as i32; let ly = (p.y as f64 / s) as i32;
                    ((lx - x).abs() + (ly - y).abs()).min((p.x - x).abs() + (p.y - y).abs()) + (m.size().width as i32 - *pw as i32).abs()
                });
                if let Some(m) = m { eprintln!("[cap] xcap {i}: origin=({x},{y}) px={pw}x{ph}; tauri: pos={:?} size={:?} scale={}", m.position(), m.size(), m.scale_factor()); }
                let (pos, size) = match m { Some(m) => (*m.position(), *m.size()), None => (PhysicalPosition::new(*x, *y), PhysicalSize::new(*pw, *ph)) };
                let url = if auto_full { format!("overlay.html?i={i}&full=1") } else { format!("overlay.html?i={i}") };
                let b = WebviewWindowBuilder::new(&a2, format!("overlay{i}"), WebviewUrl::App(url.into()))
                    .decorations(false).transparent(true).resizable(false).always_on_top(true).skip_taskbar(true).shadow(false)
                    .visible(false).focused(true).title("Tapslate");
                if let Ok(w) = b.build() {
                    // Size first: macOS keeps a window's bottom edge when it is resized.
                    let _ = w.set_size(size); let _ = w.set_position(pos);
                    eprintln!("[cap] window {i}: outer={:?} inner={:?}", w.outer_position(), w.inner_size());
                    #[cfg(target_os = "macos")] mac::raise(&w);
                }
            }
        });
    });
}

fn open_settings(app: &AppHandle, perm: bool) {
    if let Some(w) = app.get_webview_window("settings") { let _ = w.show(); let _ = w.set_focus(); return; }
    let url = if perm { "settings.html?perm=1" } else { "settings.html" };
    let loc = i18n::resolve(&app.state::<AppState>().settings.lock().unwrap().ui_lang);
    let _ = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App(url.into()))
        .title(i18n::t(&loc, "settings_title"))
        .inner_size(520.0, 600.0).resizable(false).visible(false).center().focused(true).build();
}

fn capture_failed(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("settings") { let _ = w.show(); let _ = w.set_focus(); let _ = w.eval("showCaptureError()"); return; }
    let loc = i18n::resolve(&app.state::<AppState>().settings.lock().unwrap().ui_lang);
    let _ = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("settings.html?capfail=1".into()))
        .title(i18n::t(&loc, "settings_title"))
        .inner_size(520.0, 600.0).resizable(false).visible(false).center().focused(true).build();
}

// ---------------- commands ----------------

#[tauri::command]
fn overlay_ready(window: tauri::WebviewWindow) {
    let _ = window.show(); let _ = window.set_focus();
    #[cfg(target_os = "macos")] mac::raise(&window);
}

static SETTINGS_CHROME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[tauri::command]
fn settings_ready(window: tauri::WebviewWindow, height: f64, win_h: f64) {
    let scale = window.scale_factor().unwrap_or(1.0);
    let cur_outer_h = window.outer_size().map(|s| s.height as f64 / scale).unwrap_or(win_h);
    let chrome = if win_h > 0.0 { (cur_outer_h - win_h).clamp(0.0, 80.0) } else { 0.0 };
    SETTINGS_CHROME.store(chrome.round() as u32, Ordering::Relaxed);
    let target = (height + chrome).clamp(320.0, 1200.0);
    let _ = window.set_size(tauri::LogicalSize::new(520.0, target));
    let _ = window.center();
    let _ = window.show();
    let _ = window.set_focus();
}

#[tauri::command]
fn set_settings_height(window: tauri::WebviewWindow, height: f64) {
    let chrome = SETTINGS_CHROME.load(Ordering::Relaxed) as f64;
    let target = (height + chrome).clamp(320.0, 1200.0);
    let _ = window.set_size(tauri::LogicalSize::new(520.0, target));
}

/// Shrinks the overlay to the result frame: (x, y, w, h) in CSS px relative to the overlay's current origin.
#[tauri::command]
fn set_frame(window: tauri::WebviewWindow, x: f64, y: f64, w: f64, h: f64) -> Result<(), String> {
    let s = window.scale_factor().map_err(|e| e.to_string())?;
    let p = window.outer_position().map_err(|e| e.to_string())?;
    let _ = window.set_size(PhysicalSize::new((w * s).round() as u32, (h * s).round() as u32));
    window.set_position(PhysicalPosition::new(p.x + (x * s).round() as i32, p.y + (y * s).round() as i32)).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn log(msg: String) { eprintln!("[ui] {msg}"); }

#[tauri::command]
fn close_all(app: AppHandle) { close_overlays(&app); }

#[tauri::command]
fn cancel_job(app: AppHandle) { app.state::<AppState>().cancel.lock().unwrap().store(true, Ordering::Relaxed); }

/// Closes the overlays on every display except the one the user is selecting on.
#[tauri::command]
fn focus_display(app: AppHandle, index: usize) {
    for (label, w) in app.webview_windows() { if label.starts_with("overlay") && label != format!("overlay{index}") { let _ = w.destroy(); } }
}

#[tauri::command]
async fn translate(app: AppHandle, index: usize, x: f64, y: f64, w: f64, h: f64, scale: f64) -> Result<TrResult, String> {
    let st = app.state::<AppState>();
    let cancel = Arc::new(AtomicBool::new(false));
    *st.cancel.lock().unwrap() = cancel.clone();
    let job = st.job.fetch_add(1, Ordering::Relaxed) + 1;
    let crop = {
        let shots = st.shots.lock().unwrap();
        let s = shots.get(index).ok_or("no_capture")?;
        let r = Rect::new((x * scale).round() as i32, (y * scale).round() as i32, ((x + w) * scale).round() as i32, ((y + h) * scale).round() as i32);
        tapslate_core::img::crop(&s.img, r)
    };
    let (cfg, target) = { let s = st.settings.lock().unwrap(); (s.llm(), s.target_lang.clone()) };
    if !cfg.is_complete() { return Err("llm_config".into()); }
    let orig_png = png_fast(&crop);
    let ocr = st.ocr.clone();
    let cancel_check = cancel.clone();
    let t0 = std::time::Instant::now();
    let res = tauri::async_runtime::spawn_blocking(move || tapslate_core::pipeline::translate(&ocr, &crop, &target, &cfg, &*cancel)).await.map_err(|e| e.to_string())?;
    match res {
        Ok(out) => {
            if cancel_check.load(Ordering::Relaxed) || !st.open.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let png = png_fast(&out.image);
            st.results.lock().unwrap().insert(format!("result/{job}"), png);
            st.results.lock().unwrap().insert(format!("orig/{job}"), orig_png);
            Ok(TrResult { url: format!("result/{job}"), orig: format!("orig/{job}"), items: out.items, ocr_ms: out.ocr_ms, llm_ms: out.llm_ms, total_ms: t0.elapsed().as_millis(), vision: out.vision })
        }
        Err(e) => Err(if e.downcast_ref::<tapslate_core::ocr::Cancelled>().is_some() { "cancelled".into() }
            else if e.downcast_ref::<tapslate_core::pipeline::NoText>().is_some() { "no_text".into() }
            else if let Some(l) = e.downcast_ref::<tapslate_core::llm::LlmError>() { if l.msg == "llm_config" { "llm_config".into() } else { l.msg.clone() } }
            else { e.to_string() }),
    }
}

#[tauri::command]
async fn test_llm(base_url: String, model: String, api_key: String) -> Result<(), String> {
    let cfg = tapslate_core::llm::LlmConfig { base_url, api_key, model };
    tauri::async_runtime::spawn_blocking(move || tapslate_core::llm::test_connection(&cfg))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn copy_text(app: AppHandle, text: String) -> Result<(), String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard().write_text(text).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_settings(app: AppHandle) -> serde_json::Value {
    let s = app.state::<AppState>().settings.lock().unwrap().clone();
    let langs: Vec<_> = tapslate_core::langs::LANGS.iter().map(|l| serde_json::json!({"code": l.0, "name": l.1})).collect();
    serde_json::json!({ "settings": s, "langs": langs, "locale": i18n::resolve(&s.ui_lang), "locales": i18n::LOCALES })
}

#[tauri::command]
fn get_locale(app: AppHandle) -> String { i18n::resolve(&app.state::<AppState>().settings.lock().unwrap().ui_lang) }

#[tauri::command]
fn save_settings(app: AppHandle, settings: Settings) -> Result<(), String> {
    let st = app.state::<AppState>();
    let old = st.settings.lock().unwrap().clone();
    if settings.shortcut != old.shortcut {
        let gs = app.global_shortcut();
        let _ = gs.unregister(old.shortcut.as_str());
        if let Err(e) = gs.register(settings.shortcut.as_str()) {
            let _ = gs.register(old.shortcut.as_str());
            return Err(format!("shortcut: {e}"));
        }
    }
    settings.save(&st.settings_path).map_err(|e| e.to_string())?;
    let relabel = settings.ui_lang != old.ui_lang;
    *st.settings.lock().unwrap() = settings;
    if relabel { let _ = build_tray_menu(&app); }
    Ok(())
}

#[tauri::command]
fn show_settings(app: AppHandle) { close_overlays(&app); open_settings(&app, false); }

/// Asks macOS for Screen Recording (this is what adds Tapslate to the Privacy list), then opens that pane.
#[tauri::command]
fn open_capture_settings() {
    #[cfg(target_os = "macos")]
    {
        if !mac::has_capture_access() { mac::request_capture_access(); }
        let _ = std::process::Command::new("open").arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture").spawn();
    }
}

/// Whether the screen can be read (always true off macOS). A fresh grant often reads false until a restart.
#[tauri::command]
fn capture_status() -> bool {
    #[cfg(target_os = "macos")] { mac::has_capture_access() }
    #[cfg(not(target_os = "macos"))] { true }
}

#[tauri::command]
fn restart_app(app: AppHandle) { app.restart(); }

#[tauri::command]
fn get_autostart(app: AppHandle) -> bool { use tauri_plugin_autostart::ManagerExt; app.autolaunch().is_enabled().unwrap_or(false) }

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let m = app.autolaunch();
    (if enabled { m.enable() } else { m.disable() }).map_err(|e| e.to_string())
}

fn build_tray_menu(app: &AppHandle) -> tauri::Result<()> {
    let st = app.state::<AppState>();
    let (loc, sc) = { let s = st.settings.lock().unwrap(); (i18n::resolve(&s.ui_lang), s.shortcut.clone()) };
    let tr = MenuItem::with_id(app, "translate", i18n::t(&loc, "translate"), true, Some(sc.as_str()))?;
    let full = MenuItem::with_id(app, "translate_full", i18n::t(&loc, "translate_full"), true, None::<&str>)?;
    let set = MenuItem::with_id(app, "settings", i18n::t(&loc, "settings"), true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", i18n::t(&loc, "quit"), true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&tr, &full, &PredefinedMenuItem::separator(app)?, &set, &PredefinedMenuItem::separator(app)?, &quit])?;
    if let Some(t) = app.tray_by_id("main") { t.set_menu(Some(menu))?; }
    Ok(())
}

fn main() {
    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();
    // Windows / Linux: launching Tapslate again (Start menu, desktop shortcut) focuses the running copy's Settings.
    #[cfg(not(target_os = "macos"))]
    { builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| open_settings(app, false))); }
    builder
        // Optional launch at login (toggle in Settings); a login launch passes --autostart and stays in the tray.
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--autostart"])))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().with_handler(|app, _sc, ev| {
            if ev.state == ShortcutState::Pressed { start_capture(app); }
        }).build())
        .register_uri_scheme_protocol("tapslate", |ctx, req| {
            let app = ctx.app_handle();
            let path = req.uri().path().trim_start_matches('/').to_string();
            let st = app.state::<AppState>();
            let body = if let Some(i) = path.strip_prefix("shot/") { i.parse::<usize>().ok().and_then(|i| st.shots.lock().unwrap().get(i).map(|s| s.png.clone())) }
                else { st.results.lock().unwrap().get(&path).cloned() };
            match body {
                Some(b) => tauri::http::Response::builder().header("Content-Type", "image/png").header("Access-Control-Allow-Origin", "*").body(b).unwrap(),
                None => tauri::http::Response::builder().status(404).body(vec![]).unwrap(),
            }
        })
        .invoke_handler(tauri::generate_handler![log, overlay_ready, settings_ready, set_settings_height, set_frame, close_all, cancel_job, focus_display, translate, test_llm, copy_text, get_settings, get_locale, save_settings, open_capture_settings, show_settings, capture_status, restart_app, get_autostart, set_autostart])
        .setup(|app| {
            // macOS keeps the regular Dock icon: clicking it (or opening the app again) shows Settings (RunEvent::Reopen).
            let settings_path = app.path().app_config_dir()?.join("settings.json");
            let settings = Settings::load(&settings_path);
            let ocr = Arc::new(Ocr::new(Models::system()));
            let shortcut = settings.shortcut.clone();
            app.manage(AppState { settings: Mutex::new(settings), settings_path, ocr, shots: Mutex::new(vec![]), results: Mutex::new(HashMap::new()),
                cancel: Mutex::new(Arc::new(AtomicBool::new(false))), job: AtomicU64::new(0), cap_gen: AtomicU64::new(0), open: AtomicBool::new(false) });
            // Warm font discovery in the background; macOS Vision runs via system frameworks without resident model weights.
            std::thread::spawn(|| { tapslate_core::text::warm(); });
            TrayIconBuilder::with_id("main")
                // macOS: monochrome template glyph for the menu bar; Windows/Linux: the colour app icon (a black glyph vanishes on a dark taskbar).
                .icon(tauri::image::Image::from_bytes(if cfg!(target_os = "macos") { include_bytes!("../icons/tray@2x.png") as &[u8] } else { include_bytes!("../icons/64x64.png") as &[u8] })?)
                .icon_as_template(cfg!(target_os = "macos")).tooltip("Tapslate").show_menu_on_left_click(cfg!(target_os = "macos"))
                // Windows / Linux: left click opens Settings, the menu stays on right click. macOS: menu-bar convention (menu on click).
                .on_tray_icon_event(|tray, ev| {
                    if cfg!(target_os = "macos") { return; }
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev { open_settings(tray.app_handle(), false); }
                })
                .on_menu_event(|app, ev| match ev.id().as_ref() {
                    "translate" => start_capture(app), "translate_full" => start_fullscreen_capture(app), "settings" => open_settings(app, false), "quit" => app.exit(0), _ => {}
                })
                .build(app)?;
            build_tray_menu(app.handle())?;
            if let Err(e) = app.global_shortcut().register(shortcut.as_str()) { eprintln!("shortcut {shortcut}: {e}"); }
            // Launching the app (Dock, Launchpad, Finder, Start menu) always shows Settings; closing it leaves the tray app running.
            // macOS lists an app under Privacy → Screen Recording only after it asks: ask once at launch when missing.
            #[cfg(target_os = "macos")]
            let perm = if mac::has_capture_access() { false } else { mac::request_capture_access(); true };
            #[cfg(not(target_os = "macos"))]
            let perm = false;
            let at_login = std::env::args().any(|a| a == "--autostart");
            if perm || !at_login { open_settings(app.handle(), perm); }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("tauri app")
        .run(|_app, ev| match ev {
            tauri::RunEvent::ExitRequested { api, code, .. } => { if code.is_none() { api.prevent_exit(); } }
            // Dock icon click / `open -a Tapslate` while running.
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => open_settings(_app, false),
            _ => {}
        });
}
