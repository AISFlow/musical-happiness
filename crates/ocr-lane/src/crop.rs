//! Image resizing, tensor normalization, and rotated text-line cropping.

use image::RgbImage;

use crate::assign::LineQuad;

/// Target square resolution for `PP-DocLayoutV3_onnx`.
pub const LAYOUT_INPUT_SIZE: u32 = 800;

/// Maximum side length before running whole-page `DBNet` detection (matches `RapidOCR`).
pub const DET_MAX_SIDE_LEN: u32 = 2000;

/// Minimum side length for `DBNet` detection preprocessing (matches `RapidOCR`).
pub const DET_MIN_SIDE_LEN: u32 = 736;

/// Target height for `PP-OCRv5` / `PP-OCRv6` line recognition crops.
pub const REC_INPUT_HEIGHT: u32 = 48;

/// Base reference width for `PP-OCRv5` / `PP-OCRv6` line recognition batches.
pub const REC_BASE_WIDTH: u32 = 320;

/// Aspect ratio threshold above which a cropped line image is rotated 90° CCW.
const VERTICAL_CROP_ROTATE_RATIO: f32 = 1.5;

/// The most pixels a line crop keeps across its text, its short side: the recognizer reads
/// that side at [`REC_INPUT_HEIGHT`], so a taller line is sampled down to it, and one crop
/// holds at most this many rows of 8,192 columns.
pub const MAX_CROP_SHORT_SIDE: u32 = 256;

/// The longest a line crop may be, along the line.
pub const MAX_CROP_LONG_SIDE: u32 = 8192;

/// Resizes an RGB image to `800x800` and packs it into NCHW RGB float32 in `[0.0, 1.0]`
/// for `PP-DocLayoutV3_onnx`.
pub fn prepare_layout_tensor(image: &RgbImage) -> Vec<f32> {
    let dst_w = usize_from_u32(LAYOUT_INPUT_SIZE);
    let dst_h = usize_from_u32(LAYOUT_INPUT_SIZE);
    let plane = dst_w * dst_h;
    let mut tensor = vec![0.0_f32; 3 * plane];
    let (src_w, src_h) = image.dimensions();
    let src_buf = image.as_raw();
    let scale_x = u32_to_f32(src_w) / u32_to_f32(LAYOUT_INPUT_SIZE);
    let scale_y = u32_to_f32(src_h) / u32_to_f32(LAYOUT_INPUT_SIZE);

    for dy in 0..dst_h {
        let sy = (usize_to_f32(dy) + 0.5) * scale_y - 0.5;
        for dx in 0..dst_w {
            let sx = (usize_to_f32(dx) + 0.5) * scale_x - 0.5;
            let [r, g, b] = sample_bilinear(src_buf, src_w, src_h, sx, sy);
            let idx = dy * dst_w + dx;
            tensor[idx] = r * (1.0 / 255.0);
            tensor[plane + idx] = g * (1.0 / 255.0);
            tensor[2 * plane + idx] = b * (1.0 / 255.0);
        }
    }
    tensor
}

/// Computes the multiple-of-32 dimensions used by `DBNet` detection preprocessing: the
/// long side scaled to at most `max_side`, the short side to at least [`DET_MIN_SIDE_LEN`]
/// where the maximum allows it, and the page's aspect kept. Each side is then rounded to
/// the nearest multiple of 32, as `RapidOCR` does, so a side may pass `max_side` by up to
/// 16 pixels (2000 gives 2016).
pub fn det_target_size(src_w: u32, src_h: u32, max_side: u32) -> (u32, u32) {
    let mut w = u32_to_f32(src_w);
    let mut h = u32_to_f32(src_h);
    let max_dim = w.max(h);
    let max_limit = u32_to_f32(max_side);
    if max_dim > max_limit {
        let ratio = max_limit / max_dim;
        w = round_multiple_of_32(w * ratio);
        h = round_multiple_of_32(h * ratio);
    }
    let min_dim = w.min(h);
    let min_limit = u32_to_f32(DET_MIN_SIDE_LEN);
    if min_dim < min_limit {
        // Up toward the minimum short side, but never past the maximum long side: a page
        // longer than max/min (about 2.7:1) keeps its aspect with a shorter short side.
        let ratio = (min_limit / min_dim.max(1.0)).min(max_limit / w.max(h).max(1.0));
        w = round_multiple_of_32(w * ratio);
        h = round_multiple_of_32(h * ratio);
    } else {
        w = round_multiple_of_32(w);
        h = round_multiple_of_32(h);
    }
    (
        f32_to_u32_clamped(w, 32, 4096),
        f32_to_u32_clamped(h, 32, 4096),
    )
}

