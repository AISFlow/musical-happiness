//! A PNG's compressed metadata is never inflated: not while its header is checked on the
//! server's threads, and not when it is decoded on the worker (no models; runs in CI).
//!
//! The test binary counts its own allocations, so it holds this one test alone.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};

use image::{ImageFormat, Rgb, RgbImage};

use fvoci_ocr_lane::image_guard::{ImageLimits, decode_rgb, inspect_header};

/// The allocator of this test: the system's, which counts what is allocated now and the
/// most that was.
struct Counting;

static ALLOCATED: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call is handed on to the system's allocator with the arguments it was
// given; the counters beside it hold no memory.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = ALLOCATED.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        MOST.fetch_max(now, Ordering::Relaxed);
        // SAFETY: the caller keeps the contract of `alloc` for this layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        ALLOCATED.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller gives a block this allocator gave it with this layout.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The most that is allocated while `run` runs, above what was allocated before it.
fn most_during<T>(run: impl FnOnce() -> T) -> (T, usize) {
    let before = ALLOCATED.load(Ordering::Relaxed);
    MOST.store(before, Ordering::Relaxed);
    let value = run();
    (value, MOST.load(Ordering::Relaxed).saturating_sub(before))
}

/// What the profile inflates to: far more than the page needs, well under the decoder's
/// default budget (512 MiB), so a decoder that reads it does inflate all of it.
const PROFILE_BYTES: usize = 96 << 20;

/// What either step may allocate: the 16x16 page and the decoder's own buffers.
const ALLOWED_BYTES: usize = 8 << 20;

/// Bits written least significant first, as DEFLATE packs them.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    used: u32,
}

impl Bits {
    fn push(&mut self, bit: u32) {
        if self.used == 0 {
            self.bytes.push(0);
        }
        if bit == 1 {
            *self.bytes.last_mut().expect("a byte was pushed") |= 1 << self.used;
        }
        self.used = (self.used + 1) % 8;
    }

    /// A Huffman code, most significant bit first.
    fn code(&mut self, code: u32, length: u32) {
        for shift in (0..length).rev() {
            self.push((code >> shift) & 1);
        }
    }
}

/// A zlib stream of `1 + 258 * copies` zero bytes in one fixed-Huffman block: a literal
/// zero, then copies of 258 bytes at distance 1.
fn zlib_of_zeros(copies: usize) -> Vec<u8> {
    let mut bits = Bits::default();
    bits.push(1); // the last block
    bits.push(1); // fixed Huffman codes (01, low bit first)
    bits.push(0);
    bits.code(0x30, 8); // the literal 0
    for _ in 0..copies {
        bits.code(0xC5, 8); // length 258 (symbol 285)
        bits.code(0, 5); // distance 1
    }
    bits.code(0, 7); // end of block
    let total = 1 + 258 * copies;
    let adler_b = u32::try_from(total % 65_521).expect("under 65521");
    let mut stream = vec![0x78, 0x01];
    stream.extend_from_slice(&bits.bytes);
    stream.extend_from_slice(&((adler_b << 16) | 1).to_be_bytes());
    stream
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(data.len())
        .expect("chunk fits")
        .to_be_bytes()
        .to_vec();
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let mut covered = kind.to_vec();
    covered.extend_from_slice(data);
    out.extend_from_slice(&crc32(&covered).to_be_bytes());
    out
}

/// A 16x16 page with a colour profile, after its IHDR, that inflates to [`PROFILE_BYTES`].
fn page_with_huge_profile() -> Vec<u8> {
    let image = RgbImage::from_pixel(16, 16, Rgb([200, 30, 30]));
    let mut png = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .expect("encode PNG");
    let mut profile = b"icc\0\0".to_vec();
    profile.extend_from_slice(&zlib_of_zeros((PROFILE_BYTES - 1) / 258));
    let ihdr_end = 8 + 12 + 13;
    let mut out = png[..ihdr_end].to_vec();
    out.extend_from_slice(&chunk(*b"iCCP", &profile));
    out.extend_from_slice(&png[ihdr_end..]);
    out
}

#[test]
fn a_png_colour_profile_is_never_inflated() {
    let png = page_with_huge_profile();
    let limits = ImageLimits::default();
    assert!(
        png.len() < limits.max_body_bytes,
        "the page is under the body cap"
    );

    let (header, most) = most_during(|| inspect_header(&png, limits));
    let (_, size) = header.expect("the header passes");
    assert_eq!((size.width, size.height), (16, 16), "the IHDR's size");
    assert!(
        most < ALLOWED_BYTES,
        "checking the header allocated {most} bytes"
    );

    let (decoded, most) = most_during(|| decode_rgb(&png, limits));
    let rgb = decoded.expect("the page decodes");
    assert_eq!(rgb.dimensions(), (16, 16), "the decoded size");
    assert_eq!(
        *rgb.get_pixel(7, 7),
        Rgb([200, 30, 30]),
        "the pixels as stored"
    );
    assert!(most < ALLOWED_BYTES, "decoding allocated {most} bytes");
}
