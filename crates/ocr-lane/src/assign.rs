//! Line-to-region assignment, cross-column box splitting, and reading-order text assembly.

use std::cmp::Ordering;

use crate::layout::LayoutRegion;
use crate::types::{Need, PixelBox, Region, RegionSource};

/// Margin (in pixels) added around a layout box when matching line centers.
pub(crate) const CONTAINMENT_MARGIN_PX: f32 = 4.0;

/// Minimum fraction of a line's area inside a region to assign it by overlap fallback.
pub(crate) const MIN_OVERLAP_FRACTION: f32 = 0.25;

/// Y-coordinate grouping threshold (pixels) for sorting lines within a single region:
/// how far below the line before it a line's top may start and stay in its row.
const LINE_ROW_Y_THRESHOLD: f32 = 10.0;

/// How much of the shorter of two neighbouring lines must overlap the other vertically for
/// them to share a row.
const MIN_ROW_VERTICAL_OVERLAP: f32 = 0.5;

/// Minimum width (pixels) of each half when splitting a line box that bridges two columns.
const MIN_SPLIT_HALF_WIDTH_PX: f32 = 12.0;

/// Whether a Korean page was flagged for dropped Hanja glyphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HanjaFlag {
    /// No dropped-Hanja escalation needed.
    None,
    /// Escalate page for Korean + Hanja recognition.
    Flagged,
}

/// A 4-corner text-line quadrilateral (`[tl, tr, br, bl]`) detected by `DBNet`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineQuad {
    /// Four clockwise corner points `[tl, tr, br, bl]` in original image pixel coordinates.
    pub points: [[f32; 2]; 4],
    /// Detection score from `DBNet`.
    pub det_score: f32,
}

impl LineQuad {
    /// Axis-aligned bounding box `[x1, y1, x2, y2]` of the quadrilateral.
    pub fn aabb(self) -> [f32; 4] {
        let mut x1 = self.points[0][0];
        let mut y1 = self.points[0][1];
        let mut x2 = x1;
        let mut y2 = y1;
        for pt in &self.points[1..] {
            x1 = x1.min(pt[0]);
            y1 = y1.min(pt[1]);
            x2 = x2.max(pt[0]);
            y2 = y2.max(pt[1]);
        }
        [x1, y1, x2, y2]
    }

    /// Center `(cx, cy)` of the quadrilateral's axis-aligned bounding box.
    pub fn center(self) -> (f32, f32) {
        let [x1, y1, x2, y2] = self.aabb();
        (f32::midpoint(x1, x2), f32::midpoint(y1, y2))
    }

    /// Approximate horizontal width in pixels.
    pub fn width(self) -> f32 {
        let [x1, _, x2, _] = self.aabb();
        (x2 - x1).max(0.0)
    }

    /// Approximate vertical height in pixels.
    pub fn height(self) -> f32 {
        let [_, y1, _, y2] = self.aabb();
        (y2 - y1).max(0.0)
    }
}

/// A detected line after CTC recognition.
#[derive(Debug, Clone, PartialEq)]
pub struct RecognizedLine {
    /// Original line quadrilateral.
    pub quad: LineQuad,
    /// Decoded text string.
    pub text: String,
    /// Mean CTC character confidence in `[0.0, 1.0]`.
    pub confidence: f32,
    /// Assigned region index (`None` if orphan outside every layout region).
    pub region_index: Option<usize>,
}

/// Splits any detected line box that spans horizontally separated layout regions (such as
/// a column gutter bridged by whole-page `DBNet`) at every gutter it crosses.
pub fn split_cross_column_lines(lines: &[LineQuad], regions: &[LayoutRegion]) -> Vec<LineQuad> {
    let readable: Vec<&LayoutRegion> = regions
        .iter()
        .filter(|region| !region.is_skipped_image() && !region.is_vertical())
        .collect();

    let mut out = Vec::with_capacity(lines.len());
    for &line in lines {
        match split_at_gutters(line, &readable) {
            Some(pieces) => out.extend(pieces),
            None => out.push(line),
        }
    }
    out
}

