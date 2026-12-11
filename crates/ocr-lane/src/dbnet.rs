//! Pure-Rust `DBNet` post-processing: dilation, connected components, fast box scoring,
//! and line quadrilateral extraction.

use std::cmp::Ordering;

use crate::assign::LineQuad;
use crate::geometry::{cross, hypot, min_area_rect, order_points_clockwise};
use crate::types::ImageSize;

/// Default `DBNet` probability binarization threshold (matches `RapidOCR`).
pub const DB_THRESH: f32 = 0.3;

/// Default `DBNet` box mean probability threshold (matches `RapidOCR`).
pub const DB_BOX_THRESH: f32 = 0.5;

/// Default `DBNet` unclip expansion ratio (matches `RapidOCR`).
pub const DB_UNCLIP_RATIO: f32 = 1.6;

/// Maximum candidate components considered per page (matches `RapidOCR`).
pub const DB_MAX_CANDIDATES: usize = 1000;

/// Minimum pre-unclip short side in probability-map pixels.
const MIN_PRE_UNCLIP_SIDE: f32 = 3.0;

/// Minimum post-unclip short side in probability-map pixels.
const MIN_POST_UNCLIP_SIDE: f32 = 5.0;

/// Minimum final box width/height in original image pixels.
const MIN_FINAL_SIDE_PX: f32 = 3.0;

/// Y-coordinate grouping threshold (pixels) for initial box sorting (matches `RapidOCR`).
const BOX_SORT_Y_THRESHOLD: f32 = 10.0;

/// Tunable parameters for `DBNet` bitmap post-processing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DbConfig {
    /// Pixel probability threshold.
    pub thresh: f32,
    /// Minimum mean probability inside a candidate box.
    pub box_thresh: f32,
    /// Polygon expansion factor (`area * unclip_ratio / perimeter`).
    pub unclip_ratio: f32,
    /// Maximum candidate components to process.
    pub max_candidates: usize,
    /// Whether to apply a 2x2 morphological dilation before component extraction.
    pub use_dilation: bool,
}

impl Default for DbConfig {
    fn default() -> Self {
        Self {
            thresh: DB_THRESH,
            box_thresh: DB_BOX_THRESH,
            unclip_ratio: DB_UNCLIP_RATIO,
            max_candidates: DB_MAX_CANDIDATES,
            use_dilation: true,
        }
    }
}

/// Converts a `DBNet` `[1, 1, map_h, map_w]` probability map into sorted original-image
/// text-line quadrilaterals.
pub fn extract_line_quads(
    prob_map: &[f32],
    map_w: usize,
    map_h: usize,
    original: ImageSize,
    config: DbConfig,
) -> Vec<LineQuad> {
    let Some(pixels) = map_w.checked_mul(map_h) else {
        return Vec::new();
    };
    if pixels == 0 || prob_map.len() < pixels || config.max_candidates == 0 {
        return Vec::new();
    }

    let mut mask = vec![0_u8; pixels];
    for (dst, &prob) in mask.iter_mut().zip(prob_map.iter()) {
        *dst = u8::from(prob > config.thresh);
    }
    let bitmap = if config.use_dilation {
        dilate_2x2(&mask, map_w, map_h)
    } else {
        mask
    };

    let components = extract_component_boundaries(&bitmap, map_w, map_h, config.max_candidates);
    let dest_w = u32_to_f32(original.width);
    let dest_h = u32_to_f32(original.height);
    let scale_x = dest_w / usize_to_f32(map_w);
    let scale_y = dest_h / usize_to_f32(map_h);

    let mut quads = Vec::with_capacity(components.len());
    for boundary in components {
        let Some(rect) = min_area_rect(&boundary) else {
            continue;
        };
        if rect.short_side() < MIN_PRE_UNCLIP_SIDE {
            continue;
        }
        let corners = rect.corners_clockwise();
        let score = box_score_fast(prob_map, map_w, map_h, corners);
        // A box whose mean is not a number (a NaN in the map) meets no threshold.
        if !score.is_finite() || score < config.box_thresh {
            continue;
        }
        let expanded = rect.unclip(config.unclip_ratio);
        if expanded.short_side() < MIN_POST_UNCLIP_SIDE {
            continue;
        }
        let mut pts = expanded.corners_clockwise();
        for pt in &mut pts {
            pt[0] = (pt[0] * scale_x).round().clamp(0.0, dest_w - 1.0);
            pt[1] = (pt[1] * scale_y).round().clamp(0.0, dest_h - 1.0);
        }
        let ordered = order_points_clockwise(pts);
        let rect_w = hypot(ordered[0][0] - ordered[1][0], ordered[0][1] - ordered[1][1]);
        let rect_h = hypot(ordered[0][0] - ordered[3][0], ordered[0][1] - ordered[3][1]);
        if rect_w <= MIN_FINAL_SIDE_PX || rect_h <= MIN_FINAL_SIDE_PX {
            continue;
        }
        quads.push(LineQuad {
            points: ordered,
            det_score: score,
        });
    }

    sort_detected_quads(&mut quads);
    quads
}

/// 2x2 morphological dilation matching `OpenCV`'s `cv2.dilate(mask, np.ones((2, 2)))`
/// (default anchor `(1, 1)`).
fn dilate_2x2(mask: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0_u8; w * h];
    for y in 0..h {
        let y0 = y.saturating_sub(1);
        for x in 0..w {
            let x0 = x.saturating_sub(1);
            let hit = mask[y * w + x] | mask[y * w + x0] | mask[y0 * w + x] | mask[y0 * w + x0];
            out[y * w + x] = hit;
        }
    }
    out
}