/// Resizes an RGB image for `DBNet` and packs it into NCHW **BGR** float32 normalized
/// with `(px / 255.0 - 0.5) / 0.5`.
pub fn prepare_det_tensor(image: &RgbImage, max_side: u32) -> (Vec<f32>, u32, u32) {
    let (src_w, src_h) = image.dimensions();
    let (target_w, target_h) = det_target_size(src_w, src_h, max_side);
    let dst_w = usize_from_u32(target_w);
    let dst_h = usize_from_u32(target_h);
    let plane = dst_w * dst_h;
    let mut tensor = vec![0.0_f32; 3 * plane];
    let src_buf = image.as_raw();
    let scale_x = u32_to_f32(src_w) / u32_to_f32(target_w);
    let scale_y = u32_to_f32(src_h) / u32_to_f32(target_h);

    for dy in 0..dst_h {
        let sy = (usize_to_f32(dy) + 0.5) * scale_y - 0.5;
        for dx in 0..dst_w {
            let sx = (usize_to_f32(dx) + 0.5) * scale_x - 0.5;
            let [r, g, b] = sample_bilinear(src_buf, src_w, src_h, sx, sy);
            let idx = dy * dst_w + dx;
            // PaddleOCR DBNet expects BGR channel order normalized to [-1, 1].
            tensor[idx] = b * (2.0 / 255.0) - 1.0;
            tensor[plane + idx] = g * (2.0 / 255.0) - 1.0;
            tensor[2 * plane + idx] = r * (2.0 / 255.0) - 1.0;
        }
    }
    (tensor, target_w, target_h)
}

/// A line crop's size before rotation: the quad's longer top or bottom edge by its longer
/// left or right edge, scaled down by one factor, so that it keeps its aspect, until its
/// short side is at most [`MAX_CROP_SHORT_SIDE`] and its long side at most
/// [`MAX_CROP_LONG_SIDE`].
fn crop_extent(quad: LineQuad) -> (u32, u32) {
    let [tl, tr, br, bl] = quad.points;
    let top_w = hypot(tr[0] - tl[0], tr[1] - tl[1]);
    let bot_w = hypot(br[0] - bl[0], br[1] - bl[1]);
    let left_h = hypot(bl[0] - tl[0], bl[1] - tl[1]);
    let right_h = hypot(br[0] - tr[0], br[1] - tr[1]);
    let crop_w = top_w.max(bot_w).round().max(1.0);
    let crop_h = left_h.max(right_h).round().max(1.0);
    let scale = (u32_to_f32(MAX_CROP_SHORT_SIDE) / crop_w.min(crop_h))
        .min(u32_to_f32(MAX_CROP_LONG_SIDE) / crop_w.max(crop_h))
        .min(1.0);
    let side = |length: f32| f32_to_u32_clamped((length * scale).round(), 1, MAX_CROP_LONG_SIDE);
    (side(crop_w), side(crop_h))
}

/// Whether `quad` is a vertical line, whose crop is turned to be read across.
pub fn is_vertical_line(quad: LineQuad) -> bool {
    let (crop_w, crop_h) = crop_extent(quad);
    is_vertical_crop(crop_w, crop_h)
}

