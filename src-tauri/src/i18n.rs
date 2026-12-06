//! Native UI strings (tray menu & window titles). The web pages use ui/i18n.js; both share the same locale codes.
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
    let s = match (locale, key) {
        (_, "tooltip") => "Tapslate",
        ("zh-Hans", "translate") => "翻译屏幕区域",
        ("zh-Hans", "translate_full") => "翻译全屏",
        ("zh-Hans", "settings") => "设置…",
        ("zh-Hans", "quit") => "退出 Tapslate",
        ("zh-Hans", "about") => "关于 Tapslate",
        ("zh-Hans", "settings_title") => "Tapslate 设置",

        ("zh-Hant", "translate") => "翻譯螢幕區域",
        ("zh-Hant", "translate_full") => "翻譯全螢幕",
        ("zh-Hant", "settings") => "設定…",
        ("zh-Hant", "quit") => "結束 Tapslate",
        ("zh-Hant", "about") => "關於 Tapslate",
        ("zh-Hant", "settings_title") => "Tapslate 設定",

        ("ja", "translate") => "画面領域を翻訳",
        ("ja", "translate_full") => "全画面を翻訳",
        ("ja", "settings") => "設定…",
        ("ja", "quit") => "Tapslate を終了",
        ("ja", "about") => "Tapslate について",
        ("ja", "settings_title") => "Tapslate 設定",

        ("ko", "translate") => "화면 영역 번역",
        ("ko", "translate_full") => "전체 화면 번역",
        ("ko", "settings") => "설정…",
        ("ko", "quit") => "Tapslate 종료",
        ("ko", "about") => "Tapslate 정보",
        ("ko", "settings_title") => "Tapslate 설정",

        ("es", "translate") => "Traducir área de pantalla",
        ("es", "translate_full") => "Traducir pantalla completa",
        ("es", "settings") => "Ajustes…",
        ("es", "quit") => "Salir de Tapslate",
        ("es", "about") => "Acerca de Tapslate",
        ("es", "settings_title") => "Ajustes de Tapslate",

        ("fr", "translate") => "Traduire une zone de l'écran",
        ("fr", "translate_full") => "Traduire tout l'écran",
        ("fr", "settings") => "Réglages…",
        ("fr", "quit") => "Quitter Tapslate",
        ("fr", "about") => "À propos de Tapslate",
        ("fr", "settings_title") => "Réglages de Tapslate",

        ("de", "translate") => "Bildschirmbereich übersetzen",
        ("de", "translate_full") => "Gesamten Bildschirm übersetzen",
        ("de", "settings") => "Einstellungen…",
        ("de", "quit") => "Tapslate beenden",
        ("de", "about") => "Über Tapslate",
        ("de", "settings_title") => "Tapslate-Einstellungen",

        ("pt", "translate") => "Traduzir área da tela",
        ("pt", "translate_full") => "Traduzir tela inteira",
        ("pt", "settings") => "Configurações…",
        ("pt", "quit") => "Sair do Tapslate",
        ("pt", "about") => "Sobre o Tapslate",
        ("pt", "settings_title") => "Configurações do Tapslate",

        ("ru", "translate") => "Перевести область экрана",
        ("ru", "translate_full") => "Перевести весь экран",
        ("ru", "settings") => "Настройки…",
        ("ru", "quit") => "Выйти из Tapslate",
        ("ru", "about") => "О Tapslate",
        ("ru", "settings_title") => "Настройки Tapslate",

        ("ar", "translate") => "ترجمة منطقة من الشاشة",
        ("ar", "translate_full") => "ترجمة الشاشة كاملة",
        ("ar", "settings") => "الإعدادات…",
        ("ar", "quit") => "إنهاء Tapslate",
        ("ar", "about") => "حول Tapslate",
        ("ar", "settings_title") => "إعدادات Tapslate",

        ("hi", "translate") => "स्क्रीन क्षेत्र का अनुवाद करें",
        ("hi", "translate_full") => "पूरी स्क्रीन का अनुवाद करें",
        ("hi", "settings") => "सेटिंग्स…",
        ("hi", "quit") => "Tapslate बंद करें",
        ("hi", "about") => "Tapslate के बारे में",
        ("hi", "settings_title") => "Tapslate सेटिंग्स",

        ("id", "translate") => "Terjemahkan Area Layar",
        ("id", "translate_full") => "Terjemahkan Layar Penuh",
        ("id", "settings") => "Pengaturan…",
        ("id", "quit") => "Keluar dari Tapslate",
        ("id", "about") => "Tentang Tapslate",
        ("id", "settings_title") => "Pengaturan Tapslate",

        ("vi", "translate") => "Dịch vùng màn hình",
        ("vi", "translate_full") => "Dịch toàn màn hình",
        ("vi", "settings") => "Cài đặt…",
        ("vi", "quit") => "Thoát Tapslate",
        ("vi", "about") => "Giới thiệu Tapslate",
        ("vi", "settings_title") => "Cài đặt Tapslate",

        ("th", "translate") => "แปลพื้นที่บนหน้าจอ",
        ("th", "translate_full") => "แปลทั้งหน้าจอ",
        ("th", "settings") => "การตั้งค่า…",
        ("th", "quit") => "ออกจาก Tapslate",
        ("th", "about") => "เกี่ยวกับ Tapslate",
        ("th", "settings_title") => "การตั้งค่า Tapslate",

        ("tr", "translate") => "Ekran Alanını Çevir",
        ("tr", "translate_full") => "Tam Ekranı Çevir",
        ("tr", "settings") => "Ayarlar…",
        ("tr", "quit") => "Tapslate'ten Çık",
        ("tr", "about") => "Tapslate Hakkında",
        ("tr", "settings_title") => "Tapslate Ayarları",

        ("it", "translate") => "Traduci area dello schermo",
        ("it", "translate_full") => "Traduci schermo intero",
        ("it", "settings") => "Impostazioni…",
        ("it", "quit") => "Esci da Tapslate",
        ("it", "about") => "Informazioni su Tapslate",
        ("it", "settings_title") => "Impostazioni di Tapslate",

        (_, "translate") => "Translate Screen Region",
        (_, "translate_full") => "Translate Full Screen",
        (_, "settings") => "Settings…",
        (_, "quit") => "Quit Tapslate",
        (_, "about") => "About Tapslate",
        (_, "settings_title") => "Tapslate Settings",
        _ => "",
    };
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_locales_have_complete_native_strings() {
        let keys = ["translate", "translate_full", "settings", "quit", "about", "tooltip", "settings_title"];
        for &loc in LOCALES {
            for &key in &keys {
                let val = t(loc, key);
                assert!(!val.is_empty(), "missing {loc}.{key}");
                if loc != "en" && key != "tooltip" {
                    assert_ne!(val, t("en", key), "{loc}.{key} fell back to English");
                }
            }
        }
    }
}
