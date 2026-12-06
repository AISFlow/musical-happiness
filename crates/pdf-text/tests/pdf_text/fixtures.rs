//! PDFs made in the tests, byte by byte: no file of anybody's is in the repository.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use flate2::{Compress, Compression, FlushCompress};

/// A PDF written object by object, with a cross-reference table that is right.
#[derive(Debug, Default)]
pub(crate) struct Pdf {
    objects: BTreeMap<u32, Vec<u8>>,
    trailer: String,
}

impl Pdf {
    /// Puts `body` as the object `number`.
    pub(crate) fn put(&mut self, number: u32, body: impl Into<Vec<u8>>) -> &mut Self {
        self.objects.insert(number, body.into());
        self
    }

    /// Adds `entries` (`/Key value …`) to the trailer.
    pub(crate) fn trailer(&mut self, entries: &str) -> &mut Self {
        self.trailer.push_str(entries);
        self
    }

    /// The file, whose catalog is object 1.
    pub(crate) fn build(&self) -> Vec<u8> {
        let mut file = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let size = self.objects.keys().max().map_or(1, |last| last + 1);
        let mut offsets = vec![None; usize::try_from(size).expect("few objects")];
        for (number, body) in &self.objects {
            offsets[usize::try_from(*number).expect("few objects")] = Some(file.len());
            file.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
            file.extend_from_slice(body);
            file.extend_from_slice(b"\nendobj\n");
        }
        let xref = file.len();
        let mut table = format!("xref\n0 {size}\n");
        for offset in &offsets {
            match offset {
                Some(offset) => writeln!(table, "{offset:010} 00000 n ").expect("a string"),
                None => writeln!(table, "0000000000 65535 f ").expect("a string"),
            }
        }
        write!(
            table,
            "trailer\n<< /Size {size} /Root 1 0 R {} >>\nstartxref\n{xref}\n%%EOF\n",
            self.trailer
        )
        .expect("a string");
        file.extend_from_slice(table.as_bytes());
        file
    }
}

/// A stream object: `dictionary` entries and `data`, with its length.
pub(crate) fn stream(dictionary: &str, data: &[u8]) -> Vec<u8> {
    let mut body = format!("<< {dictionary} /Length {} >>\nstream\n", data.len()).into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(b"\nendstream");
    body
}

/// A line of text in the standard font `/F1`, 10 points, at `x`, `y`.
pub(crate) fn line(x: u32, y: u32, text: &str) -> String {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)");
    format!("BT /F1 10 Tf {x} {y} Td ({escaped}) Tj ET\n")
}

/// The fonts every page may use: `/F1`, Helvetica, and `/F2`, a CID font whose
/// `/ToUnicode` map is [`korean_map`].
const FONTS: &str = "/Font << /F1 3 0 R /F2 4 0 R >>";

/// Puts the catalog (1), the page tree (2) and the fonts (3, 4 to 6) of a document of
/// `pages` contents, whose pages are objects 10, 12, 14 … and their contents 11, 13 ….
pub(crate) fn document(pages: &[Vec<u8>]) -> Pdf {
    let mut pdf = Pdf::default();
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 10 + 2 * i))
        .collect();
    pdf.put(1, "<< /Type /Catalog /Pages 2 0 R >>").put(
        2,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        ),
    );
    fonts(&mut pdf);
    for (i, content) in pages.iter().enumerate() {
        let page = 10 + 2 * u32::try_from(i).expect("few pages");
        pdf.put(page, page_dictionary(2, page + 1))
            .put(page + 1, stream("", content));
    }
    pdf
}

/// A page whose parent is `parent` and whose content is `content`.
pub(crate) fn page_dictionary(parent: u32, content: u32) -> String {
    format!(
        "<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 612 792] \
         /Resources << {FONTS} >> /Contents {content} 0 R >>"
    )
}

