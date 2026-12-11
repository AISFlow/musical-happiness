//! Magic-byte sniffing, header-only pixel-cap checking, and safe PNG/JPEG decoding.

use std::borrow::Cow;
use std::io::Cursor;

use image::{DynamicImage, ImageFormat, ImageReader, Limits, Rgb, RgbImage};

use crate::types::ImageSize;

/// Default maximum encoded HTTP body size (20 MiB).
pub const DEFAULT_MAX_BODY_BYTES: usize = 20 * 1024 * 1024;

/// Default maximum total decoded pixels (25 MP; covers 400 dpi A4 with margin).
pub const DEFAULT_MAX_PIXELS: u64 = 25_000_000;

/// Default maximum single image side length in pixels.
pub const DEFAULT_MAX_SIDE: u32 = 12_000;

/// Maximum memory budget handed to the image decoder as defense in depth (256 MiB).
const MAX_DECODER_ALLOC_BYTES: u64 = 256 * 1024 * 1024;

/// PNG 8-byte signature.
const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Where a PNG's IHDR chunk ends: the signature, the chunk's length and type, and its 13
/// bytes of data (the CRC follows).
const PNG_IHDR_END: usize = 8 + 4 + 4 + 13;

/// The PNG chunks whose data is zlib-compressed and that the OCR pipeline never reads: the
/// colour profile and the compressed text. The decoder would inflate them while it reads
/// the header, so they are left out before it runs.
const PNG_INFLATED_METADATA: [&[u8; 4]; 3] = [b"iCCP", b"zTXt", b"iTXt"];

/// JPEG SOI + marker prefix.
const JPEG_MAGIC: [u8; 3] = [0xFF, 0xD8, 0xFF];

/// Accepted image container formats (identified strictly by magic bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcceptedFormat {
    /// PNG image (`image/png`).
    Png,
    /// JPEG image (`image/jpeg`).
    Jpeg,
}

impl AcceptedFormat {
    /// Maps to `image::ImageFormat`.
    const fn to_image_format(self) -> ImageFormat {
        match self {
            Self::Png => ImageFormat::Png,
            Self::Jpeg => ImageFormat::Jpeg,
        }
    }
}

/// Configurable image input limits checked before decoding pixel data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageLimits {
    /// Maximum encoded byte length.
    pub max_body_bytes: usize,
    /// Maximum total pixel count (`width * height`).
    pub max_pixels: u64,
    /// Maximum width or height in pixels.
    pub max_side: u32,
}

impl Default for ImageLimits {
    fn default() -> Self {
        Self {
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            max_pixels: DEFAULT_MAX_PIXELS,
            max_side: DEFAULT_MAX_SIDE,
        }
    }
}

/// Reason an incoming page image was refused.
#[derive(Debug, thiserror::Error)]
pub enum ImageError {
    /// Body was empty.
    #[error("request body is empty")]
    EmptyBody,
    /// Encoded payload exceeded the configured byte limit.
    #[error("image body is {actual} bytes, exceeding limit of {limit} bytes")]
    BodyTooLarge {
        /// Actual byte count received.
        actual: usize,
        /// Configured cap.
        limit: usize,
    },
    /// Magic bytes did not match PNG or JPEG.
    #[error("unsupported image format; only PNG and JPEG are accepted")]
    UnsupportedFormat,
    /// Header dimensions exceeded the pixel or side cap (decompression bomb guard).
    #[error(
        "image dimensions {width}x{height} ({pixels} pixels) exceed limit of {max_pixels} pixels (max side {max_side})"
    )]
    PixelCapExceeded {
        /// Header width.
        width: u32,
        /// Header height.
        height: u32,
        /// Total pixels (`width * height`).
        pixels: u64,
        /// Configured pixel limit.
        max_pixels: u64,
        /// Configured side limit.
        max_side: u32,
    },
    /// Header declared zero width or height.
    #[error("image header declares zero dimension ({width}x{height})")]
    ZeroDimension {
        /// Header width.
        width: u32,
        /// Header height.
        height: u32,
    },
    /// Header could not be parsed or pixel stream was corrupt.
    #[error("invalid or corrupt image data: {0}")]
    Corrupt(String),
}

