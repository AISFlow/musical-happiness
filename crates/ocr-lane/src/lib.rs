//! Tier 1 scanned-paper OCR lane service for Korean, Japanese, and Chinese scans.
//!
//! Runs `PP-DocLayoutV3` layout analysis and classic ONNX OCR (`PP-OCRv5` Korean and
//! `PP-OCRv6` small) in pure Rust over ONNX Runtime, returning reading-ordered regions,
//! detected page language, and Tier 2 escalation flags.

pub mod assign;
pub mod auth;
pub mod crop;
pub mod ctc;
pub mod dbnet;
pub mod engine;
pub mod geometry;
pub mod hanja;
pub mod http;
pub mod image_guard;
pub mod language;
pub mod layout;
pub mod limits;
mod model_contract;
mod onnx_ops;
mod page_worker;
pub mod placement;
pub mod probe;
pub mod ready;
pub mod types;
