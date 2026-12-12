//! `PP-DocLayoutV3` post-processing: labels, NMS, reading order, table merging, vertical check.

use std::cmp::Ordering;

use crate::types::{ImageSize, Need, PixelBox};

/// Default layout detection confidence threshold (matches the bake-off's `run_layout_classic.py`).
pub const LAYOUT_SCORE_THRESHOLD: f32 = 0.45;

/// Default class-agnostic `IoU` NMS threshold (matches `run_layout_classic.py`).
pub const LAYOUT_NMS_IOU_THRESHOLD: f32 = 0.45;

/// Minimum horizontal overlap ratio (against the narrower box) to merge adjacent table boxes.
const TABLE_MERGE_HORIZONTAL_OVERLAP: f32 = 0.50;

/// Minimum pixel vertical gap threshold for merging split table fragments.
const TABLE_MERGE_MIN_GAP_PX: f32 = 40.0;

/// Maximum vertical gap as a fraction of page height for merging split table fragments.
const TABLE_MERGE_MAX_GAP_FRAC: f32 = 0.05;

/// Fraction of text-bearing region area that must be `vertical_text` to flag a whole page.
pub const VERTICAL_PAGE_AREA_RATIO: f32 = 0.50;

/// Official `PP-DocLayoutV3` class list from `inference.yml` (25 classes, indices 0..25).
pub const DOCLAYOUT_LABELS: [&str; 25] = [
    "abstract",
    "algorithm",
    "aside_text",
    "chart",
    "content",
    "display_formula",
    "doc_title",
    "figure_title",
    "footer",
    "footer_image",
    "footnote",
    "formula_number",
    "header",
    "header_image",
    "image",
    "inline_formula",
    "number",
    "paragraph_title",
    "reference",
    "reference_content",
    "seal",
    "table",
    "text",
    "vertical_text",
    "vision_footnote",
];

/// Raw detection emitted by `PP-DocLayoutV3_onnx` (one row of output tensor `[N, 7]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawLayoutBox {
    /// Class index into [`DOCLAYOUT_LABELS`].
    pub class_id: usize,
    /// Detection confidence in `[0.0, 1.0]`.
    pub score: f32,
    /// Left edge in original image pixels.
    pub x1: f32,
    /// Top edge in original image pixels.
    pub y1: f32,
    /// Right edge in original image pixels.
    pub x2: f32,
    /// Bottom edge in original image pixels.
    pub y2: f32,
    /// Logical reading-order rank emitted by `PP-DocLayoutV3`.
    pub reading_order: f32,
}

/// Filtered, NMS-pruned, reading-ordered layout region.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutRegion {
    /// Class name from [`DOCLAYOUT_LABELS`].
    pub label: String,
    /// Detection confidence in `[0.0, 1.0]`.
    pub score: f32,
    /// Clamped pixel bounding box `[x1, y1, x2, y2]`.
    pub bbox: PixelBox,
    /// Logical reading-order key (lower comes first).
    pub reading_order: f32,
}

impl LayoutRegion {
    /// Returns true if this region is purely graphical and skipped by text OCR.
    pub fn is_skipped_image(&self) -> bool {
        matches!(
            self.label.as_str(),
            "image" | "header_image" | "footer_image"
        )
    }

    /// Returns true if this region is vertical text (suppressed in Tier 1).
    pub fn is_vertical(&self) -> bool {
        self.label == "vertical_text"
    }

    /// Returns true if this region represents prose/text (used for vertical-page ratio and prose CER).
    pub fn is_prose_text(&self) -> bool {
        matches!(
            self.label.as_str(),
            "text"
                | "doc_title"
                | "paragraph_title"
                | "abstract"
                | "content"
                | "footnote"
                | "aside_text"
                | "reference"
                | "reference_content"
                | "header"
                | "footer"
                | "figure_title"
                | "vision_footnote"
                | "algorithm"
                | "number"
        )
    }

    /// Returns the intrinsic Tier 2 escalation need dictated by this region's layout label.
    pub fn intrinsic_need(&self) -> Option<Need> {
        match self.label.as_str() {
            "vertical_text" => Some(Need::Vertical),
            "table" => Some(Need::Table),
            "display_formula" => Some(Need::Formula),
            _ => None,
        }
    }
}

/// Maps a `PP-DocLayoutV3` class index to its label name (falling back to `"text"`).
pub fn label_name(class_id: usize) -> &'static str {
    DOCLAYOUT_LABELS.get(class_id).copied().unwrap_or("text")
}