/// Whether a crop of this size is a vertical line, turned to be read across.
fn is_vertical_crop(crop_w: u32, crop_h: u32) -> bool {
    u32_to_f32(crop_h) / u32_to_f32(crop_w) >= VERTICAL_CROP_ROTATE_RATIO
}

/// The size of the image [`crop_line_quad`] makes of `quad`, its rotation included, known
/// without cropping.
pub fn crop_size(quad: LineQuad) -> (u32, u32) {
    let (crop_w, crop_h) = crop_extent(quad);
    if is_vertical_crop(crop_w, crop_h) {
        (crop_h, crop_w)
    } else {
        (crop_w, crop_h)
    }
}

/// Crops a 4-corner text-line quadrilateral `[tl, tr, br, bl]` from `image` into an RGB
/// buffer of [`crop_size`], rotating 90° counter-clockwise if `height / width >= 1.5`
/// (matching `RapidOCR`).
pub fn crop_line_quad(image: &RgbImage, quad: LineQuad) -> RgbImage {
    let [tl, tr, br, bl] = quad.points;
    let (crop_w, crop_h) = crop_extent(quad);
    let (src_w, src_h) = image.dimensions();
    let src_buf = image.as_raw();

    let mut cropped = RgbImage::new(crop_w, crop_h);
    let dst_raw = cropped.as_mut();
    let out_cols = usize_from_u32(crop_w);
    let out_rows = usize_from_u32(crop_h);
    let inv_w = if crop_w > 1 {
        1.0 / u32_to_f32(crop_w - 1)
    } else {
        0.0
    };
    let inv_h = if crop_h > 1 {
        1.0 / u32_to_f32(crop_h - 1)
    } else {
        0.0
    };

    for oy in 0..out_rows {
        let ty = usize_to_f32(oy) * inv_h;
        let one_ty = 1.0 - ty;
        let lx = tl[0] * one_ty + bl[0] * ty;
        let ly = tl[1] * one_ty + bl[1] * ty;
        let rx = tr[0] * one_ty + br[0] * ty;
        let ry = tr[1] * one_ty + br[1] * ty;
        let row_base = oy * out_cols * 3;
        for ox in 0..out_cols {
            let tx = usize_to_f32(ox) * inv_w;
            let sx = lx + (rx - lx) * tx;
            let sy = ly + (ry - ly) * tx;
            let [red, green, blue] = sample_bilinear(src_buf, src_w, src_h, sx, sy);
            let off = row_base + ox * 3;
            dst_raw[off] = f32_to_u8(red);
            dst_raw[off + 1] = f32_to_u8(green);
            dst_raw[off + 2] = f32_to_u8(blue);
        }
    }

    if is_vertical_crop(crop_w, crop_h) {
        rotate_90_ccw(&cropped)
    } else {
        cropped
    }
}

