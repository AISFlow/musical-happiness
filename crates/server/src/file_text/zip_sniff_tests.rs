//! Unit tests for range-based ZIP EOCD/CD sniffing and high-slot CFB HWP sniffing.

use std::io::{Cursor, Write as _};
use std::ops::Range;

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::HWPX_MIME_TYPE;
use super::cfb::{
    CFB_SIGNATURE, Cfb, MAX_CFB_ENTRIES, MAX_CFB_SNIFF_ENTRIES, read_u16_le, read_u32_le,
};
use super::fixtures::{build_simple_docx, build_simple_hwpx, build_zip};
use super::hwp::{HWP_SIGNATURE, is_hwp_bytes};
use super::zip_sniff::{
    LocalMimetypePeek, MAX_ZIP_CD_BYTES, ZIP_EOCD_SEARCH_BYTES, ZIP_LOCAL_PEEK_BYTES,
    ZipDirectoryVerdict, find_eocd_candidates, inspect_local_mimetype_header,
    scan_central_directory,
};

/// Prepends `prefix` to `zip_bytes` and shifts EOCD `cd_offset` plus every central directory
/// `local_header_offset` by `+prefix.len()` (`zip -A` layout opened by `zip-directory.ts`).
fn prefix_zip_adjusted(prefix: &[u8], zip_bytes: &[u8]) -> Vec<u8> {
    let shift = u32::try_from(prefix.len()).expect("prefix fits u32");
    let eocd_pos = zip_bytes
        .windows(4)
        .rposition(|window| window == [0x50, 0x4B, 0x05, 0x06])
        .expect("zip has EOCD");
    let count = usize::from(read_u16_le(zip_bytes, eocd_pos + 10).expect("count"));
    let cd_offset = usize::try_from(read_u32_le(zip_bytes, eocd_pos + 16).expect("cd_offset"))
        .expect("cd_offset fits usize");

    let mut out = Vec::with_capacity(prefix.len() + zip_bytes.len());
    out.extend_from_slice(prefix);
    out.extend_from_slice(zip_bytes);

    let adj_cd = u32::try_from(cd_offset)
        .expect("cd_offset fits u32")
        .checked_add(shift)
        .expect("adjusted cd_offset fits u32");
    let eocd_at = prefix.len() + eocd_pos;
    out[eocd_at + 16..eocd_at + 20].copy_from_slice(&adj_cd.to_le_bytes());

    let mut pos = prefix.len() + cd_offset;
    for _ in 0..count {
        assert_eq!(
            &out[pos..pos + 4],
            &[0x50, 0x4B, 0x01, 0x02],
            "expected central directory entry signature at {pos}"
        );
        let local_offset = read_u32_le(&out, pos + 42).expect("local_offset");
        let adj_local = local_offset.checked_add(shift).expect("adjusted local");
        out[pos + 42..pos + 46].copy_from_slice(&adj_local.to_le_bytes());
        let name_len = usize::from(read_u16_le(&out, pos + 28).expect("name_len"));
        let extra_len = usize::from(read_u16_le(&out, pos + 30).expect("extra_len"));
        let comment_len = usize::from(read_u16_le(&out, pos + 32).expect("comment_len"));
        pos += 46 + name_len + extra_len + comment_len;
    }
    out
}

fn build_stored_mimetype_only_hwpx(extra_padding: &[u8]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        writer
            .start_file("mimetype", stored)
            .expect("mimetype starts");
        writer.write_all(HWPX_MIME_TYPE).expect("mimetype writes");
        if !extra_padding.is_empty() {
            writer
                .start_file("media/blob.bin", stored)
                .expect("padding starts");
            writer.write_all(extra_padding).expect("padding writes");
        }
        writer.finish().expect("zip finishes");
    }
    cursor.into_inner()
}