/// Sniffs PNG or JPEG magic bytes without invoking any decoder.
///
/// # Errors
///
/// Returns [`ImageError::EmptyBody`] or [`ImageError::UnsupportedFormat`].
pub fn sniff_format(bytes: &[u8]) -> Result<AcceptedFormat, ImageError> {
    if bytes.is_empty() {
        return Err(ImageError::EmptyBody);
    }
    if bytes.len() >= PNG_MAGIC.len() && bytes[..PNG_MAGIC.len()] == PNG_MAGIC {
        return Ok(AcceptedFormat::Png);
    }
    if bytes.len() >= JPEG_MAGIC.len() && bytes[..JPEG_MAGIC.len()] == JPEG_MAGIC {
        return Ok(AcceptedFormat::Jpeg);
    }
    Err(ImageError::UnsupportedFormat)
}

/// Validates body cap, magic bytes, and header dimensions without decoding pixels.
///
/// # Errors
///
/// Returns [`ImageError`] when any defensive limit or header check fails.
pub fn inspect_header(
    bytes: &[u8],
    limits: ImageLimits,
) -> Result<(AcceptedFormat, ImageSize), ImageError> {
    if bytes.len() > limits.max_body_bytes {
        return Err(ImageError::BodyTooLarge {
            actual: bytes.len(),
            limit: limits.max_body_bytes,
        });
    }
    let format = sniff_format(bytes)?;
    let (width, height) = match format {
        // The IHDR alone: no decoder, so no metadata chunk is read or inflated here.
        AcceptedFormat::Png => png_ihdr_dimensions(bytes)?,
        AcceptedFormat::Jpeg => {
            // Without the side limits, which the decoder would report as a corrupt image:
            // the sides are checked below, like a PNG's, and refused as over the cap.
            let mut reader = ImageReader::with_format(Cursor::new(bytes), format.to_image_format());
            reader.limits(header_limits());
            reader
                .into_dimensions()
                .map_err(|error| ImageError::Corrupt(error.to_string()))?
        }
    };
    check_dimensions(width, height, limits)?;
    Ok((format, ImageSize { width, height }))
}

/// Reads a PNG's width and height from its IHDR, which must be its first chunk.
fn png_ihdr_dimensions(bytes: &[u8]) -> Result<(u32, u32), ImageError> {
    let Some(ihdr) = bytes.get(PNG_MAGIC.len()..PNG_IHDR_END) else {
        return Err(ImageError::Corrupt("PNG ends before its IHDR".to_owned()));
    };
    if ihdr[..8] != [0, 0, 0, 13, b'I', b'H', b'D', b'R'] {
        return Err(ImageError::Corrupt(
            "PNG does not begin with a 13-byte IHDR".to_owned(),
        ));
    }
    let width = u32::from_be_bytes([ihdr[8], ihdr[9], ihdr[10], ihdr[11]]);
    let height = u32::from_be_bytes([ihdr[12], ihdr[13], ihdr[14], ihdr[15]]);
    Ok((width, height))
}

/// A PNG without its [`PNG_INFLATED_METADATA`] chunks; every other chunk is copied as it
/// is, CRC included. Bytes after a chunk that runs past the end are kept for the decoder
/// to refuse.
fn without_inflated_metadata(png: &[u8]) -> Cow<'_, [u8]> {
    let mut kept: Option<Vec<u8>> = None;
    let mut offset = PNG_MAGIC.len();
    while let Some(header) = png.get(offset..offset.saturating_add(8)) {
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let Some(end) = usize::try_from(length)
            .ok()
            .and_then(|length| offset.checked_add(12)?.checked_add(length))
            .filter(|&end| end <= png.len())
        else {
            break;
        };
        if PNG_INFLATED_METADATA
            .iter()
            .any(|kind| header[4..8] == kind[..])
        {
            kept.get_or_insert_with(|| png[..offset].to_vec());
        } else if let Some(out) = kept.as_mut() {
            out.extend_from_slice(&png[offset..end]);
        }
        offset = end;
    }
    match kept {
        None => Cow::Borrowed(png),
        Some(mut out) => {
            out.extend_from_slice(&png[offset..]);
            Cow::Owned(out)
        }
    }
}