/// Packs a batch of line crops into a single `[B, 3, 48, W]` NCHW **BGR** float32 tensor
/// normalized to `[-1.0, 1.0]` and right-padded with `0.0` (matching `RapidOCR`).
pub fn pack_rec_batch(crops: &[&RgbImage]) -> (Vec<f32>, usize) {
    let img_h = usize_from_u32(REC_INPUT_HEIGHT);
    let mut max_wh = u32_to_f32(REC_BASE_WIDTH) / u32_to_f32(REC_INPUT_HEIGHT);
    for crop in crops {
        let ratio = u32_to_f32(crop.width()) / u32_to_f32(crop.height().max(1));
        if ratio > max_wh {
            max_wh = ratio;
        }
    }
    let batch_w_u32 = f32_to_u32_clamped((u32_to_f32(REC_INPUT_HEIGHT) * max_wh).floor(), 1, 8192);
    let batch_w = usize_from_u32(batch_w_u32);
    let plane = img_h * batch_w;
    let item_stride = 3 * plane;
    let mut tensor = vec![0.0_f32; crops.len() * item_stride];

    for (batch_idx, crop) in crops.iter().enumerate() {
        let (src_w, src_h) = crop.dimensions();
        let src_buf = crop.as_raw();
        let ratio = u32_to_f32(src_w) / u32_to_f32(src_h.max(1));
        let target_w_u32 = f32_to_u32_clamped(
            (u32_to_f32(REC_INPUT_HEIGHT) * ratio).ceil(),
            1,
            batch_w_u32,
        );
        let target_w = usize_from_u32(target_w_u32);
        let scale_x = u32_to_f32(src_w) / u32_to_f32(target_w_u32);
        let scale_y = u32_to_f32(src_h) / u32_to_f32(REC_INPUT_HEIGHT);
        let base = batch_idx * item_stride;

        for dy in 0..img_h {
            let sy = (usize_to_f32(dy) + 0.5) * scale_y - 0.5;
            let row_off = dy * batch_w;
            for dx in 0..target_w {
                let sx = (usize_to_f32(dx) + 0.5) * scale_x - 0.5;
                let [r, g, b] = sample_bilinear(src_buf, src_w, src_h, sx, sy);
                let idx = base + row_off + dx;
                tensor[idx] = b * (2.0 / 255.0) - 1.0;
                tensor[plane + idx] = g * (2.0 / 255.0) - 1.0;
                tensor[2 * plane + idx] = r * (2.0 / 255.0) - 1.0;
            }
        }
    }
    (tensor, batch_w)
}

fn rotate_90_ccw(src: &RgbImage) -> RgbImage {
    let (w, h) = src.dimensions();
    let mut dst = RgbImage::new(h, w);
    for y in 0..h {
        for x in 0..w {
            let pixel = *src.get_pixel(x, y);
            dst.put_pixel(y, w - 1 - x, pixel);
        }
    }
    dst
}

fn sample_bilinear(buf: &[u8], width: u32, height: u32, sx: f32, sy: f32) -> [f32; 3] {
    let max_x = u32_to_f32(width.saturating_sub(1));
    let max_y = u32_to_f32(height.saturating_sub(1));
    let cx = sx.clamp(0.0, max_x);
    let cy = sy.clamp(0.0, max_y);

    let x0 = f32_to_usize(cx.floor());
    let y0 = f32_to_usize(cy.floor());
    let x1 = (x0 + 1).min(usize_from_u32(width).saturating_sub(1));
    let y1 = (y0 + 1).min(usize_from_u32(height).saturating_sub(1));

    let fx = cx - cx.floor();
    let fy = cy - cy.floor();
    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;

    let stride = usize_from_u32(width) * 3;
    let i00 = y0 * stride + x0 * 3;
    let i10 = y0 * stride + x1 * 3;
    let i01 = y1 * stride + x0 * 3;
    let i11 = y1 * stride + x1 * 3;

    let mut rgb = [0.0_f32; 3];
    for c in 0..3 {
        rgb[c] = f32::from(buf[i00 + c]) * w00
            + f32::from(buf[i10 + c]) * w10
            + f32::from(buf[i01 + c]) * w01
            + f32::from(buf[i11 + c]) * w11;
    }
    rgb
}

fn round_multiple_of_32(value: f32) -> f32 {
    ((value / 32.0).round() * 32.0).max(32.0)
}

fn hypot(dx: f32, dy: f32) -> f32 {
    (dx * dx + dy * dy).sqrt()
}

fn usize_from_u32(value: u32) -> usize {
    usize::try_from(value).expect("32-bit image coordinate fits in usize")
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
    reason = "pixel indices (< 12_000) convert cleanly to f32"
)]
const fn usize_to_f32(value: usize) -> f32 {
    value as f32
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped finite coordinate in [min, max] fits in u32"
)]
fn f32_to_u32_clamped(value: f32, min_val: u32, max_val: u32) -> u32 {
    if !value.is_finite() {
        return min_val;
    }
    let clamped = value.clamp(u32_to_f32(min_val), u32_to_f32(max_val));
    clamped as u32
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

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "interpolated channel clamped to [0, 255] fits in u8"
)]
fn f32_to_u8(value: f32) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}
