//! Compound files (CFB) made by hand, and the Word binary document (`.doc`) kept in one.

use super::super::cfb::CFB_SIGNATURE;

const SECTOR_SIZE: usize = 512;
const ENTRIES_PER_FAT_SECTOR: usize = SECTOR_SIZE / 4;
const MINI_SECTOR_SIZE: usize = 64;
const MINI_CUTOFF: usize = 4_096;
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const FREE_SECT: u32 = 0xFFFF_FFFF;
const FAT_SECT: u32 = 0xFFFF_FFFD;
const NO_STREAM: u32 = 0xFFFF_FFFF;

/// A `(name, bytes)` stream entry inside a synthetic CFB container.
pub type CfbStream<'a> = (&'a str, &'a [u8]);
/// A `(storage_name, child_streams)` sub-storage inside a synthetic CFB container.
pub type CfbChildStorage<'a> = (&'a str, &'a [CfbStream<'a>]);

/// Which Word binary table stream (`0Table` or `1Table`) holds the piece table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocTable {
    /// Use `0Table` (`fWhichTblStm = 0`).
    Table0,
    /// Use `1Table` (`fWhichTblStm = 1`).
    Table1,
}

/// Whether a synthetic `.doc` fixture sets the `fEncrypted` FIB flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocProtection {
    /// Unencrypted document.
    Plain,
    /// Encrypted document (`fEncrypted = 1`).
    Encrypted,
}