/// Filters raw layout detections, applies class-agnostic `IoU` NMS, merges adjacent tables,
/// and returns regions sorted in logical reading order.
pub fn postprocess_layout(
    raw: &[RawLayoutBox],
    image: ImageSize,
    score_threshold: f32,
    iou_threshold: f32,
) -> Vec<LayoutRegion> {
    // Each box is clamped to the page before NMS, so one that holds nothing of the page
    // never suppresses one that does.
    let mut candidates: Vec<RawLayoutBox> = raw
        .iter()
        .filter(|item| item.score >= score_threshold)
        .filter_map(|&item| clamp_to_page(item, image))
        .collect();

    candidates.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(Ordering::Equal)
    });

    let mut kept: Vec<RawLayoutBox> = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let overlaps = kept
            .iter()
            .any(|existing| raw_iou(candidate, *existing) > iou_threshold);
        if !overlaps {
            kept.push(candidate);
        }
    }

    let mut regions: Vec<LayoutRegion> = kept
        .into_iter()
        .filter_map(|item| to_layout_region(item, image))
        .collect();

    sort_by_reading_order(&mut regions);
    merge_adjacent_tables(&mut regions, image.height);
    sort_by_reading_order(&mut regions);
    regions
}

/// Dominant writing orientation of a page determined from layout regions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageOrientation {
    /// Predominantly horizontal text.
    Horizontal,
    /// At least [`VERTICAL_PAGE_AREA_RATIO`] of text-bearing area is `vertical_text`.
    MostlyVertical,
}

/// Classifies whether `vertical_text` accounts for at least [`VERTICAL_PAGE_AREA_RATIO`]
/// of the page's text-bearing region area.
pub fn page_orientation(regions: &[LayoutRegion]) -> PageOrientation {
    let mut vertical_area: u64 = 0;
    let mut text_area: u64 = 0;
    for region in regions {
        if region.is_vertical() {
            let area = region.bbox.area();
            vertical_area = vertical_area.saturating_add(area);
            text_area = text_area.saturating_add(area);
        } else if region.is_prose_text() {
            text_area = text_area.saturating_add(region.bbox.area());
        }
    }
    if vertical_area > 0
        && text_area > 0
        && ratio_u64(vertical_area, text_area) >= VERTICAL_PAGE_AREA_RATIO
    {
        PageOrientation::MostlyVertical
    } else {
        PageOrientation::Horizontal
    }
}

/// Merges vertically adjacent `table` regions that overlap horizontally without another
/// non-table region sitting strictly between them.
pub fn merge_adjacent_tables(regions: &mut Vec<LayoutRegion>, page_height: u32) {
    let max_gap = TABLE_MERGE_MIN_GAP_PX.max(u32_to_f32(page_height) * TABLE_MERGE_MAX_GAP_FRAC);
    let mut changed = true;
    while changed {
        changed = false;
        let len = regions.len();
        'outer: for i in 0..len {
            if regions[i].label != "table" {
                continue;
            }
            for j in (i + 1)..len {
                if regions[j].label != "table" {
                    continue;
                }
                if tables_should_merge(regions, i, j, max_gap) {
                    let other = regions.remove(j);
                    merge_two_tables(&mut regions[i], &other);
                    changed = true;
                    break 'outer;
                }
            }
        }
    }
}

fn tables_should_merge(
    regions: &[LayoutRegion],
    first: usize,
    second: usize,
    max_gap: f32,
) -> bool {
    let a = regions[first].bbox;
    let b = regions[second].bbox;
    let overlap_x = a.x2().min(b.x2()).saturating_sub(a.x1().max(b.x1()));
    let min_width = a.width().min(b.width());
    if min_width == 0 {
        return false;
    }
    let horizontal_ratio = ratio_u64(u64::from(overlap_x), u64::from(min_width));
    if horizontal_ratio < TABLE_MERGE_HORIZONTAL_OVERLAP {
        return false;
    }

    let (top, bottom) = if a.y1() <= b.y1() { (a, b) } else { (b, a) };
    let vertical_gap = bottom.y1().saturating_sub(top.y2());
    if u32_to_f32(vertical_gap) > max_gap {
        return false;
    }

    // Do not bridge across an intervening non-table text block in the same horizontal band.
    if bottom.y1() > top.y2() {
        let band_x1 = a.x1().min(b.x1());
        let band_x2 = a.x2().max(b.x2());
        for (idx, region) in regions.iter().enumerate() {
            if idx == first || idx == second || region.label == "table" || region.is_skipped_image()
            {
                continue;
            }
            let r = region.bbox;
            let cy = u64::from(r.y1()) + u64::from(r.y2());
            let in_y = cy > u64::from(top.y2()) * 2 && cy < u64::from(bottom.y1()) * 2;
            let x_inter = r.x2().min(band_x2).saturating_sub(r.x1().max(band_x1));
            if in_y && x_inter > 0 {
                return false;
            }
        }
    }
    true
}

