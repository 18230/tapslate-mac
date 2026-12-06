//! Native UI strings (tray menu). The web pages use ui/i18n.js; both share the same locale codes.
pub const LOCALES: &[&str] = &["en", "zh-Hans", "zh-Hant", "ja", "ko", "es", "fr", "de", "pt", "ru", "ar", "hi", "id", "vi", "th", "tr", "it"];

/// Resolves "auto" (system language) or an explicit code to one of LOCALES.
pub fn resolve(pref: &str) -> String {
    let raw = if pref == "auto" || pref.is_empty() { sys_locale::get_locale().unwrap_or_else(|| "en".into()) } else { pref.to_string() };
    let l = raw.replace('_', "-");
    let lower = l.to_lowercase();
    if lower.starts_with("zh") {
        return if lower.contains("hant") || lower.ends_with("-tw") || lower.ends_with("-hk") || lower.ends_with("-mo") { "zh-Hant".into() } else { "zh-Hans".into() };
    }
    let base = lower.split('-').next().unwrap_or("en");
    LOCALES.iter().find(|c| c.to_lowercase() == base).map(|c| c.to_string()).unwrap_or_else(|| "en".into())
}

pub fn t(locale: &str, key: &str) -> String {
    let zh = |k: &str| -> Option<&'static str> { Some(match k {
        "translate" => "翻译屏幕区域", "settings" => "设置…", "quit" => "退出 Tapslate", "about" => "关于 Tapslate", "tooltip" => "Tapslate", _ => return None }) };
    let en = |k: &str| -> &'static str { match k {
        "translate" => "Translate Screen Region", "settings" => "Settings…", "quit" => "Quit Tapslate", "about" => "About Tapslate", "tooltip" => "Tapslate", _ => "" } };
    match locale { "zh-Hans" | "zh-Hant" => zh(key).map(|s| s.to_string()).unwrap_or_else(|| en(key).into()), _ => en(key).into() }
}
