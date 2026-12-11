//! 2D polygon geometry helpers: convex hull, minimum-area oriented rectangle, and clockwise ordering.

/// Oriented minimum-area rectangle represented by center, unit axes, and half-extents.
#[derive(Debug, Clone, Copy)]
pub struct OrientedRect {
    center: [f32; 2],
    axis_u: [f32; 2],
    axis_v: [f32; 2],
    half_u: f32,
    half_v: f32,
}

impl OrientedRect {
    /// Length of the shorter side.
    pub fn short_side(self) -> f32 {
        self.half_u.min(self.half_v) * 2.0
    }

    /// Expands the rectangle outward along both axes by `area * unclip_ratio / perimeter`.
    ///
    /// For any rectangle, this is mathematically identical to offsetting the polygon with
    /// round joins (`pyclipper::JT_ROUND`) and taking its `minAreaRect`.
    #[must_use]
    pub fn unclip(self, unclip_ratio: f32) -> Self {
        let w = self.half_u * 2.0;
        let h = self.half_v * 2.0;
        let perimeter = 2.0 * (w + h);
        let distance = if perimeter > 1e-6 {
            (w * h * unclip_ratio) / perimeter
        } else {
            0.0
        };
        Self {
            half_u: self.half_u + distance,
            half_v: self.half_v + distance,
            ..self
        }
    }

    /// Returns the 4 corners ordered clockwise starting from top-left `[tl, tr, br, bl]`.
    pub fn corners_clockwise(self) -> [[f32; 2]; 4] {
        let ux = self.axis_u[0] * self.half_u;
        let uy = self.axis_u[1] * self.half_u;
        let vx = self.axis_v[0] * self.half_v;
        let vy = self.axis_v[1] * self.half_v;
        let cx = self.center[0];
        let cy = self.center[1];
        let raw = [
            [cx - ux - vx, cy - uy - vy],
            [cx + ux - vx, cy + uy - vy],
            [cx + ux + vx, cy + uy + vy],
            [cx - ux + vx, cy - uy + vy],
        ];
        order_points_clockwise(raw)
    }
}

/// Computes the exact minimum-area oriented bounding rectangle of `points` via
/// Andrew's monotone-chain convex hull and edge-aligned projection calipers.
pub fn min_area_rect(points: &[[f32; 2]]) -> Option<OrientedRect> {
    let hull = convex_hull(points);
    if hull.is_empty() {
        return None;
    }
    if hull.len() < 3 {
        return Some(segment_rect(&hull));
    }

    let mut best: Option<(f32, OrientedRect)> = None;
    let n = hull.len();
    for i in 0..n {
        let p0 = hull[i];
        let p1 = hull[(i + 1) % n];
        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let len = hypot(dx, dy);
        if len < 1e-6 {
            continue;
        }
        let ux = dx / len;
        let uy = dy / len;
        let vx = -uy;
        let vy = ux;

        let mut min_u = f32::INFINITY;
        let mut max_u = f32::NEG_INFINITY;
        let mut min_v = f32::INFINITY;
        let mut max_v = f32::NEG_INFINITY;
        for pt in &hull {
            let pu = pt[0] * ux + pt[1] * uy;
            let pv = pt[0] * vx + pt[1] * vy;
            min_u = min_u.min(pu);
            max_u = max_u.max(pu);
            min_v = min_v.min(pv);
            max_v = max_v.max(pv);
        }

        let extent_u = max_u - min_u;
        let extent_v = max_v - min_v;
        let area = extent_u * extent_v;
        if best.is_none_or(|(best_area, _)| area < best_area) {
            let center_u = f32::midpoint(min_u, max_u);
            let center_v = f32::midpoint(min_v, max_v);
            let center = [center_u * ux + center_v * vx, center_u * uy + center_v * vy];
            best = Some((
                area,
                OrientedRect {
                    center,
                    axis_u: [ux, uy],
                    axis_v: [vx, vy],
                    half_u: extent_u * 0.5,
                    half_v: extent_v * 0.5,
                },
            ));
        }
    }
    best.map(|(_, rect)| rect)
}

/// Orders 4 corner points clockwise starting from top-left `[tl, tr, br, bl]`
/// (matching `RapidOCR::order_points_clockwise`).
pub fn order_points_clockwise(mut pts: [[f32; 2]; 4]) -> [[f32; 2]; 4] {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let (tl, bl) = if pts[0][1] <= pts[1][1] {
        (pts[0], pts[1])
    } else {
        (pts[1], pts[0])
    };
    let (tr, br) = if pts[2][1] <= pts[3][1] {
        (pts[2], pts[3])
    } else {
        (pts[3], pts[2])
    };
    [tl, tr, br, bl]
}

/// 2D cross product `(a - o) x (b - o)`.
pub(crate) fn cross(o: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// Euclidean norm of `(dx, dy)`.
pub(crate) fn hypot(dx: f32, dy: f32) -> f32 {
    (dx * dx + dy * dy).sqrt()
}

/// The rectangle of a hull of one or two points (collinear input): along the segment
/// between them, with no width across it; a point has no length either.
fn segment_rect(hull: &[[f32; 2]]) -> OrientedRect {
    let (start, end) = match hull {
        [only] => (*only, *only),
        [start, end, ..] => (*start, *end),
        [] => ([0.0, 0.0], [0.0, 0.0]),
    };
    let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
    let length = hypot(dx, dy);
    let axis_u = if length > 0.0 {
        [dx / length, dy / length]
    } else {
        [1.0, 0.0]
    };
    OrientedRect {
        center: [
            f32::midpoint(start[0], end[0]),
            f32::midpoint(start[1], end[1]),
        ],
        axis_u,
        axis_v: [-axis_u[1], axis_u[0]],
        half_u: length * 0.5,
        half_v: 0.0,
    }
}

/// Andrew's monotone chain 2D convex hull.
fn convex_hull(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() <= 2 {
        return pts;
    }

    let mut lower: Vec<[f32; 2]> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }

    let mut upper: Vec<[f32; 2]> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }

    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}
