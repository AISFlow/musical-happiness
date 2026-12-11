//! Programmatic PDF, Zotero ZIP/prop, and local Crossref/arXiv mock server builders for
//! Wave 25B integration tests (zero binary blobs checked into the repository).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::Router;
use axum::extract::RawQuery;
use axum::http::StatusCode as AxumStatus;
use axum::http::header::{CONTENT_TYPE, LOCATION};
use axum::routing::get;
use base64::Engine as _;
use tokio::net::TcpListener;
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

/// Builds a valid multi-page `%PDF-1.7` document containing arbitrary Unicode (Korean +
/// English) text using a Type0 `CIDFontType2` font with an exact UTF-16BE `/ToUnicode` `CMap`.
pub(super) fn build_unicode_pdf(pages: &[&str]) -> Vec<u8> {
    let mut char_to_gid: BTreeMap<char, u16> = BTreeMap::new();
    let mut gid_to_char: Vec<(u16, char)> = Vec::new();
    for page in pages {
        for ch in page.chars() {
            if let std::collections::btree_map::Entry::Vacant(e) = char_to_gid.entry(ch) {
                let gid = u16::try_from(gid_to_char.len() + 1).expect("<= 65k unique chars");
                e.insert(gid);
                gid_to_char.push((gid, ch));
            }
        }
    }

    let mut cmap = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for chunk in gid_to_char.chunks(100) {
        let _ = writeln!(cmap, "{} beginbfchar", chunk.len());
        for (gid, ch) in chunk {
            let mut u16_buf = [0_u16; 2];
            let units = ch.encode_utf16(&mut u16_buf);
            let mut hex = String::new();
            for u in units {
                let _ = write!(hex, "{u:04X}");
            }
            let _ = writeln!(cmap, "<{gid:04X}> <{hex}>");
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");

    let mut objects: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 10 + 2 * i))
        .collect();
    objects.insert(1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.insert(
        2,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        )
        .into_bytes(),
    );
    objects.insert(
        4,
        b"<< /Type /Font /Subtype /Type0 /BaseFont /KoreanSans /Encoding /Identity-H \
          /DescendantFonts [5 0 R] /ToUnicode 6 0 R >>"
            .to_vec(),
    );
    objects.insert(
        5,
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /KoreanSans /DW 1000 \
          /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
          /FontDescriptor 7 0 R >>"
            .to_vec(),
    );
    objects.insert(6, pdf_stream(cmap.as_bytes()));
    objects.insert(
        7,
        b"<< /Type /FontDescriptor /FontName /KoreanSans /Flags 4 \
          /FontBBox [0 -200 1000 800] /ItalicAngle 0 /Ascent 800 /Descent -200 \
          /CapHeight 700 /StemV 80 >>"
            .to_vec(),
    );

    for (idx, page) in pages.iter().enumerate() {
        let obj = 10 + 2 * u32::try_from(idx).expect("few pages");
        let mut hex = String::new();
        for ch in page.chars() {
            let gid = char_to_gid[&ch];
            let _ = write!(hex, "{gid:04X}");
        }
        let content = format!("BT /F2 12 Tf 72 720 Td <{hex}> Tj ET\n");
        objects.insert(
            obj,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
                 /Resources << /Font << /F2 4 0 R >> >> /Contents {} 0 R >>",
                obj + 1
            )
            .into_bytes(),
        );
        objects.insert(obj + 1, pdf_stream(content.as_bytes()));
    }
    assemble_pdf(&objects, "")
}