/// Puts the fonts of [`FONTS`]: Helvetica as 3, the CID font as 4 (with its
/// descendant 5 and its `/ToUnicode` map 6).
pub(crate) fn fonts(pdf: &mut Pdf) {
    pdf.put(
        3,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    )
    .put(
        4,
        "<< /Type /Font /Subtype /Type0 /BaseFont /KoreanSans /Encoding /Identity-H \
             /DescendantFonts [5 0 R] /ToUnicode 6 0 R >>",
    )
    .put(
        5,
        "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /KoreanSans /DW 1000 \
             /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
             /FontDescriptor 7 0 R >>",
    )
    .put(
        7,
        "<< /Type /FontDescriptor /FontName /KoreanSans /Flags 4 \
             /FontBBox [0 -200 1000 800] /ItalicAngle 0 /Ascent 800 /Descent -200 \
             /CapHeight 700 /StemV 80 >>",
    )
    .put(6, stream("", korean_map().as_bytes()));
}

/// The `/ToUnicode` map of `/F2`: glyph 1 is 한 and 2 is 글, as an encoder in NFC
/// writes them; 3 is 한 and 4 is 국 as jamo, as one in NFD does; 5 is a space; 6 is
/// `e`, 7 a soft hyphen (U+00AD) and 8 a combining acute accent (U+0301).
pub(crate) fn korean_map() -> String {
    "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
     /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
     /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
     1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n\
     8 beginbfchar\n<0001> <D55C>\n<0002> <AE00>\n<0003> <1112116111AB>\n\
     <0004> <1100116E11A8>\n<0005> <0020>\n<0006> <0065>\n<0007> <00AD>\n\
     <0008> <0301>\nendbfchar\n\
     endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n"
        .to_owned()
}

/// A line of `/F2` glyphs, as hexadecimal codes of two bytes, at `x`, `y`.
pub(crate) fn korean_line(x: u32, y: u32, glyphs: &[u16]) -> String {
    let mut codes = String::new();
    for glyph in glyphs {
        write!(codes, "{glyph:04X}").expect("a string");
    }
    format!("BT /F2 12 Tf {x} {y} Td <{codes}> Tj ET\n")
}

/// A zlib stream (as `/FlateDecode` reads it) of `mebibytes` MiB of `byte`, made in
/// a moment however large: a mebibyte is compressed once, with a full flush that
/// leaves it whole and byte-aligned, and repeated.
pub(crate) fn deflate_bomb(byte: u8, mebibytes: u32) -> Vec<u8> {
    let chunk = vec![byte; 1 << 20];
    let mut compress = Compress::new(Compression::best(), false);
    let mut block = Vec::with_capacity(8 << 10);
    compress
        .compress_vec(&chunk, &mut block, FlushCompress::Full)
        .expect("compressing in memory");
    let mut stream = vec![0x78, 0xDA];
    for _ in 0..mebibytes {
        stream.extend_from_slice(&block);
    }
    let mut last = Vec::with_capacity(64);
    let mut finish = Compress::new(Compression::best(), false);
    finish
        .compress_vec(&[], &mut last, FlushCompress::Finish)
        .expect("compressing in memory");
    stream.extend_from_slice(&last);
    let length = u128::from(mebibytes) << 20;
    stream.extend_from_slice(&adler32_of_repeated(byte, length).to_be_bytes());
    stream
}

/// The Adler-32 of `length` bytes that are all `byte`, without reading them.
fn adler32_of_repeated(byte: u8, length: u128) -> u32 {
    const MODULUS: u128 = 65_521;
    let byte = u128::from(byte);
    let a = (1 + length * byte) % MODULUS;
    let b = (length + byte * (length * (length + 1) / 2 % MODULUS)) % MODULUS;
    u32::try_from((b << 16) | a).expect("two values below 2^16")
}

#[test]
fn a_bomb_inflates_to_what_it_says() {
    use std::io::Read as _;
    let bomb = deflate_bomb(b' ', 3);
    let mut inflated = Vec::new();
    flate2::read::ZlibDecoder::new(bomb.as_slice())
        .read_to_end(&mut inflated)
        .expect("a valid zlib stream, checksum included");
    assert_eq!(inflated.len(), 3 << 20);
    assert!(inflated.iter().all(|byte| *byte == b' '));
    assert!(bomb.len() < 16 << 10, "{} bytes", bomb.len());
}
