//! Tapslate core: on-device PaddleOCR, paragraph grouping, LLM translation and in-place rendering.
#![allow(non_snake_case)]
pub mod engine;
pub mod img;
pub mod langs;
pub mod layout;
pub mod llm;
pub mod ocr;
pub mod pipeline;
pub mod render;
pub mod text;

pub use image;
