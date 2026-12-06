//! User settings, persisted as JSON in the app's config directory.
use serde::{Deserialize, Serialize};
use std::path::Path;
use tapslate_core::llm::LlmConfig;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub target_lang: String,
    pub base_url: String,
    pub model: String,
    pub api_key: String,
    pub shortcut: String,
    /// "auto" follows the system language.
    pub ui_lang: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { target_lang: "zh-Hans".into(), base_url: String::new(), model: String::new(), api_key: String::new(), shortcut: "Alt+Q".into(), ui_lang: "auto".into() }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let mut s: Settings = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        s.fill_dev_defaults();
        s
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() { std::fs::create_dir_all(d)?; }
        std::fs::write(path, serde_json::to_string_pretty(self).unwrap())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }
    pub fn llm(&self) -> LlmConfig { LlmConfig { base_url: self.base_url.clone(), api_key: self.api_key.clone(), model: self.model.clone() } }

    /// Developer builds (feature `dev-llm`) fill empty LLM fields from the build machine's test config.
    #[cfg(feature = "dev-llm")]
    fn fill_dev_defaults(&mut self) {
        if self.base_url.is_empty() { self.base_url = env!("TAPSLATE_DEV_BASE_URL").into(); }
        if self.api_key.is_empty() { self.api_key = env!("TAPSLATE_DEV_API_KEY").into(); }
        if self.model.is_empty() { self.model = env!("TAPSLATE_DEV_MODEL").into(); }
    }
    #[cfg(not(feature = "dev-llm"))]
    fn fill_dev_defaults(&mut self) {}
}