/// The pieces of `line` between the gutters of the regions it crosses, left to right, or
/// `None` when it crosses no gutter. A cut leaves both of its sides at least
/// [`MIN_SPLIT_HALF_WIDTH_PX`] wide.
fn split_at_gutters(line: LineQuad, regions: &[&LayoutRegion]) -> Option<Vec<LineQuad>> {
    let [lx1, ly1, lx2, ly2] = line.aabb();
    let cy = f32::midpoint(ly1, ly2);
    let line_h = (ly2 - ly1).max(1.0);

    let mut overlapping: Vec<PixelBox> = regions
        .iter()
        .filter_map(|region| {
            let b = region.bbox;
            let ry1 = u32_to_f32(b.y1());
            let ry2 = u32_to_f32(b.y2());
            let rx1 = u32_to_f32(b.x1());
            let rx2 = u32_to_f32(b.x2());
            let y_ok = cy >= ry1 - CONTAINMENT_MARGIN_PX && cy <= ry2 + CONTAINMENT_MARGIN_PX;
            let x_overlap = (lx2.min(rx2) - lx1.max(rx1)).max(0.0);
            (y_ok && x_overlap >= MIN_SPLIT_HALF_WIDTH_PX && x_overlap >= line_h * 0.5).then_some(b)
        })
        .collect();

    if overlapping.len() < 2 {
        return None;
    }
    overlapping.sort_by_key(|bbox| bbox.x1());

    let mut edges = vec![lx1];
    for pair in overlapping.windows(2) {
        let left = pair[0];
        let right = pair[1];
        // Require the two regions to be horizontally disjoint (a genuine column gutter).
        if left.x2() <= right.x1() + 4 {
            let split_x = f32::midpoint(u32_to_f32(left.x2()), u32_to_f32(right.x1()));
            let piece_start = edges[edges.len() - 1];
            if split_x - piece_start >= MIN_SPLIT_HALF_WIDTH_PX
                && lx2 - split_x >= MIN_SPLIT_HALF_WIDTH_PX
            {
                edges.push(split_x);
            }
        }
    }
    if edges.len() < 2 {
        return None;
    }
    edges.push(lx2);
    let pieces = edges
        .windows(2)
        .map(|span| LineQuad {
            points: [
                [span[0], ly1],
                [span[1], ly1],
                [span[1], ly2],
                [span[0], ly2],
            ],
            det_score: line.det_score,
        })
        .collect();
    Some(pieces)
}

/// Assigns each detected line to the best matching non-skipped layout region index.
///
/// Prefers regions containing the line's center (picking the smallest containing region so
/// nested boxes like formulas/tables win over enclosing containers), falling back to highest
/// overlap fraction above `MIN_OVERLAP_FRACTION`. Returns `None` for lines inside skipped
/// image regions or outside all regions.
pub fn assign_lines_to_regions(lines: &[LineQuad], regions: &[LayoutRegion]) -> Vec<Option<usize>> {
    lines
        .iter()
        .map(|&line| assign_one_line(line, regions))
        .collect()
}

fn assign_one_line(line: LineQuad, regions: &[LayoutRegion]) -> Option<usize> {
    let (cx, cy) = line.center();
    let [lx1, ly1, lx2, ly2] = line.aabb();
    let line_area = ((lx2 - lx1).max(0.0) * (ly2 - ly1).max(0.0)).max(1.0);

    // 1. Center containment: prefer smallest-area containing region.
    let mut best_contained: Option<(usize, u64)> = None;
    for (idx, region) in regions.iter().enumerate() {
        let b = region.bbox;
        let rx1 = u32_to_f32(b.x1()) - CONTAINMENT_MARGIN_PX;
        let ry1 = u32_to_f32(b.y1()) - CONTAINMENT_MARGIN_PX;
        let rx2 = u32_to_f32(b.x2()) + CONTAINMENT_MARGIN_PX;
        let ry2 = u32_to_f32(b.y2()) + CONTAINMENT_MARGIN_PX;
        if cx >= rx1 && cx <= rx2 && cy >= ry1 && cy <= ry2 {
            let area = b.area();
            if best_contained.is_none_or(|(_, best_area)| area < best_area) {
                best_contained = Some((idx, area));
            }
        }
    }
    if let Some((idx, _)) = best_contained {
        return (!regions[idx].is_skipped_image()).then_some(idx);
    }

    // 2. Overlap fallback: highest intersection / line_area above threshold.
    let mut best_overlap: Option<(usize, f32)> = None;
    for (idx, region) in regions.iter().enumerate() {
        if region.is_skipped_image() {
            continue;
        }
        let b = region.bbox;
        let ix1 = lx1.max(u32_to_f32(b.x1()));
        let iy1 = ly1.max(u32_to_f32(b.y1()));
        let ix2 = lx2.min(u32_to_f32(b.x2()));
        let iy2 = ly2.min(u32_to_f32(b.y2()));
        let frac = ((ix2 - ix1).max(0.0) * (iy2 - iy1).max(0.0)) / line_area;
        if frac >= MIN_OVERLAP_FRACTION && best_overlap.is_none_or(|(_, best)| frac > best) {
            best_overlap = Some((idx, frac));
        }
    }
    best_overlap.map(|(idx, _)| idx)
}