/// Valid 1-page PDF with an empty content stream (triggers `scanned_no_text`).
pub(super) fn build_scanned_no_text_pdf() -> Vec<u8> {
    let mut objects = BTreeMap::new();
    objects.insert(1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.insert(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec());
    objects.insert(
        3,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_vec(),
    );
    objects.insert(4, pdf_stream(b""));
    assemble_pdf(&objects, "")
}

/// Encrypted PDF stub (triggers `encrypted`).
pub(super) fn build_encrypted_pdf() -> Vec<u8> {
    let mut objects = BTreeMap::new();
    objects.insert(1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.insert(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec());
    objects.insert(
        3,
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".to_vec(),
    );
    objects.insert(
        4,
        b"<< /Filter /Standard /V 2 /R 3 /Length 128 /P -4 /O <0000000000000000000000000000000000000000000000000000000000000000> /U <0000000000000000000000000000000000000000000000000000000000000000> >>".to_vec(),
    );
    assemble_pdf(&objects, "/Encrypt 4 0 R /ID [<01> <01>]")
}

fn pdf_stream(data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

fn assemble_pdf(objects: &BTreeMap<u32, Vec<u8>>, extra_trailer: &str) -> Vec<u8> {
    let mut file = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let size = objects.keys().max().map_or(1, |last| last + 1);
    let mut offsets = vec![None; usize::try_from(size).expect("few objects")];
    for (num, body) in objects {
        offsets[usize::try_from(*num).expect("few objects")] = Some(file.len());
        file.extend_from_slice(format!("{num} 0 obj\n").as_bytes());
        file.extend_from_slice(body);
        file.extend_from_slice(b"\nendobj\n");
    }
    let xref = file.len();
    let mut table = format!("xref\n0 {size}\n");
    for off in &offsets {
        match off {
            Some(off) => writeln!(table, "{off:010} 00000 n ").expect("xref"),
            None => writeln!(table, "0000000000 65535 f ").expect("xref"),
        }
    }
    write!(
        table,
        "trailer\n<< /Size {size} /Root 1 0 R {extra_trailer} >>\nstartxref\n{xref}\n%%EOF\n"
    )
    .expect("trailer");
    file.extend_from_slice(table.as_bytes());
    file
}

/// Encodes a filename using Zotero's `%ZB64` scheme (`<base64_utf8>%ZB64`).
pub(super) fn zotero_zb64_name(name: &str) -> String {
    format!(
        "{}%ZB64",
        base64::engine::general_purpose::STANDARD.encode(name.as_bytes())
    )
}

/// Builds a ZIP archive with UTF-8 entries.
pub(super) fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    let mut w = zip::ZipWriter::new(&mut buf);
    for (name, data) in entries {
        w.start_file(*name, SimpleFileOptions::default())
            .expect("start zip entry");
        w.write_all(data).expect("write zip entry");
    }
    w.finish().expect("finish zip");
    buf.into_inner()
}

/// Builds a ZIP archive with a single raw-byte entry name and bit-11 cleared (CP949 test).
pub(super) fn build_raw_name_zip(raw_name: &[u8], data: &[u8]) -> Vec<u8> {
    let placeholder = "X".repeat(raw_name.len());
    let mut bytes = build_zip(&[(&placeholder, data)]);
    let needle = placeholder.as_bytes();
    let mut pos = 0;
    while pos + needle.len() <= bytes.len() {
        if &bytes[pos..pos + needle.len()] == needle {
            bytes[pos..pos + needle.len()].copy_from_slice(raw_name);
            pos += needle.len();
        } else {
            pos += 1;
        }
    }
    // Clear UTF-8 flag bit 11 in local & central headers if set.
    clear_utf8_flag_bits(&mut bytes);
    bytes
}

fn clear_utf8_flag_bits(zip: &mut [u8]) {
    let mut i = 0;
    while i + 10 < zip.len() {
        if &zip[i..i + 4] == b"PK\x03\x04" {
            zip[i + 7] &= !0x08;
        } else if &zip[i..i + 4] == b"PK\x01\x02" {
            zip[i + 9] &= !0x08;
        }
        i += 1;
    }
}

/// High-compression-ratio zip bomb (4 MiB of zeros deflated to ~4 KiB -> ratio > 100x).
pub(super) fn build_zip_bomb() -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    let mut w = zip::ZipWriter::new(&mut buf);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    w.start_file("bomb.pdf", opts).expect("start bomb");
    let zeros = vec![0_u8; 4 * 1024 * 1024];
    w.write_all(&zeros).expect("write bomb");
    w.finish().expect("finish bomb");
    buf.into_inner()
}

/// ZIP containing a POSIX symlink entry (`0o120777`).
pub(super) fn build_symlink_zip() -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    let mut w = zip::ZipWriter::new(&mut buf);
    w.add_symlink("link.pdf", "/etc/passwd", SimpleFileOptions::default())
        .expect("write symlink");
    w.finish().expect("finish symlink");
    buf.into_inner()
}

struct MockRemotePayloads {
    crossref: String,
    evil_redirect: String,
    same_a: String,
    same_b: String,
    reingest_no_pdf: String,
    atom: String,
    /// The Atom entry of `2402.00002`, a preprint with no DOI but arXiv's, whose PDF the
    /// mock does not serve.
    atom_draft: String,
}

