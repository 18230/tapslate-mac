fn main() {
    // dev-llm: bake the developer's local test endpoint into DEV builds only (never in release / CI builds).
    if std::env::var("CARGO_FEATURE_DEV_LLM").is_ok() {
        let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default();
        let path = format!("{home}/.screentranslator/llm.properties");
        println!("cargo:rerun-if-changed={path}");
        let txt = std::fs::read_to_string(&path).unwrap_or_default();
        for (k, env) in [("baseUrl", "TAPSLATE_DEV_BASE_URL"), ("apiKey", "TAPSLATE_DEV_API_KEY"), ("model", "TAPSLATE_DEV_MODEL")] {
            let v = txt.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap_or("").trim();
            println!("cargo:rustc-env={env}={v}");
        }
    }
    tauri_build::build()
}
