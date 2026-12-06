# Tapslate for macOS

Translate anything on your screen, in place. Press a shortcut and drag a rectangle—or click **Translate Full Screen** in the menu bar—and Tapslate reads the text on-device with macOS Vision OCR, translates it with an LLM that sees the whole region for context, and draws the translation right over the original at the same position, colours, and type size. Hold the mouse button to peek at the original; press Esc to close.

macOS companion of [Tapslate for Android](https://github.com/18230/tapslate-android). The Windows version lives in its own repository.

## Features

- **Menu-bar & Dock app**: clicking the Dock icon opens Settings; trigger region selection via global shortcut (default **⌥Q**) or **Translate Full Screen** directly from the menu bar
- **Native HiDPI capture**: frozen, dimmed selection overlay across displays, or one-click full-screen translation on the active display
- **On-device macOS Vision OCR**: powered by Apple's `Vision.framework` (`VNRecognizeTextRequest` with `Accurate` recognition and automatic language detection across Apple's supported scripts—33 locales/variants on modern macOS including Chinese, Japanese, Korean, English, European Latin scripts, Cyrillic, Arabic, Thai, Vietnamese, and Devanagari). Zero bundled model weights (~15 MB `.app`, ~6 MB `.dmg`), hardware-accelerated on Apple Silicon, and automatically adopts newer OS OCR revisions (`currentRevision`)
- **Context-aware LLM translation**: one request per region via any OpenAI-compatible `/chat/completions` endpoint, with persistent HTTP connection pooling and automatic backoff retries on transient rate/server errors
- **In-place rendering**: background and ink colours sampled from the screenshot, matched alignment and weight, one harmonised size per text style, shrink-to-fit, and RTL sources reflowed for LTR targets
- **Multilingual UI & targets**: 35 translation target languages; full UI and menu-bar localization across **17 languages** (`en`, `zh-Hans`, `zh-Hant`, `ja`, `ko`, `es`, `fr`, `de`, `pt`, `ru`, `ar`, `hi`, `id`, `vi`, `th`, `tr`, `it`) in a scrollbar-free, auto-sizing Settings window

## Stack

Tauri 2 · Rust · macOS Vision Framework (`Objective-C` / ARC bridge) · `cosmic-text` · `xcap`

```text
crates/tapslate-core   macOS Vision OCR (vision_ocr.m, ocr.rs, engine.rs),
                       paragraph grouping (layout.rs), LLM client (llm.rs),
                       in-place renderer (render.rs, text.rs), pipeline.rs
crates/tapslate-cli    headless harness: PNG + rect in, rendered PNG out, timings
src-tauri              desktop app: tray, global shortcut, capture, overlays, settings, i18n
ui                     overlay / result / settings pages (plain HTML + JS, no bundler)
```

## Build

Requirements: macOS 12+ (macOS 13+ recommended for automatic multi-language detection), Xcode Command Line Tools, Rust (stable), and the Tauri CLI (`cargo install tauri-cli --version "^2"`).

```bash
cargo test --workspace     # run unit & macOS Vision OCR tests
cargo tauri dev            # run the app in development
cargo tauri build          # build Tapslate.app and .dmg
cargo run --release -p tapslate-cli -- in.png out.png --rect 0,0,800,600 --lang zh-Hans --llm llm.properties
```

Grant **Screen Recording** to Tapslate (**System Settings → Privacy & Security → Screen & System Audio Recording**); Tapslate asks on first launch and Settings offers **Check again** / **Restart** buttons. Ad-hoc signed builds change identity on every rebuild and lose the permission grant, so sign local builds with a stable certificate in your login keychain, e.g.:

```bash
APPLE_SIGNING_IDENTITY="Tapslate Local Signing" cargo tauri build
```

## Configuration

Open **Settings…** from the menu-bar icon (or click the Dock icon) to configure:

- **Translate into**: 35 target languages
- **Shortcut**: global hotkey for region translation
- **App language**: follow system or choose from 17 UI languages
- **Launch at login**: optional autostart toggle
- **Translation service**: OpenAI-compatible API base URL, model, and API key, with a **Test** button next to **Save** to verify connectivity immediately

Settings are stored locally in `~/Library/Application Support/com.tapslate.desktop/settings.json` (with `0600` permissions on Unix). No endpoint or API key is bundled in release builds.

For development, the `dev-llm` cargo feature pre-fills empty settings from `~/.screentranslator/llm.properties` (`baseUrl=`, `apiKey=`, `model=`) at build time; never enable it for release builds.

## License

© 2026 Tapslate. All rights reserved.