/// Simulates range-based ZIP sniffing over an in-memory object and returns
/// `(is_hwpx, total_bytes_read, range_reads)`.
fn sniff_zip_in_memory(bytes: &[u8]) -> (bool, usize, Vec<Range<u64>>) {
    let file_size = u64::try_from(bytes.len()).expect("len fits u64");
    let tail_start = file_size.saturating_sub(ZIP_EOCD_SEARCH_BYTES);
    let tail_start_usize = usize::try_from(tail_start).expect("tail_start fits usize");
    let tail = &bytes[tail_start_usize..];
    let mut reads = Vec::new();
    reads.push(tail_start..file_size);
    let mut total_read = tail.len();

    let mut slice_range = |range: Range<u64>| -> &[u8] {
        if range.start >= tail_start && range.end <= file_size {
            let s = usize::try_from(range.start - tail_start).expect("rel s");
            let e = usize::try_from(range.end - tail_start).expect("rel e");
            return &tail[s..e];
        }
        reads.push(range.clone());
        let s = usize::try_from(range.start).expect("abs s");
        let e = usize::try_from(range.end).expect("abs e");
        total_read += e - s;
        &bytes[s..e]
    };

    for eocd in find_eocd_candidates(tail, tail_start, file_size)
        .into_iter()
        .flatten()
    {
        for base in eocd.candidate_bases().into_iter().flatten() {
            let Some(cd_range) = eocd.cd_range(base) else {
                continue;
            };
            let cd = slice_range(cd_range);
            match scan_central_directory(cd, eocd.entry_count, base) {
                ZipDirectoryVerdict::Invalid => {}
                ZipDirectoryVerdict::OfficePackage => return (false, total_read, reads),
                ZipDirectoryVerdict::Hwpx => return (true, total_read, reads),
                ZipDirectoryVerdict::CheckMimetype(mimetype_offsets) => {
                    for local_abs in mimetype_offsets {
                        let peek_end = local_abs
                            .saturating_add(ZIP_LOCAL_PEEK_BYTES)
                            .min(file_size);
                        let peek = slice_range(local_abs..peek_end);
                        match inspect_local_mimetype_header(peek, local_abs, file_size) {
                            LocalMimetypePeek::Matched => return (true, total_read, reads),
                            LocalMimetypePeek::NotMatched => {}
                            LocalMimetypePeek::NeedPayloadRange(range) => {
                                if slice_range(range) == HWPX_MIME_TYPE {
                                    return (true, total_read, reads);
                                }
                            }
                        }
                    }
                    return (false, total_read, reads);
                }
            }
        }
    }
    (false, total_read, reads)
}

#[test]
fn range_zip_sniff_detects_prefixed_hwpx_with_adjusted_and_unadjusted_offsets() {
    let prefix = b"01234567890123456789";
    assert_eq!(prefix.len(), 20);

    let hwpx = build_simple_hwpx(&["프리픽스 한글"]);
    let adjusted = prefix_zip_adjusted(prefix, &hwpx);
    assert_ne!(&adjusted[..4], &[0x50, 0x4B, 0x03, 0x04]);
    assert!(
        sniff_zip_in_memory(&adjusted).0,
        "zip -A adjusted prefixed HWPX must be detected"
    );

    let mut unadjusted = Vec::with_capacity(prefix.len() + hwpx.len());
    unadjusted.extend_from_slice(prefix);
    unadjusted.extend_from_slice(&hwpx);
    assert!(
        sniff_zip_in_memory(&unadjusted).0,
        "unadjusted prefixed HWPX must also be detected"
    );

    let mime_only = build_stored_mimetype_only_hwpx(&vec![0xAB; 128 * 1024]);
    let mime_only_adjusted = prefix_zip_adjusted(prefix, &mime_only);
    let (is_hwpx, total_read, reads) = sniff_zip_in_memory(&mime_only_adjusted);
    assert!(is_hwpx, "prefixed mimetype-only HWPX must be detected");
    assert!(
        total_read < 70_000,
        "only tail + tiny local header read (got {total_read} B, reads={reads:?})"
    );
}

#[test]
fn range_zip_sniff_reads_only_tail_and_central_directory_on_large_docx() {
    let build_large = |extra_parts: u32| -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cursor);
            let stored =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            writer
                .start_file("word/document.xml", stored)
                .expect("doc starts");
            writer
                .write_all(b"<w:document><w:body/></w:document>")
                .expect("doc writes");
            writer
                .start_file("word/media/large.bin", stored)
                .expect("media starts");
            writer
                .write_all(&vec![0x55; 1024 * 1024])
                .expect("media writes");
            for idx in 0..extra_parts {
                let name =
                    format!("word/embeddings/very-long-embedded-part-name-number-{idx:04}.xml");
                writer.start_file(name, stored).expect("part starts");
                writer.write_all(b"x").expect("part writes");
            }
            writer.finish().expect("docx finishes");
        }
        cursor.into_inner()
    };

    let compact_docx = build_large(0);
    let (is_hwpx, total_read, reads) = sniff_zip_in_memory(&compact_docx);
    assert!(!is_hwpx);
    assert_eq!(reads.len(), 1, "CD fits inside 64 KiB tail: {reads:?}");
    assert_eq!(
        total_read,
        usize::try_from(ZIP_EOCD_SEARCH_BYTES).expect("fits usize")
    );

    let wide_docx = build_large(900);
    let (is_hwpx, total_read, reads) = sniff_zip_in_memory(&wide_docx);
    assert!(!is_hwpx);
    assert_eq!(reads.len(), 2, "expected tail + CD range reads: {reads:?}");
    assert!(
        total_read < 200_000 && total_read < wide_docx.len() / 5,
        "read {total_read} B out of {} B",
        wide_docx.len()
    );
}

