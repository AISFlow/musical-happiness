//! Wire and domain types for the OCR lane HTTP API and recognition pipeline.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Page language recognized or hinted for a scanned page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// Korean (Hangul, optionally mixed with Latin or Hanja).
    Ko,
    /// Japanese (Kana + Kanji + Latin).
    Ja,
    /// Chinese (Hanzi + Latin).
    Zh,
    /// Latin-script or numeric page without CJK/Hangul evidence.
    Latin,
}

impl Language {
    /// Short lowercase wire code (`"ko"`, `"ja"`, `"zh"`, `"latin"`).
    pub const fn as_code(self) -> &'static str {
        match self {
            Self::Ko => "ko",
            Self::Ja => "ja",
            Self::Zh => "zh",
            Self::Latin => "latin",
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_code())
    }
}

/// Error returned when a language hint query parameter is not recognized.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unsupported language hint '{0}'; expected ko, ja, zh, or latin")]
pub struct ParseLanguageError(pub String);

impl FromStr for Language {
    type Err = ParseLanguageError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ko" | "kor" | "korean" => Ok(Self::Ko),
            "ja" | "jp" | "jpn" | "japanese" => Ok(Self::Ja),
            "zh" | "ch" | "zho" | "chinese" => Ok(Self::Zh),
            "latin" | "en" | "eng" | "english" => Ok(Self::Latin),
            _ => Err(ParseLanguageError(raw.to_owned())),
        }
    }
}

/// How the lane arrived at the page's language decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanguageSource {
    /// Decided from visual script and confidence evidence on the page.
    Detected,
    /// Visual evidence was script-ambiguous (e.g. digits/Latin only); hint broke the tie.
    HintTiebreak,
    /// No text or script evidence was found and no hint was provided.
    Default,
    /// Given by the caller and used as is: offline evaluation's oracle. The HTTP API never
    /// forces a language, so a lane's answer never carries it.
    Forced,
}

/// Page-level language classification returned by the lane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LanguageGuess {
    /// Selected page language.
    pub code: Language,
    /// Confidence in `[0.0, 1.0]`.
    pub confidence: f32,
    /// Whether visual detection, a tie-breaking hint, or fallback decided the language.
    pub source: LanguageSource,
}

/// Tier 2 escalation need attached to a region or to the whole page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// Vertical Japanese text; Tier 1 never stores text for these regions.
    Vertical,
    /// Structured table crop for Tier 2 table recognition.
    Table,
    /// Display mathematical formula crop for Tier 2 LaTeX recognition.
    Formula,
    /// Korean page with dropped Hanja glyphs; escalate whole page to Tier 2.
    Hanja,
}

/// Axis-aligned bounding box `[x1, y1, x2, y2]` in original image pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PixelBox(pub [u32; 4]);

impl PixelBox {
    /// Constructs a clamped bounding box `[x1, y1, x2, y2]`.
    pub const fn new(x1: u32, y1: u32, x2: u32, y2: u32) -> Self {
        Self([x1, y1, x2, y2])
    }

    /// Left edge coordinate.
    pub const fn x1(self) -> u32 {
        self.0[0]
    }

    /// Top edge coordinate.
    pub const fn y1(self) -> u32 {
        self.0[1]
    }

    /// Right edge coordinate.
    pub const fn x2(self) -> u32 {
        self.0[2]
    }

    /// Bottom edge coordinate.
    pub const fn y2(self) -> u32 {
        self.0[3]
    }

    /// Width in pixels.
    pub const fn width(self) -> u32 {
        self.0[2].saturating_sub(self.0[0])
    }

    /// Height in pixels.
    pub const fn height(self) -> u32 {
        self.0[3].saturating_sub(self.0[1])
    }

    /// Area in square pixels.
    pub fn area(self) -> u64 {
        u64::from(self.width()).saturating_mul(u64::from(self.height()))
    }
}

/// Which recognition tier produced a region's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionSource {
    /// Produced by Tier 1 classic ONNX recognition (`PP-OCRv5` / `PP-OCRv6`).
    Tier1,
    /// Produced by Tier 2 VLM escalation (`PaddleOCR-VL-1.6` via `llama-server`).
    Tier2,
}

/// One reading-ordered document region in the OCR response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Region {
    /// `PP-DocLayoutV3` class label (e.g. `"text"`, `"table"`, `"vertical_text"`). Horizontal
    /// lines no layout box holds, other than a graphic's labels, are read where they stand,
    /// as a `"text"` region around those read at one place in the order.
    pub label: String,
    /// Region bounding box `[x1, y1, x2, y2]` in original image pixels.
    #[serde(rename = "box")]
    pub bbox: PixelBox,
    /// Recognized text for this region (always empty when `needs == Some(Need::Vertical)`
    /// and `source == RegionSource::Tier1`).
    pub text: String,
    /// Mean recognition confidence in `[0.0, 1.0]` (or layout confidence when text is suppressed).
    pub confidence: f32,
    /// Which recognition tier produced this region's output (`tier1` or `tier2`).
    pub source: RegionSource,
    /// Optional unfulfilled Tier 2 escalation flag for this region.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs: Option<Need>,
}

/// Dimensions of the decoded page image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageSize {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
}

/// Per-stage wall-clock timings in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimingsMs {
    /// PNG/JPEG decode time.
    pub decode: u64,
    /// `PP-DocLayoutV3` layout inference and post-processing time.
    pub layout: u64,
    /// Whole-page `DBNet` text-line detection time.
    pub detect: u64,
    /// Dual-model language probe time.
    pub language_probe: u64,
    /// Line recognition and CTC decoding time.
    pub recognize: u64,
    /// Optional Tier 2 VLM escalation time (`0` when Tier 2 is disabled or unused).
    pub tier2: u64,
    /// Total end-to-end processing time on the worker.
    pub total: u64,
}

/// JSON response returned by `POST /v1/ocr/page`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageResponse {
    /// Detected page language and confidence.
    pub language: LanguageGuess,
    /// Whole-page Tier 2 escalation flags (`vertical` and/or `hanja`).
    pub page_needs: Vec<Need>,
    /// Original page image dimensions.
    pub image: ImageSize,
    /// Document regions in reading order.
    pub regions: Vec<Region>,
    /// Assembled page text in reading order (excluding suppressed vertical regions).
    pub text: String,
    /// Per-stage wall-clock timings in milliseconds.
    pub timings_ms: TimingsMs,
}

/// JSON response returned by `GET /health`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponse {
    /// Always `"ok"` when the HTTP listener is serving.
    pub status: String,
    /// Whether the OCR models are loaded and ready.
    pub ready: bool,
    /// Number of pages currently executing (0 or 1).
    pub in_flight: usize,
    /// Number of pages currently waiting in the queue.
    pub queued: usize,
    /// Maximum queue capacity beyond the active page.
    pub max_queue: usize,
}

/// Structured JSON error payload returned on 4xx/5xx responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// Nested error object.
    pub error: ErrorDetail,
}

/// Machine-readable error code and human-readable message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDetail {
    /// Stable `snake_case` error code.
    pub code: String,
    /// Human-readable explanation.
    pub message: String,
}

impl ErrorBody {
    /// Builds an [`ErrorBody`] from a code and message.
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            error: ErrorDetail {
                code: code.to_owned(),
                message: message.into(),
            },
        }
    }
}