/// Sorts lines in reading order within a single horizontal region (top-to-bottom rows,
/// left-to-right within each row).
pub fn sort_region_lines(lines: &mut [&RecognizedLine]) {
    if lines.len() <= 1 {
        return;
    }
    lines.sort_by(|left, right| {
        let ly = left.quad.aabb()[1];
        let ry = right.quad.aabb()[1];
        ly.partial_cmp(&ry).unwrap_or(Ordering::Equal)
    });

    // A row goes on while each line starts within LINE_ROW_Y_THRESHOLD of the line before it
    // and overlaps that line vertically by half the shorter one: a skewed row whose tops
    // drift across the page stays one row, and short rows a few pixels apart, which never
    // overlap, never chain into one.
    let mut row_start = 0;
    while row_start < lines.len() {
        let mut row_end = row_start + 1;
        while row_end < lines.len()
            && shares_row(lines[row_end - 1].quad.aabb(), lines[row_end].quad.aabb())
        {
            row_end += 1;
        }
        lines[row_start..row_end].sort_by(|left, right| {
            let lx = left.quad.aabb()[0];
            let rx = right.quad.aabb()[0];
            lx.partial_cmp(&rx).unwrap_or(Ordering::Equal)
        });
        row_start = row_end;
    }
}

/// Whether a line (its box `[x1, y1, x2, y2]`) continues the row of the line before it.
fn shares_row(previous: [f32; 4], line: [f32; 4]) -> bool {
    let overlap = (previous[3].min(line[3]) - previous[1].max(line[1])).max(0.0);
    let shorter = (previous[3] - previous[1]).min(line[3] - line[1]).max(1.0);
    line[1] - previous[1] < LINE_ROW_Y_THRESHOLD && overlap >= shorter * MIN_ROW_VERTICAL_OVERLAP
}

/// Assembles reading-ordered [`Region`]s and full page text from layout regions and
/// recognized lines.
///
/// Vertical regions (`vertical_text`) always emit empty text and `needs = Some(Need::Vertical)`.
/// Skipped graphical regions (`image`, `header_image`, `footer_image`) are omitted.
/// If no layout regions exist at all, falls back to emitting a single `"text"` region holding
/// all recognized lines in page reading order.
pub fn assemble_regions(
    layout_regions: &[LayoutRegion],
    recognized: &[RecognizedLine],
    page_size: (u32, u32),
    hanja_flag: HanjaFlag,
) -> (Vec<Region>, String) {
    let hanja_flagged = hanja_flag == HanjaFlag::Flagged;
    let mut buckets: Vec<Vec<&RecognizedLine>> = vec![Vec::new(); layout_regions.len()];
    for line in recognized {
        if let Some(idx) = line.region_index
            && idx < buckets.len()
        {
            buckets[idx].push(line);
        }
    }

    let mut regions = Vec::with_capacity(layout_regions.len());
    let mut text_parts = Vec::with_capacity(layout_regions.len());

    for (idx, layout) in layout_regions.iter().enumerate() {
        if layout.is_skipped_image() {
            continue;
        }
        if layout.is_vertical() {
            regions.push(Region {
                label: layout.label.clone(),
                bbox: layout.bbox,
                text: String::new(),
                confidence: layout.score,
                source: RegionSource::Tier1,
                needs: Some(Need::Vertical),
            });
            continue;
        }

        let bucket = &mut buckets[idx];
        sort_region_lines(bucket);
        let text = join_lines(bucket);
        let confidence = if bucket.is_empty() {
            layout.score
        } else {
            mean_confidence(bucket)
        };
        let needs = layout
            .intrinsic_need()
            .or_else(|| (hanja_flagged && layout.is_prose_text()).then_some(Need::Hanja));

        if !text.is_empty() {
            text_parts.push(text.clone());
        }
        regions.push(Region {
            label: layout.label.clone(),
            bbox: layout.bbox,
            text,
            confidence,
            source: RegionSource::Tier1,
            needs,
        });
    }

    // Fallback when layout emitted zero non-skipped regions: keep whole-page lines in order.
    if regions.is_empty() && !recognized.is_empty() {
        let mut all_lines: Vec<&RecognizedLine> = recognized.iter().collect();
        sort_region_lines(&mut all_lines);
        let text = join_lines(&all_lines);
        if !text.is_empty() {
            let confidence = mean_confidence(&all_lines);
            text_parts.push(text.clone());
            regions.push(Region {
                label: "text".to_owned(),
                bbox: PixelBox::new(0, 0, page_size.0, page_size.1),
                text,
                confidence,
                source: RegionSource::Tier1,
                needs: hanja_flagged.then_some(Need::Hanja),
            });
        }
    }

    (regions, text_parts.join("\n\n"))
}

fn join_lines(lines: &[&RecognizedLine]) -> String {
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(line.text.trim());
    }
    out
}

fn mean_confidence(lines: &[&RecognizedLine]) -> f32 {
    if lines.is_empty() {
        return 0.0;
    }
    let sum: f32 = lines.iter().map(|line| line.confidence).sum();
    sum / usize_to_f32(lines.len())
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "small counts and coordinates fit cleanly in f32"
)]
pub(crate) const fn u32_to_f32(value: u32) -> f32 {
    value as f32
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "line count per region is small and fits cleanly in f32"
)]
const fn usize_to_f32(value: usize) -> f32 {
    value as f32
}
