//! Where the lines the layout found no box for are read: [`place_lines`].

use std::collections::BTreeMap;

use crate::assign::{
    CONTAINMENT_MARGIN_PX, LineQuad, MIN_OVERLAP_FRACTION, assign_lines_to_regions, u32_to_f32,
};
use crate::crop::is_vertical_line;
use crate::layout::LayoutRegion;
use crate::types::PixelBox;

/// The widest a line beside a graphic may be, in multiples of its height, and still be one
/// of its labels (an axis tick, a unit, a panel letter) rather than text beside it.
const MAX_LABEL_ASPECT: f32 = 3.0;

/// Assigns each line to a region, as [`assign_lines_to_regions`] does, and reads the
/// horizontal lines the layout found no box for where they stand on the page.
///
/// Each such line is read next to the layout region that shares some of its width: after
/// the nearer of the regions above it or before the nearer below it; with regions only
/// above, after the last of them in reading order (a footer), and with regions only below,
/// before the first (a running header). A line that shares no region's width comes after
/// the last region above it, or first. The lines read at one place become one `text`
/// region, inserted into `regions` there; the indices returned are those of the grown list.
///
/// Left without a region, and so not read: a vertical line, a line over a skipped graphic,
/// and a graphic's label drawn outside its box (a few glyphs beside the graphic, nearer to
/// it than to any region read). With no layout region at all, nothing is added: every line
/// is read and kept by the whole-page fallback.
pub fn place_lines(lines: &[LineQuad], regions: &mut Vec<LayoutRegion>) -> Vec<Option<usize>> {
    let assignments = assign_lines_to_regions(lines, regions);
    if regions.is_empty() {
        return assignments;
    }
    // The lines read before each region (the last place: after every region).
    let mut places: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (idx, &line) in lines.iter().enumerate() {
        if assignments[idx].is_none()
            && !is_vertical_line(line)
            && !over_skipped_graphic(line, regions)
            && !is_graphic_label(line, regions)
        {
            places.entry(place_of(line, regions)).or_default().push(idx);
        }
    }
    if places.is_empty() {
        return assignments;
    }

    let layout = std::mem::take(regions);
    let count = layout.len();
    let orders: Vec<f32> = layout.iter().map(|region| region.reading_order).collect();
    let mut moved_to = Vec::with_capacity(count);
    let mut read_at = vec![None; lines.len()];
    let mut layout = layout.into_iter();
    for place in 0..=count {
        if let Some(group) = places.remove(&place)
            && let Some(bbox) = bounding_box(group.iter().map(|&idx| lines[idx]))
        {
            for &idx in &group {
                read_at[idx] = Some(regions.len());
            }
            regions.push(LayoutRegion {
                label: "text".to_owned(),
                score: 0.0,
                bbox,
                // That of the region it is read before, so the list stays in order.
                reading_order: orders[place.min(count - 1)],
            });
        }
        if let Some(region) = layout.next() {
            moved_to.push(regions.len());
            regions.push(region);
        }
    }
    assignments
        .into_iter()
        .zip(read_at)
        .map(|(assigned, added)| assigned.map(|idx| moved_to[idx]).or(added))
        .collect()
}

/// Before which region (by index; `regions.len()` for after all) a line outside every
/// region is read. See [`place_lines`].
fn place_of(line: LineQuad, regions: &[LayoutRegion]) -> usize {
    let [x1, y1, x2, y2] = line.aabb();
    let center_y = f32::midpoint(y1, y2);
    let mut nearest_above: Option<(f32, usize)> = None;
    let mut last_above = None;
    let mut nearest_below: Option<(f32, usize)> = None;
    let mut first_below = None;
    for (idx, region) in regions.iter().enumerate() {
        let [rx1, ry1, rx2, ry2] = region.bbox.0.map(u32_to_f32);
        if x2.min(rx2) <= x1.max(rx1) {
            continue;
        }
        if f32::midpoint(ry1, ry2) <= center_y {
            let gap = (y1 - ry2).max(0.0);
            if nearest_above.is_none_or(|(best, _)| gap < best) {
                nearest_above = Some((gap, idx));
            }
            last_above = Some(idx);
        } else {
            let gap = (ry1 - y2).max(0.0);
            if nearest_below.is_none_or(|(best, _)| gap < best) {
                nearest_below = Some((gap, idx));
            }
            first_below.get_or_insert(idx);
        }
    }
    match (nearest_above, nearest_below, last_above, first_below) {
        (Some((above_gap, above)), Some((below_gap, below)), _, _) => {
            if above_gap <= below_gap {
                above + 1
            } else {
                below
            }
        }
        (_, _, Some(last), _) => last + 1,
        (_, _, None, Some(first)) => first,
        (_, _, None, None) => regions
            .iter()
            .rposition(|region| {
                let [_, ry1, _, ry2] = region.bbox.0.map(u32_to_f32);
                f32::midpoint(ry1, ry2) <= center_y
            })
            .map_or(0, |idx| idx + 1),
    }
}