fn mock_remote_payloads(base: &str) -> MockRemotePayloads {
    let same_citekey = |doi: &str, suffix: &str| {
        serde_json::json!({
            "message": {
                "DOI": doi,
                "title": [format!("Paper Study {suffix}")],
                "author": [{"given": "Jihoon", "family": "Lee"}],
                "published-online": { "date-parts": [[2026, 3, 1]] },
                "link": [{
                    "URL": format!("{base}/pdf/2401.12345.pdf"),
                    "content-type": "application/pdf"
                }]
            }
        })
        .to_string()
    };
    MockRemotePayloads {
        crossref: serde_json::json!({
            "message": {
                "DOI": "10.48550/arXiv.2401.12345",
                "title": ["PostgreSQL 기반 한국어 논문 검색"],
                "author": [{"given": "Jihoon", "family": "Lee"}],
                "container-title": ["VLDB Workshop"],
                "published-online": { "date-parts": [[2026, 2, 1]] },
                "link": [{
                    "URL": format!("{base}/pdf/2401.12345.pdf"),
                    "content-type": "application/pdf"
                }]
            }
        })
        .to_string(),
        evil_redirect: serde_json::json!({
            "message": {
                "DOI": "10.1000/evil-redirect",
                "title": ["Redirect Trap Paper"],
                "author": [{"given": "Ada", "family": "Lovelace"}],
                "published-online": { "date-parts": [[2026, 1, 1]] },
                "link": [{
                    "URL": format!("{base}/redirect-evil"),
                    "content-type": "application/pdf"
                }]
            }
        })
        .to_string(),
        same_a: same_citekey("10.1000/same-citekey-a", "Alpha"),
        same_b: same_citekey("10.1000/same-citekey-b", "Beta"),
        reingest_no_pdf: serde_json::json!({
            "message": {
                "DOI": "10.1000/reingest-vis",
                "title": ["Reingest Visibility Paper"],
                "author": [{"given": "Mina", "family": "Park"}],
                "published-online": { "date-parts": [[2026, 4, 1]] }
            }
        })
        .to_string(),
        atom: format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <id>http://arxiv.org/abs/2401.12345v1</id>
    <published>2026-02-01T00:00:00Z</published>
    <title>Zero-Cost Korean RAG on PG18</title>
    <author><name>Jihoon Lee</name></author>
    <link title="pdf" href="{base}/pdf/2401.12345.pdf" rel="related" type="application/pdf"/>
  </entry>
</feed>"#
        ),
        atom_draft: r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <id>http://arxiv.org/abs/2402.00002v1</id>
    <published>2026-02-02T00:00:00Z</published>
    <title>A Draft Without a DOI</title>
    <author><name>Mina Park</name></author>
  </entry>
</feed>"#
            .to_owned(),
    }
}

/// Local mock server standing in for Crossref and arXiv during 1-click DOI/arXiv tests,
/// returning `(base_url, request_counter, server_handle)`.
pub(super) async fn start_mock_paper_remote(
    pdf_bytes: Vec<u8>,
) -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().expect("mock addr");
    let base = format!("http://{addr}");
    let hits = Arc::new(AtomicUsize::new(0));
    let p = mock_remote_payloads(&base);
    let count_hit = || {
        let c = Arc::clone(&hits);
        move || {
            c.fetch_add(1, Ordering::SeqCst);
        }
    };
    let (c1, c2, c3, c4, c5, c6, c7, c8) = (
        count_hit(),
        count_hit(),
        count_hit(),
        count_hit(),
        count_hit(),
        count_hit(),
        count_hit(),
        count_hit(),
    );
    let router = Router::new()
        .route(
            "/works/10.48550/arXiv.2401.12345",
            get(move || {
                c1();
                let body = p.crossref.clone();
                async move { ([(CONTENT_TYPE, "application/json")], body) }
            }),
        )
        .route(
            "/works/10.1000/evil-redirect",
            get(move || {
                c2();
                let body = p.evil_redirect.clone();
                async move { ([(CONTENT_TYPE, "application/json")], body) }
            }),
        )
        .route(
            "/works/10.1000/same-citekey-a",
            get(move || {
                c3();
                let body = p.same_a.clone();
                async move { ([(CONTENT_TYPE, "application/json")], body) }
            }),
        )
        .route(
            "/works/10.1000/same-citekey-b",
            get(move || {
                c4();
                let body = p.same_b.clone();
                async move { ([(CONTENT_TYPE, "application/json")], body) }
            }),
        )
        .route(
            "/works/10.1000/reingest-vis",
            get(move || {
                c5();
                let body = p.reingest_no_pdf.clone();
                async move { ([(CONTENT_TYPE, "application/json")], body) }
            }),
        )
        .route(
            "/api/query",
            get(move |RawQuery(query): RawQuery| {
                c6();
                let body = if query.is_some_and(|q| q.contains("2402.00002")) {
                    p.atom_draft.clone()
                } else {
                    p.atom.clone()
                };
                async move { ([(CONTENT_TYPE, "application/atom+xml")], body) }
            }),
        )
        .route(
            "/pdf/2401.12345.pdf",
            get(move || {
                c7();
                let bytes = pdf_bytes.clone();
                async move { ([(CONTENT_TYPE, "application/pdf")], bytes) }
            }),
        )
        .route(
            "/redirect-evil",
            get(move || {
                c8();
                async {
                    (
                        AxumStatus::FOUND,
                        [(LOCATION, "https://evil.example/secret.pdf")],
                    )
                }
            }),
        );
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (base, hits, handle)
}
