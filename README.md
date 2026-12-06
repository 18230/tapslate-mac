# Tapslate Desktop

Translate anything on your screen, in place. Press a shortcut, drag a rectangle, and Tapslate reads the text in
that region with on-device OCR, translates it with an LLM that sees the whole region for context, and draws the
translation right over the original — same position, colours and type size. Hold the mouse to peek at the
original; press Esc to close.

Desktop companion of [Tapslate for Android](https://github.com/18230/tapslate-android). macOS first, Windows next,
from one codebase.

## Features

- Menu-bar / tray app with a global shortcut (default **⌥Q** / **Alt+Q**)
- Frozen, dimmed full-screen selection on every display at native (HiDPI) resolution
- On-device OCR: PaddleOCR PP-OCRv6 small detection + recognition (Chinese, Japanese, English, Latin scripts) plus
  PP-OCRv5 script recognisers for Korean, Cyrillic, Thai, Arabic and Devanagari — nothing but the recognised text
  leaves your machine (Arabic/Thai/Devanagari regions send a small greyscale strip image to the model instead)
- One context-aware LLM request per region (any OpenAI-compatible chat-completions endpoint)
- In-place rendering: background and ink colour sampled from the screenshot, one size per text style,
  shrink-to-fit, right-to-left sources reflowed for left-to-right targets
- 35 target languages; UI strings in an i18n table (English and 简体中文 today)

## Stack

Tauri 2 · Rust · ONNX Runtime (`ort`) · cosmic-text · xcap

```
crates/tapslate-core   OCR (ocr.rs, engine.rs), paragraph grouping (layout.rs), LLM client (llm.rs),
                       renderer (render.rs, text.rs), pipeline.rs
crates/tapslate-cli    headless harness: PNG + rect in, rendered PNG out, timings
src-tauri              the app: tray, shortcut, capture, overlay windows, settings
ui                     overlay / result / settings pages (plain HTML + JS, no bundler)
models/ocr             ONNX models and dictionaries (~73 MB)
```

## Build

Requirements: Rust (stable), the Tauri CLI (`cargo install tauri-cli --version "^2"`), and on Windows the
WebView2 runtime and MSVC build tools. ONNX Runtime binaries are downloaded by `ort` at build time.

```bash
cargo tauri dev            # run the app
cargo tauri build          # .app / .dmg on macOS, .msi / .exe on Windows
cargo run --release -p tapslate-cli -- in.png out.png --rect 0,0,800,600 --lang zh-Hans --llm llm.properties
```

On macOS, grant **Screen Recording** to Tapslate (System Settings → Privacy & Security) the first time you use it.

## Configuration

Open **Settings…** from the menu-bar icon: target language, LLM base URL, model and API key, and the shortcut.
Settings are stored in the app's config directory (`~/Library/Application Support/com.tapslate.desktop/` on
macOS, `%APPDATA%\com.tapslate.desktop\` on Windows). No endpoint or key is built into release builds.

For development, the `dev-llm` cargo feature pre-fills empty settings from `~/.screentranslator/llm.properties`
(`baseUrl=`, `apiKey=`, `model=`) at build time; never enable it for release builds.

## License

© 2026 Tapslate. All rights reserved. The bundled PaddleOCR models are © PaddlePaddle Authors, Apache-2.0.