/// The decoder's limits: the side cap and an allocation budget.
/// The decoder's limits for reading a header: its allocation cap alone.
fn header_limits() -> Limits {
    let mut header_limits = Limits::default();
    header_limits.max_alloc = Some(MAX_DECODER_ALLOC_BYTES);
    header_limits
}

fn decoder_limits(limits: ImageLimits) -> Limits {
    let mut decoder_limits = Limits::default();
    decoder_limits.max_image_width = Some(limits.max_side);
    decoder_limits.max_image_height = Some(limits.max_side);
    decoder_limits.max_alloc = Some(MAX_DECODER_ALLOC_BYTES);
    decoder_limits
}

fn check_dimensions(width: u32, height: u32, limits: ImageLimits) -> Result<(), ImageError> {
    if width == 0 || height == 0 {
        return Err(ImageError::ZeroDimension { width, height });
    }
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if pixels > limits.max_pixels || width > limits.max_side || height > limits.max_side {
        return Err(ImageError::PixelCapExceeded {
            width,
            height,
            pixels,
            max_pixels: limits.max_pixels,
            max_side: limits.max_side,
        });
    }
    Ok(())
}

/// Validates limits and decodes a PNG or JPEG into an RGB image composited over white.
///
/// A PNG's compressed metadata (colour profile, compressed text) is left out before the
/// decoder runs: the pixels are read as stored, so nothing is lost.
///
/// # Errors
///
/// Returns [`ImageError`] if magic bytes, header dimensions, or decoding fail.
pub fn decode_rgb(bytes: &[u8], limits: ImageLimits) -> Result<RgbImage, ImageError> {
    let (format, size) = inspect_header(bytes, limits)?;
    let bytes = match format {
        AcceptedFormat::Png => without_inflated_metadata(bytes),
        AcceptedFormat::Jpeg => Cow::Borrowed(bytes),
    };
    let mut reader = ImageReader::with_format(Cursor::new(&*bytes), format.to_image_format());
    reader.limits(decoder_limits(limits));

    let decoded = reader
        .decode()
        .map_err(|error| ImageError::Corrupt(error.to_string()))?;
    let rgb = composite_over_white(decoded);
    if rgb.width() != size.width || rgb.height() != size.height {
        return Err(ImageError::Corrupt(
            "decoded dimensions did not match image header".to_owned(),
        ));
    }
    Ok(rgb)
}

/// Converts any decoded image into 8-bit RGB, compositing transparent pixels onto white.
fn composite_over_white(image: DynamicImage) -> RgbImage {
    match image {
        DynamicImage::ImageRgb8(rgb) => rgb,
        other if other.color().has_alpha() => {
            let rgba = other.to_rgba8();
            let (width, height) = rgba.dimensions();
            let mut out = RgbImage::new(width, height);
            for (dst, src) in out.pixels_mut().zip(rgba.pixels()) {
                let alpha = u16::from(src[3]);
                let inv = 255_u16.saturating_sub(alpha);
                let blend = |channel: u8| -> u8 {
                    let value = (u16::from(channel) * alpha + 255 * inv) / 255;
                    u8::try_from(value).unwrap_or(255)
                };
                *dst = Rgb([blend(src[0]), blend(src[1]), blend(src[2])]);
            }
            out
        }
        other => other.to_rgb8(),
    }
}