fn merge_two_tables(target: &mut LayoutRegion, other: &LayoutRegion) {
    let a = target.bbox;
    let b = other.bbox;
    target.bbox = PixelBox::new(
        a.x1().min(b.x1()),
        a.y1().min(b.y1()),
        a.x2().max(b.x2()),
        a.y2().max(b.y2()),
    );
    target.score = target.score.max(other.score);
    target.reading_order = target.reading_order.min(other.reading_order);
}

/// Sorts by the model's reading order, regions without a finite one last; ties, and the
/// regions without one, go top to bottom, then left to right.
fn sort_by_reading_order(regions: &mut [LayoutRegion]) {
    regions.sort_by(|left, right| {
        let unordered = |region: &LayoutRegion| !region.reading_order.is_finite();
        unordered(left)
            .cmp(&unordered(right))
            .then_with(|| {
                if unordered(left) {
                    Ordering::Equal
                } else {
                    left.reading_order.total_cmp(&right.reading_order)
                }
            })
            .then_with(|| left.bbox.y1().cmp(&right.bbox.y1()))
            .then_with(|| left.bbox.x1().cmp(&right.bbox.x1()))
    });
}

/// `item` with its corners clamped to the page, or `None` when no area of it is on the
/// page (or a corner is not a number).
fn clamp_to_page(item: RawLayoutBox, image: ImageSize) -> Option<RawLayoutBox> {
    let corners = [item.x1, item.y1, item.x2, item.y2];
    if !corners.iter().all(|value| value.is_finite()) {
        return None;
    }
    let width = u32_to_f32(image.width);
    let height = u32_to_f32(image.height);
    let clamped = RawLayoutBox {
        x1: item.x1.clamp(0.0, width),
        y1: item.y1.clamp(0.0, height),
        x2: item.x2.clamp(0.0, width),
        y2: item.y2.clamp(0.0, height),
        ..item
    };
    (clamped.x2 > clamped.x1 && clamped.y2 > clamped.y1).then_some(clamped)
}

fn to_layout_region(item: RawLayoutBox, image: ImageSize) -> Option<LayoutRegion> {
    let x1 = clamp_coord(item.x1, image.width);
    let y1 = clamp_coord(item.y1, image.height);
    let x2 = clamp_coord(item.x2, image.width);
    let y2 = clamp_coord(item.y2, image.height);
    if x2 <= x1 || y2 <= y1 {
        return None;
    }
    Some(LayoutRegion {
        label: label_name(item.class_id).to_owned(),
        score: item.score,
        bbox: PixelBox::new(x1, y1, x2, y2),
        reading_order: item.reading_order,
    })
}

fn raw_iou(a: RawLayoutBox, b: RawLayoutBox) -> f32 {
    let ix1 = a.x1.max(b.x1);
    let iy1 = a.y1.max(b.y1);
    let ix2 = a.x2.min(b.x2);
    let iy2 = a.y2.min(b.y2);
    let inter = (ix2 - ix1).max(0.0) * (iy2 - iy1).max(0.0);
    if inter <= 0.0 {
        return 0.0;
    }
    let area_a = (a.x2 - a.x1).max(0.0) * (a.y2 - a.y1).max(0.0);
    let area_b = (b.x2 - b.x1).max(0.0) * (b.y2 - b.y1).max(0.0);
    inter / (area_a + area_b - inter).max(1e-6)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped finite coordinate in [0, bound] fits in u32"
)]
fn clamp_coord(value: f32, bound: u32) -> u32 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let max_f = u32_to_f32(bound);
    if value >= max_f {
        return bound;
    }
    value.round() as u32
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "image dimensions (< 12_000) convert cleanly to f32"
)]
const fn u32_to_f32(value: u32) -> f32 {
    value as f32
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "ratio of pixel counts/areas only needs f32 precision"
)]
fn ratio_u64(numerator: u64, denominator: u64) -> f32 {
    if denominator == 0 {
        return 0.0;
    }
    (numerator as f32) / (denominator as f32)
}