/// Extracts boundary pixel coordinates for each 8-connected foreground component.
fn extract_component_boundaries(
    bitmap: &[u8],
    w: usize,
    h: usize,
    max_candidates: usize,
) -> Vec<Vec<[f32; 2]>> {
    let mut visited = vec![0_u8; w * h];
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut components = Vec::new();

    for sy in 0..h {
        let row = sy * w;
        for sx in 0..w {
            if bitmap[row + sx] == 0 || visited[row + sx] != 0 {
                continue;
            }
            visited[row + sx] = 1;
            stack.push((sx, sy));
            let mut boundary = Vec::new();
            let mut count = 0_usize;

            while let Some((x, y)) = stack.pop() {
                count += 1;
                if is_boundary_pixel(bitmap, w, h, x, y) {
                    boundary.push([usize_to_f32(x), usize_to_f32(y)]);
                }
                push_neighbors(bitmap, &mut visited, &mut stack, w, h, x, y);
            }

            if count >= 4 && boundary.len() >= 3 {
                components.push(boundary);
                if components.len() >= max_candidates {
                    return components;
                }
            }
        }
    }
    components
}

fn is_boundary_pixel(bitmap: &[u8], w: usize, h: usize, x: usize, y: usize) -> bool {
    x == 0
        || y == 0
        || x + 1 == w
        || y + 1 == h
        || bitmap[y * w + (x - 1)] == 0
        || bitmap[y * w + (x + 1)] == 0
        || bitmap[(y - 1) * w + x] == 0
        || bitmap[(y + 1) * w + x] == 0
}

fn push_neighbors(
    bitmap: &[u8],
    visited: &mut [u8],
    stack: &mut Vec<(usize, usize)>,
    w: usize,
    h: usize,
    x: usize,
    y: usize,
) {
    let x_min = x.saturating_sub(1);
    let x_max = (x + 1).min(w - 1);
    let y_min = y.saturating_sub(1);
    let y_max = (y + 1).min(h - 1);
    for ny in y_min..=y_max {
        let row = ny * w;
        for nx in x_min..=x_max {
            let idx = row + nx;
            if bitmap[idx] != 0 && visited[idx] == 0 {
                visited[idx] = 1;
                stack.push((nx, ny));
            }
        }
    }
}

/// Computes the mean probability inside a convex clockwise quadrilateral `[tl, tr, br, bl]`.
fn box_score_fast(prob_map: &[f32], w: usize, h: usize, quad: [[f32; 2]; 4]) -> f32 {
    let max_x = usize_to_f32(w.saturating_sub(1));
    let max_y = usize_to_f32(h.saturating_sub(1));
    let xmin = quad
        .iter()
        .map(|p| p[0])
        .fold(f32::INFINITY, f32::min)
        .floor()
        .clamp(0.0, max_x);
    let xmax = quad
        .iter()
        .map(|p| p[0])
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil()
        .clamp(0.0, max_x);
    let ymin = quad
        .iter()
        .map(|p| p[1])
        .fold(f32::INFINITY, f32::min)
        .floor()
        .clamp(0.0, max_y);
    let ymax = quad
        .iter()
        .map(|p| p[1])
        .fold(f32::NEG_INFINITY, f32::max)
        .ceil()
        .clamp(0.0, max_y);

    let ix0 = f32_to_usize(xmin);
    let ix1 = f32_to_usize(xmax);
    let iy0 = f32_to_usize(ymin);
    let iy1 = f32_to_usize(ymax);

    let mut sum = 0.0_f32;
    let mut count = 0_usize;
    for y in iy0..=iy1 {
        let fy = usize_to_f32(y);
        let row = y * w;
        for x in ix0..=ix1 {
            let fx = usize_to_f32(x);
            if point_in_convex_quad([fx, fy], quad) {
                sum += prob_map[row + x];
                count += 1;
            }
        }
    }
    if count == 0 {
        0.0
    } else {
        sum / usize_to_f32(count)
    }
}

fn point_in_convex_quad(p: [f32; 2], q: [[f32; 2]; 4]) -> bool {
    let c0 = cross(q[0], q[1], p);
    let c1 = cross(q[1], q[2], p);
    let c2 = cross(q[2], q[3], p);
    let c3 = cross(q[3], q[0], p);
    (c0 >= -1e-4 && c1 >= -1e-4 && c2 >= -1e-4 && c3 >= -1e-4)
        || (c0 <= 1e-4 && c1 <= 1e-4 && c2 <= 1e-4 && c3 <= 1e-4)
}

fn sort_detected_quads(quads: &mut [LineQuad]) {
    if quads.len() <= 1 {
        return;
    }
    quads.sort_by(|a, b| {
        a.points[0][1]
            .partial_cmp(&b.points[0][1])
            .unwrap_or(Ordering::Equal)
    });
    let mut start = 0;
    while start < quads.len() {
        let mut end = start + 1;
        while end < quads.len()
            && quads[end].points[0][1] - quads[end - 1].points[0][1] < BOX_SORT_Y_THRESHOLD
        {
            end += 1;
        }
        quads[start..end].sort_by(|a, b| {
            a.points[0][0]
                .partial_cmp(&b.points[0][0])
                .unwrap_or(Ordering::Equal)
        });
        start = end;
    }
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
    reason = "pixel indices and counts convert cleanly to f32"
)]
const fn usize_to_f32(value: usize) -> f32 {
    value as f32
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "non-negative clamped pixel coordinate fits in usize"
)]
fn f32_to_usize(value: f32) -> usize {
    value.max(0.0) as usize
}