/// Whether `line` lies in a skipped graphic: its center inside one, or at least
/// [`MIN_OVERLAP_FRACTION`] of it over one.
fn over_skipped_graphic(line: LineQuad, regions: &[LayoutRegion]) -> bool {
    let (cx, cy) = line.center();
    let [lx1, ly1, lx2, ly2] = line.aabb();
    let line_area = ((lx2 - lx1).max(0.0) * (ly2 - ly1).max(0.0)).max(1.0);
    regions
        .iter()
        .filter(|region| region.is_skipped_image())
        .any(|region| {
            let [rx1, ry1, rx2, ry2] = region.bbox.0.map(u32_to_f32);
            let center_inside = cx >= rx1 - CONTAINMENT_MARGIN_PX
                && cx <= rx2 + CONTAINMENT_MARGIN_PX
                && cy >= ry1 - CONTAINMENT_MARGIN_PX
                && cy <= ry2 + CONTAINMENT_MARGIN_PX;
            let overlap =
                (lx2.min(rx2) - lx1.max(rx1)).max(0.0) * (ly2.min(ry2) - ly1.max(ry1)).max(0.0);
            center_inside || overlap / line_area >= MIN_OVERLAP_FRACTION
        })
}

/// Whether a line outside every region is a label of a skipped graphic, drawn outside its
/// box: a few glyphs (at most [`MAX_LABEL_ASPECT`] times as wide as tall) beside the
/// graphic (sharing some of its height or width), and nearer to it than to any region that
/// is read. A line of text beside a graphic is wider, and stays.
fn is_graphic_label(line: LineQuad, regions: &[LayoutRegion]) -> bool {
    let [x1, y1, x2, y2] = line.aabb();
    if x2 - x1 > MAX_LABEL_ASPECT * (y2 - y1) {
        return false;
    }
    let gap = |region: &LayoutRegion| {
        let [rx1, ry1, rx2, ry2] = region.bbox.0.map(u32_to_f32);
        let across = (rx1 - x2).max(x1 - rx2).max(0.0);
        let down = (ry1 - y2).max(y1 - ry2).max(0.0);
        across.hypot(down)
    };
    let beside = |region: &LayoutRegion| {
        let [rx1, ry1, rx2, ry2] = region.bbox.0.map(u32_to_f32);
        y2.min(ry2) > y1.max(ry1) || x2.min(rx2) > x1.max(rx1)
    };
    let nearest_read = regions
        .iter()
        .filter(|region| !region.is_skipped_image())
        .map(gap)
        .fold(f32::INFINITY, f32::min);
    regions
        .iter()
        .filter(|region| region.is_skipped_image() && beside(region))
        .any(|graphic| gap(graphic) < nearest_read)
}

/// The pixel box around `lines`, or `None` for no lines.
fn bounding_box(lines: impl Iterator<Item = LineQuad>) -> Option<PixelBox> {
    let mut bounds: Option<[f32; 4]> = None;
    for line in lines {
        let [x1, y1, x2, y2] = line.aabb();
        bounds = Some(bounds.map_or([x1, y1, x2, y2], |[bx1, by1, bx2, by2]| {
            [bx1.min(x1), by1.min(y1), bx2.max(x2), by2.max(y2)]
        }));
    }
    let [x1, y1, x2, y2] = bounds?;
    Some(PixelBox::new(
        pixel(x1.floor()),
        pixel(y1.floor()),
        pixel(x2.ceil()),
        pixel(y2.ceil()),
    ))
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a line's whole-pixel coordinate, clamped to 0 and the page's u32 range"
)]
fn pixel(value: f32) -> u32 {
    value.clamp(0.0, 4_294_967_040.0) as u32
}