/// Piece specification for [`build_doc`]: either compressed CP1252 or uncompressed UTF-16LE.
#[derive(Debug, Clone, Copy)]
pub enum DocPiece<'a> {
    /// Compressed 1-byte-per-char Windows-1252 slice.
    Cp1252(&'a [u8]),
    /// Uncompressed 2-byte-per-char UTF-16LE text.
    Utf16(&'a str),
}

/// Builds a synthetic Word 97-2003 `.doc` OLE2 binary with FIB + `0Table`/`1Table` + `Clx`.
///
/// # Panics
///
/// Panics if synthetic fixture sizes overflow 32-bit FIB offsets.
#[must_use]
pub fn build_doc(pieces: &[DocPiece<'_>], table: DocTable, protection: DocProtection) -> Vec<u8> {
    let mut word_doc = vec![0_u8; 4_096];
    word_doc[0..2].copy_from_slice(&0xA5EC_u16.to_le_bytes());
    word_doc[2..4].copy_from_slice(&0x00C1_u16.to_le_bytes());
    let mut flags = 0_u16;
    if protection == DocProtection::Encrypted {
        flags |= 1 << 8;
    }
    if table == DocTable::Table1 {
        flags |= 1 << 9;
    }
    word_doc[10..12].copy_from_slice(&flags.to_le_bytes());
    // Standard FibRgW (14 u16s) and FibRgLw (22 u32s) and FibRgFcLcb (93 pairs).
    word_doc[32..34].copy_from_slice(&14_u16.to_le_bytes());
    word_doc[62..64].copy_from_slice(&22_u16.to_le_bytes());
    word_doc[152..154].copy_from_slice(&93_u16.to_le_bytes());

    let mut text_offset = 1024_usize;
    let mut cps: Vec<u32> = vec![0];
    let mut pcds: Vec<[u8; 8]> = Vec::with_capacity(pieces.len());
    let mut total_cp = 0_u32;

    for piece in pieces {
        match *piece {
            DocPiece::Cp1252(bytes) => {
                let end = text_offset + bytes.len();
                if end > word_doc.len() {
                    word_doc.resize(end, 0);
                }
                word_doc[text_offset..end].copy_from_slice(bytes);
                let fc = (u32::try_from(text_offset).expect("offset fits") * 2) | (1 << 30);
                let mut pcd = [0_u8; 8];
                pcd[2..6].copy_from_slice(&fc.to_le_bytes());
                pcds.push(pcd);
                total_cp += u32::try_from(bytes.len()).expect("len fits");
                cps.push(total_cp);
                text_offset = end;
            }
            DocPiece::Utf16(text) => {
                let units: Vec<u16> = text.encode_utf16().collect();
                let byte_len = units.len() * 2;
                let end = text_offset + byte_len;
                if end > word_doc.len() {
                    word_doc.resize(end, 0);
                }
                for (i, unit) in units.iter().enumerate() {
                    let at = text_offset + i * 2;
                    word_doc[at..at + 2].copy_from_slice(&unit.to_le_bytes());
                }
                let fc = u32::try_from(text_offset).expect("offset fits");
                let mut pcd = [0_u8; 8];
                pcd[2..6].copy_from_slice(&fc.to_le_bytes());
                pcds.push(pcd);
                total_cp += u32::try_from(units.len()).expect("len fits");
                cps.push(total_cp);
                text_offset = end;
            }
        }
    }

    // ccpText sits at FibRgLw index 3 -> byte offset 64 + 12 = 76.
    word_doc[76..80].copy_from_slice(&total_cp.to_le_bytes());

    let mut clx = Vec::new();
    clx.push(0x02); // Pcdt
    let lcb_plc = u32::try_from(cps.len() * 4 + pcds.len() * 8).expect("plc fits");
    clx.extend_from_slice(&lcb_plc.to_le_bytes());
    for cp in cps {
        clx.extend_from_slice(&cp.to_le_bytes());
    }
    for pcd in pcds {
        clx.extend_from_slice(&pcd);
    }

    // fcClx / lcbClx sit at offset 0x01A2 (418) and 0x01A6 (422).
    word_doc[418..422].copy_from_slice(&0_u32.to_le_bytes());
    let lcb_clx = u32::try_from(clx.len()).expect("clx fits");
    word_doc[422..426].copy_from_slice(&lcb_clx.to_le_bytes());

    let table_name = match table {
        DocTable::Table0 => "0Table",
        DocTable::Table1 => "1Table",
    };
    build_cfb_v3(
        &[
            ("WordDocument", word_doc.as_slice()),
            (table_name, clx.as_slice()),
        ],
        None,
    )
}

/// Builds a minimal valid CFB v3 container with root streams and one optional child storage.
///
/// # Panics
///
/// Panics if synthetic sector or directory counts overflow 32-bit CFB fields.
#[must_use]
pub fn build_cfb_v3(
    root_streams: &[CfbStream<'_>],
    child_storage: Option<CfbChildStorage<'_>>,
) -> Vec<u8> {
    let mut builder = CfbBuilder::default();
    let mut dir_entries: Vec<[u8; 128]> = vec![[0_u8; 128]];
    let mut root_child_ids = builder.add_streams(&mut dir_entries, root_streams);

    if let Some((storage_name, children)) = child_storage {
        let storage_id = u32::try_from(dir_entries.len()).expect("storage id fits");
        dir_entries.push([0_u8; 128]);
        let child_ids = builder.add_streams(&mut dir_entries, children);
        link_siblings(&mut dir_entries, &child_ids);
        let first_child = child_ids.first().copied().unwrap_or(NO_STREAM);
        dir_entries[usize::try_from(storage_id).expect("idx")] =
            make_dir_entry(storage_name, 1, NO_STREAM, NO_STREAM, first_child, 0, 0);
        root_child_ids.push(storage_id);
    }

    link_siblings(&mut dir_entries, &root_child_ids);
    builder.finish(
        dir_entries,
        root_child_ids.first().copied().unwrap_or(NO_STREAM),
    )
}

#[derive(Default)]
struct CfbBuilder {
    sectors: Vec<[u8; SECTOR_SIZE]>,
    fat: Vec<u32>,
    mini_data: Vec<u8>,
    mini_fat: Vec<u32>,
}

impl CfbBuilder {
    fn alloc_regular(&mut self, data: &[u8]) -> u32 {
        if data.is_empty() {
            return END_OF_CHAIN;
        }
        let start = u32::try_from(self.sectors.len()).expect("sector fits");
        let count = data.len().div_ceil(SECTOR_SIZE);
        for i in 0..count {
            let mut block = [0_u8; SECTOR_SIZE];
            let from = i * SECTOR_SIZE;
            let to = (from + SECTOR_SIZE).min(data.len());
            block[..to - from].copy_from_slice(&data[from..to]);
            self.sectors.push(block);
            let next = if i + 1 < count {
                start + u32::try_from(i + 1).expect("idx fits")
            } else {
                END_OF_CHAIN
            };
            self.fat.push(next);
        }
        start
    }

    fn alloc_mini(&mut self, data: &[u8]) -> u32 {
        if data.is_empty() {
            return END_OF_CHAIN;
        }
        let start = u32::try_from(self.mini_fat.len()).expect("mini sector fits");
        let count = data.len().div_ceil(MINI_SECTOR_SIZE);
        for i in 0..count {
            let from = i * MINI_SECTOR_SIZE;
            let to = (from + MINI_SECTOR_SIZE).min(data.len());
            self.mini_data.extend_from_slice(&data[from..to]);
            self.mini_data
                .resize(self.mini_data.len() + MINI_SECTOR_SIZE - (to - from), 0);
            let next = if i + 1 < count {
                start + u32::try_from(i + 1).expect("idx fits")
            } else {
                END_OF_CHAIN
            };
            self.mini_fat.push(next);
        }
        start
    }

    fn add_streams(
        &mut self,
        dir_entries: &mut Vec<[u8; 128]>,
        streams: &[(&str, &[u8])],
    ) -> Vec<u32> {
        let mut ids = Vec::with_capacity(streams.len());
        for &(name, data) in streams {
            let start = if data.len() < MINI_CUTOFF {
                self.alloc_mini(data)
            } else {
                self.alloc_regular(data)
            };
            let id = u32::try_from(dir_entries.len()).expect("entry id fits");
            dir_entries.push(make_dir_entry(
                name,
                2,
                NO_STREAM,
                NO_STREAM,
                NO_STREAM,
                start,
                data.len(),
            ));
            ids.push(id);
        }
        ids
    }

    fn finish(mut self, mut dir_entries: Vec<[u8; 128]>, root_child: u32) -> Vec<u8> {
        let mini_data = std::mem::take(&mut self.mini_data);
        let mini_stream_start = self.alloc_regular(&mini_data);
        let (mini_fat_start, num_mini_fat_sectors) = if self.mini_fat.is_empty() {
            (END_OF_CHAIN, 0_u32)
        } else {
            let mut bytes = Vec::with_capacity(self.mini_fat.len() * 4);
            for val in &self.mini_fat {
                bytes.extend_from_slice(&val.to_le_bytes());
            }
            let count = u32::try_from(bytes.len().div_ceil(SECTOR_SIZE)).expect("count fits");
            (self.alloc_regular(&bytes), count)
        };

        dir_entries[0] = make_dir_entry(
            "Root Entry",
            5,
            NO_STREAM,
            NO_STREAM,
            root_child,
            mini_stream_start,
            mini_data.len(),
        );

        let mut dir_bytes = Vec::with_capacity(dir_entries.len() * 128);
        for entry in &dir_entries {
            dir_bytes.extend_from_slice(entry);
        }
        let dir_start = self.alloc_regular(&dir_bytes);

        // Each 512-byte FAT sector holds 128 entries, one of which describes the FAT sector
        // itself (`FAT_SECT`), leaving 127 usable entries per FAT sector for non-FAT sectors.
        let fat_sectors_needed = self.fat.len().div_ceil(ENTRIES_PER_FAT_SECTOR - 1).max(1);
        assert!(
            fat_sectors_needed <= 109,
            "synthetic CFB v3 builder supports up to 109 header-DIFAT FAT sectors"
        );
        let first_fat_sector = u32::try_from(self.sectors.len()).expect("fat sector fits");
        for _ in 0..fat_sectors_needed {
            self.fat.push(FAT_SECT);
        }
        self.fat
            .resize(fat_sectors_needed * (SECTOR_SIZE / 4), FREE_SECT);
        for chunk in self.fat.as_chunks::<{ SECTOR_SIZE / 4 }>().0 {
            let mut block = [0_u8; SECTOR_SIZE];
            for (i, &val) in chunk.iter().enumerate() {
                block[i * 4..i * 4 + 4].copy_from_slice(&val.to_le_bytes());
            }
            self.sectors.push(block);
        }

        let header = build_cfb_header(
            fat_sectors_needed,
            first_fat_sector,
            dir_start,
            mini_fat_start,
            num_mini_fat_sectors,
        );
        let mut file = Vec::with_capacity((self.sectors.len() + 1) * SECTOR_SIZE);
        file.extend_from_slice(&header);
        for sector in self.sectors {
            file.extend_from_slice(&sector);
        }
        file
    }
}

fn build_cfb_header(
    fat_sectors_needed: usize,
    first_fat_sector: u32,
    dir_start: u32,
    mini_fat_start: u32,
    num_mini_fat_sectors: u32,
) -> [u8; SECTOR_SIZE] {
    let mut header = [0_u8; SECTOR_SIZE];
    header[0..8].copy_from_slice(&CFB_SIGNATURE);
    header[24..26].copy_from_slice(&0x003E_u16.to_le_bytes());
    header[26..28].copy_from_slice(&3_u16.to_le_bytes());
    header[28..30].copy_from_slice(&0xFFFE_u16.to_le_bytes());
    header[30..32].copy_from_slice(&9_u16.to_le_bytes());
    header[32..34].copy_from_slice(&6_u16.to_le_bytes());
    header[44..48].copy_from_slice(
        &u32::try_from(fat_sectors_needed)
            .expect("fit")
            .to_le_bytes(),
    );
    header[48..52].copy_from_slice(&dir_start.to_le_bytes());
    header[56..60].copy_from_slice(&u32::try_from(MINI_CUTOFF).expect("fit").to_le_bytes());
    header[60..64].copy_from_slice(&mini_fat_start.to_le_bytes());
    header[64..68].copy_from_slice(&num_mini_fat_sectors.to_le_bytes());
    header[68..72].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
    header[72..76].copy_from_slice(&0_u32.to_le_bytes());
    for i in 0..109 {
        let val = if i < fat_sectors_needed {
            first_fat_sector + u32::try_from(i).expect("idx fits")
        } else {
            FREE_SECT
        };
        header[76 + i * 4..80 + i * 4].copy_from_slice(&val.to_le_bytes());
    }
    header
}

fn make_dir_entry(
    name: &str,
    entry_type: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: usize,
) -> [u8; 128] {
    let mut entry = [0_u8; 128];
    let units: Vec<u16> = name.encode_utf16().take(31).collect();
    for (i, unit) in units.iter().enumerate() {
        entry[i * 2..i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    let name_len = u16::try_from((units.len() + 1) * 2).expect("name len fits");
    entry[64..66].copy_from_slice(&name_len.to_le_bytes());
    entry[66] = entry_type;
    entry[67] = 1; // black color
    entry[68..72].copy_from_slice(&left.to_le_bytes());
    entry[72..76].copy_from_slice(&right.to_le_bytes());
    entry[76..80].copy_from_slice(&child.to_le_bytes());
    entry[116..120].copy_from_slice(&start.to_le_bytes());
    entry[120..124].copy_from_slice(&u32::try_from(size).expect("size fits").to_le_bytes());
    entry
}

fn link_siblings(entries: &mut [[u8; 128]], ids: &[u32]) {
    for window in ids.windows(2) {
        let current = usize::try_from(window[0]).expect("id fits");
        entries[current][72..76].copy_from_slice(&window[1].to_le_bytes());
    }
}
