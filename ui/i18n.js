// UI strings. English is the fallback for every key; add a locale by filling its table.
// Locale codes match src-tauri/src/i18n.rs (the app's 17 locales).
const I18N = {
  "en": {
    hint_select: "Drag to select an area · Esc to cancel",
    hint_size: "{w} × {h} · release to translate",
    translating: "Translating… · Esc to cancel",
    hold: "{s} s · hold to see the original",
    copy: "Copy", copied: "Copied", close: "Close",
    err_no_text: "No text found in this area",
    err_llm_config: "Set up the translation service in Settings first",
    err_network: "Network problem, please try again",
    err_auth: "The API key was rejected (401/403)",
    err_rate: "Too many requests, try again shortly",
    err_server: "The translation service had an error",
    err_generic: "Translation failed: {e}",
    open_settings: "Open Settings",
    s_title: "Settings",
    s_target: "Translate into", s_service: "Translation service (OpenAI-compatible)",
    s_base: "API base URL", s_model: "Model", s_key: "API key", s_key_hint: "Stored only on this computer",
    s_shortcut: "Shortcut", s_shortcut_hint: "Click, then press the new key combination",
    s_ui_lang: "App language", s_auto: "Follow system",
    s_save: "Save", s_saved: "Saved", s_howto: "Press {k} anywhere, drag over the text you want translated.",
    s_perm: "Tapslate needs Screen Recording permission to read the screen. Allow it in System Settings → Privacy & Security → Screen Recording, then restart Tapslate.",
    s_perm_btn: "Open System Settings",
    s_recheck: "Check again", s_relaunch: "Restart Tapslate",
    s_autostart: "Launch at login",
    s_capfail: "Tapslate couldn't read the screen. This happens while a protected window (an admin/UAC prompt, the lock screen or DRM video) is on top, or when screen permission is missing. Close it and press the shortcut again.",
    s_perm_pending: "Not active yet. After allowing Tapslate in System Settings, restart Tapslate.",
  },
  "zh-Hans": {
    hint_select: "拖动框选要翻译的区域 · Esc 取消",
    hint_size: "{w} × {h} · 松开即翻译",
    translating: "正在翻译… · Esc 取消",
    hold: "{s} 秒 · 按住查看原文",
    copy: "复制", copied: "已复制", close: "关闭",
    err_no_text: "这个区域里没有找到文字",
    err_llm_config: "请先在设置中配置翻译服务",
    err_network: "网络异常，请重试",
    err_auth: "API 密钥被拒绝（401/403）",
    err_rate: "请求太频繁，请稍后再试",
    err_server: "翻译服务出错",
    err_generic: "翻译失败：{e}",
    open_settings: "打开设置",
    s_title: "设置",
    s_target: "翻译成", s_service: "翻译服务（兼容 OpenAI 接口）",
    s_base: "API 地址", s_model: "模型", s_key: "API 密钥", s_key_hint: "只保存在这台电脑上",
    s_shortcut: "快捷键", s_shortcut_hint: "点击后按下新的组合键",
    s_ui_lang: "界面语言", s_auto: "跟随系统",
    s_save: "保存", s_saved: "已保存", s_howto: "在任意界面按 {k}，拖动框选要翻译的文字。",
    s_perm: "Tapslate 需要“屏幕录制”权限才能读取屏幕。请在 系统设置 → 隐私与安全性 → 录屏与系统录音 中允许，然后重新启动 Tapslate。",
    s_perm_btn: "打开系统设置",
    s_recheck: "重新检查", s_relaunch: "重新启动 Tapslate",
    s_autostart: "开机自动启动",
    s_capfail: "Tapslate 没能读取屏幕。当受保护的窗口（管理员/UAC 提示、锁屏、受版权保护的视频）位于最前，或缺少屏幕权限时会出现这种情况。请关闭后再按快捷键重试。",
    s_perm_pending: "权限尚未生效。在系统设置中允许 Tapslate 后，请重新启动 Tapslate。",
  },
  "zh-Hant": {}, "ja": {}, "ko": {}, "es": {}, "fr": {}, "de": {}, "pt": {}, "ru": {}, "ar": {}, "hi": {}, "id": {}, "vi": {}, "th": {}, "tr": {}, "it": {},
};
const RTL_LOCALES = ["ar"];
let LOCALE = "en";
function setLocale(l) { LOCALE = I18N[l] ? l : "en"; document.documentElement.lang = LOCALE; document.documentElement.dir = RTL_LOCALES.includes(LOCALE) ? "rtl" : "ltr"; }
function t(key, vars) {
  let s = (I18N[LOCALE] && I18N[LOCALE][key]) || I18N.en[key] || key;
  if (vars) for (const k in vars) s = s.replace("{" + k + "}", vars[k]);
  return s;
}
function applyI18n(root) { (root || document).querySelectorAll("[data-i18n]").forEach(el => el.textContent = t(el.dataset.i18n)); }
const invoke = (...a) => window.__TAURI__.core.invoke(...a);
// Custom protocol for frozen screenshots and results (macOS/Linux vs Windows URL form).
const ASSET = navigator.userAgent.includes("Windows") ? "http://tapslate.localhost/" : "tapslate://localhost/";