#[test]
fn range_zip_sniff_handles_large_local_extra_field_and_fake_comment_eocd() {
    let mut header = vec![0_u8; 64];
    header[..4].copy_from_slice(&[0x50, 0x4B, 0x03, 0x04]);
    header[26..28].copy_from_slice(&8_u16.to_le_bytes());
    header[28..30].copy_from_slice(&1024_u16.to_le_bytes());
    let local_abs = 20_u64;
    let payload_start = local_abs + 30 + 8 + 1024;
    assert_eq!(
        inspect_local_mimetype_header(&header, local_abs, payload_start + 19),
        LocalMimetypePeek::NeedPayloadRange(payload_start..payload_start + 19)
    );
    assert_eq!(
        inspect_local_mimetype_header(&header, local_abs, payload_start + 18),
        LocalMimetypePeek::NotMatched
    );

    let docx = build_simple_docx(&["Normal Word"]);
    assert!(!sniff_zip_in_memory(&docx).0);

    let mut hwpx = build_simple_hwpx(&["Comment test"]);
    let eocd_pos = hwpx
        .windows(4)
        .rposition(|window| window == [0x50, 0x4B, 0x05, 0x06])
        .expect("hwpx EOCD");
    let mut fake_comment = vec![0_u8; 24];
    fake_comment[..4].copy_from_slice(&[0x50, 0x4B, 0x05, 0x06]);
    fake_comment[10..12].copy_from_slice(&1_u16.to_le_bytes());
    fake_comment[12..16].copy_from_slice(&46_u32.to_le_bytes());
    fake_comment[16..20].copy_from_slice(&0_u32.to_le_bytes());
    let comment_len = u16::try_from(fake_comment.len()).expect("comment len");
    hwpx[eocd_pos + 20..eocd_pos + 22].copy_from_slice(&comment_len.to_le_bytes());
    hwpx.extend_from_slice(&fake_comment);
    assert!(
        sniff_zip_in_memory(&hwpx).0,
        "fake EOCD in ZIP comment must not hide the real HWPX EOCD"
    );
}

#[test]
fn zip_sniff_handles_over_50mib_over_10k_entries_and_office_precedence() {
    let push_cd_entry = |cd: &mut Vec<u8>, name: &[u8]| {
        cd.extend_from_slice(&[0x50, 0x4B, 0x01, 0x02]);
        cd.extend_from_slice(&[0_u8; 24]);
        cd.extend_from_slice(&u16::try_from(name.len()).expect("len").to_le_bytes());
        cd.extend_from_slice(&[0_u8; 16]);
        cd.extend_from_slice(name);
    };

    // 1. Over 10,000 entries inside a bounded <= 4 MiB central directory must NOT fail open.
    let mut big_cd = Vec::new();
    for idx in 0..10_049_u32 {
        let name = format!("p/{idx}");
        push_cd_entry(&mut big_cd, name.as_bytes());
    }
    push_cd_entry(&mut big_cd, b"Contents/content.hpf");
    assert_eq!(
        scan_central_directory(&big_cd, 10_050, 0),
        ZipDirectoryVerdict::Hwpx,
        "10,050-entry HWPX CD within 4 MiB must still be detected"
    );

    // 2. Files > 50 MiB (e.g. 60 MiB): EOCD at 60 MiB still parses cleanly without a 50 MiB cap.
    let mut tiny_cd = Vec::new();
    push_cd_entry(&mut tiny_cd, b"Contents/content.hpf");
    let cd_size = u32::try_from(tiny_cd.len()).expect("cd fits u32");
    let eocd_abs = 60 * 1024 * 1024_u64;
    let cd_offset = u32::try_from(eocd_abs - u64::from(cd_size)).expect("offset fits u32");
    let mut tail = Vec::new();
    tail.extend_from_slice(&tiny_cd);
    tail.extend_from_slice(&[0x50, 0x4B, 0x05, 0x06]);
    tail.extend_from_slice(&0_u16.to_le_bytes());
    tail.extend_from_slice(&0_u16.to_le_bytes());
    tail.extend_from_slice(&1_u16.to_le_bytes());
    tail.extend_from_slice(&1_u16.to_le_bytes());
    tail.extend_from_slice(&cd_size.to_le_bytes());
    tail.extend_from_slice(&cd_offset.to_le_bytes());
    tail.extend_from_slice(&0_u16.to_le_bytes());
    let file_size = eocd_abs + 22;
    let tail_start = eocd_abs - u64::from(cd_size);
    let eocd = find_eocd_candidates(&tail, tail_start, file_size)[0]
        .expect("60 MiB EOCD must parse cleanly");
    assert_eq!(eocd.cd_range(0), Some(tail_start..eocd_abs));

    // 3. Office OOXML precedence: word/document.xml beats Contents/content.hpf + HWPX mimetype,
    // matching apps/web/src/lib/file-viewer/formats.ts.
    let hybrid = build_zip(&[
        ("mimetype", b"application/hwp+zip"),
        ("Contents/content.hpf", b"<opf:package/>"),
        ("word/document.xml", b"<w:document><w:body/></w:document>"),
    ]);
    assert!(
        !sniff_zip_in_memory(&hybrid).0,
        "Office word/document.xml must take precedence over Contents/content.hpf"
    );
}

/// The central directory a ZIP's end record names is read for at most 4 MiB: an end
/// record that names a larger one is no candidate, and the file is not read for it.
#[test]
fn a_central_directory_past_what_the_sniff_reads_is_no_candidate() {
    let candidate = |cd_size: u32| {
        let eocd_abs = 8 * 1024 * 1024_u32;
        let mut tail = vec![0x50, 0x4B, 0x05, 0x06, 0, 0, 0, 0, 1, 0, 1, 0];
        tail.extend_from_slice(&cd_size.to_le_bytes());
        tail.extend_from_slice(&(eocd_abs - cd_size).to_le_bytes());
        tail.extend_from_slice(&0_u16.to_le_bytes());
        let file_size = u64::from(eocd_abs) + 22;
        find_eocd_candidates(&tail, u64::from(eocd_abs), file_size)[0]
    };
    let most = u32::try_from(MAX_ZIP_CD_BYTES).expect("4 MiB");
    let read = candidate(most).expect("a central directory of 4 MiB is read");
    assert_eq!(read.cd_size, MAX_ZIP_CD_BYTES);
    assert_eq!(candidate(most + 1), None);
}

#[derive(Clone, Copy)]
struct CfbDirSpec<'a> {
    slot: usize,
    name: &'a str,
    kind: u8,
    child: u32,
    start: u32,
    size: u32,
}

fn write_cfb_dir_entry(dir_buf: &mut [u8], spec: CfbDirSpec<'_>) {
    const NO_STREAM: u32 = 0xFFFF_FFFF;
    let base = spec.slot * 128;
    let units: Vec<u16> = spec.name.encode_utf16().chain(std::iter::once(0)).collect();
    for (i, unit) in units.iter().enumerate() {
        dir_buf[base + i * 2..base + i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    dir_buf[base + 64..base + 66]
        .copy_from_slice(&u16::try_from(units.len() * 2).expect("u16").to_le_bytes());
    dir_buf[base + 66] = spec.kind;
    dir_buf[base + 68..base + 72].copy_from_slice(&NO_STREAM.to_le_bytes());
    dir_buf[base + 72..base + 76].copy_from_slice(&NO_STREAM.to_le_bytes());
    dir_buf[base + 76..base + 80].copy_from_slice(&spec.child.to_le_bytes());
    dir_buf[base + 116..base + 120].copy_from_slice(&spec.start.to_le_bytes());
    dir_buf[base + 120..base + 124].copy_from_slice(&spec.size.to_le_bytes());
}

#[test]
fn hwp_cfb_sniff_allows_up_to_10k_directory_slots_while_text_extractor_keeps_4096() {
    const SECTOR: usize = 512;
    const DIR_SECTORS: usize = 1_025; // 4,100 directory entries (> 4,096 and <= 10,000)
    const FILE_HEADER_SECTORS: usize = 8; // 4,096 B (>= MINI_STREAM_CUTOFF)
    const FAT_SECTORS: usize = 9; // 9 * 128 = 1,152 entries > 1,042 total sectors
    const TOTAL_SECTORS: usize = FAT_SECTORS + DIR_SECTORS + FILE_HEADER_SECTORS;
    const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
    const FAT_SECT: u32 = 0xFFFF_FFFD;
    const FREE_SECT: u32 = 0xFFFF_FFFF;
    const NO_STREAM: u32 = 0xFFFF_FFFF;

    const { assert!(DIR_SECTORS * 4 > MAX_CFB_ENTRIES) };
    const { assert!(DIR_SECTORS * 4 <= MAX_CFB_SNIFF_ENTRIES) };

    let mut bytes = vec![0_u8; (TOTAL_SECTORS + 1) * SECTOR];
    bytes[..8].copy_from_slice(&CFB_SIGNATURE);
    bytes[24..26].copy_from_slice(&0x003E_u16.to_le_bytes());
    bytes[26..28].copy_from_slice(&3_u16.to_le_bytes());
    bytes[28..30].copy_from_slice(&0xFFFE_u16.to_le_bytes());
    bytes[30..32].copy_from_slice(&9_u16.to_le_bytes());
    bytes[32..34].copy_from_slice(&6_u16.to_le_bytes());
    bytes[44..48].copy_from_slice(&u32::try_from(FAT_SECTORS).expect("u32").to_le_bytes());
    bytes[48..52].copy_from_slice(&u32::try_from(FAT_SECTORS).expect("u32").to_le_bytes());
    bytes[56..60].copy_from_slice(&4096_u32.to_le_bytes());
    bytes[60..64].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
    bytes[68..72].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
    for i in 0..109_usize {
        let val = if i < FAT_SECTORS {
            u32::try_from(i).expect("u32")
        } else {
            FREE_SECT
        };
        bytes[76 + i * 4..80 + i * 4].copy_from_slice(&val.to_le_bytes());
    }

    let mut fat = vec![FREE_SECT; FAT_SECTORS * (SECTOR / 4)];
    for slot in fat.iter_mut().take(FAT_SECTORS) {
        *slot = FAT_SECT;
    }
    for i in 0..DIR_SECTORS {
        let s = FAT_SECTORS + i;
        fat[s] = if i + 1 < DIR_SECTORS {
            u32::try_from(s + 1).expect("u32")
        } else {
            END_OF_CHAIN
        };
    }
    let first_fh = FAT_SECTORS + DIR_SECTORS;
    for i in 0..FILE_HEADER_SECTORS {
        let s = first_fh + i;
        fat[s] = if i + 1 < FILE_HEADER_SECTORS {
            u32::try_from(s + 1).expect("u32")
        } else {
            END_OF_CHAIN
        };
    }
    for (idx, entry) in fat.iter().enumerate() {
        bytes[SECTOR + idx * 4..SECTOR + idx * 4 + 4].copy_from_slice(&entry.to_le_bytes());
    }

    let dir_off = (FAT_SECTORS + 1) * SECTOR;
    write_cfb_dir_entry(
        &mut bytes[dir_off..],
        CfbDirSpec {
            slot: 0,
            name: "Root Entry",
            kind: 5,
            child: 1,
            start: END_OF_CHAIN,
            size: 0,
        },
    );
    write_cfb_dir_entry(
        &mut bytes[dir_off..],
        CfbDirSpec {
            slot: 1,
            name: "FileHeader",
            kind: 2,
            child: NO_STREAM,
            start: u32::try_from(first_fh).expect("u32"),
            size: u32::try_from(FILE_HEADER_SECTORS * SECTOR).expect("u32"),
        },
    );
    let fh_off = (first_fh + 1) * SECTOR;
    bytes[fh_off..fh_off + HWP_SIGNATURE.len()].copy_from_slice(HWP_SIGNATURE);

    assert!(
        Cfb::parse(&bytes).is_none(),
        "text extractor keeps 4,096-slot CFB directory cap"
    );
    assert!(
        is_hwp_bytes(&bytes),
        "HWP sniff must allow up to 10,000 CFB directory slots matching web's compound-file.ts"
    );
}
