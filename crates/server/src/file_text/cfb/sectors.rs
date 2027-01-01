//! The sectors of a compound file: the list of its FAT sectors, the chains a table
//! links, and the tables and bytes read from them, each bounded and free of cycles.

use std::collections::HashSet;

use super::{END_OF_CHAIN, MAX_CFB_META_SECTORS, read_u32_le};

/// Number of initial FAT sector pointers embedded in the CFB header.
const HEADER_DIFAT_COUNT: usize = 109;
/// Highest regular sector number per MS-CFB.
const MAX_REG_SECT: u32 = 0xFFFF_FFFA;

/// Reads the list of FAT sector numbers from the header (up to 109) and the DIFAT chain.
pub(super) fn read_fat_sector_list(
    bytes: &[u8],
    sector_size: usize,
    total_sectors: usize,
) -> Option<Vec<u32>> {
    let fat_count = usize::try_from(read_u32_le(bytes, 44)?).ok()?;
    if fat_count > MAX_CFB_META_SECTORS || fat_count > total_sectors {
        return None;
    }
    let mut fat_sectors = Vec::with_capacity(fat_count);
    for idx in 0..fat_count.min(HEADER_DIFAT_COUNT) {
        let sector = read_u32_le(bytes, 76 + idx * 4)?;
        if usize::try_from(sector).ok()? >= total_sectors {
            return None;
        }
        fat_sectors.push(sector);
    }
    let mut difat_next = read_u32_le(bytes, 68)?;
    let entries_per_difat = (sector_size / 4).checked_sub(1)?;
    let mut seen_difat = HashSet::new();
    while fat_sectors.len() < fat_count {
        if difat_next > MAX_REG_SECT
            || seen_difat.len() >= MAX_CFB_META_SECTORS
            || !seen_difat.insert(difat_next)
        {
            return None;
        }
        let base = sector_byte_offset(difat_next, sector_size)?;
        for idx in 0..entries_per_difat {
            if fat_sectors.len() >= fat_count {
                break;
            }
            let sector = read_u32_le(bytes, base.checked_add(idx * 4)?)?;
            if usize::try_from(sector).ok()? >= total_sectors {
                return None;
            }
            fat_sectors.push(sector);
        }
        difat_next = read_u32_le(bytes, base.checked_add(entries_per_difat * 4)?)?;
    }
    Some(fat_sectors)
}

/// Follows a sector chain in `table` starting at `start`, refusing cycles or chains
/// exceeding `max_sectors`.
pub(super) fn follow_chain(table: &[u32], start: u32, max_sectors: usize) -> Option<Vec<u32>> {
    let mut sectors = Vec::new();
    let mut visited = HashSet::new();
    let mut current = start;
    while current != END_OF_CHAIN {
        if current > MAX_REG_SECT || sectors.len() >= max_sectors || !visited.insert(current) {
            return None;
        }
        let idx = usize::try_from(current).ok()?;
        let next = *table.get(idx)?;
        sectors.push(current);
        current = next;
    }
    Some(sectors)
}

/// Follows up to `needed_sectors` of a data-stream FAT chain, rejecting cycles and
/// invalid sector pointers while allowing budget-capped prefix reads.
pub(super) fn follow_chain_prefix(
    table: &[u32],
    start: u32,
    needed_sectors: usize,
) -> Option<Vec<u32>> {
    let mut sectors = Vec::with_capacity(needed_sectors.min(4_096));
    let mut visited = HashSet::new();
    let mut current = start;
    while current != END_OF_CHAIN && sectors.len() < needed_sectors {
        if current > MAX_REG_SECT || !visited.insert(current) {
            return None;
        }
        let idx = usize::try_from(current).ok()?;
        let next = *table.get(idx)?;
        sectors.push(current);
        current = next;
    }
    Some(sectors)
}

/// Reads an array of little-endian `u32` values from `sectors`.
pub(super) fn read_u32_table(
    bytes: &[u8],
    sectors: &[u32],
    sector_size: usize,
) -> Option<Vec<u32>> {
    let per_sector = sector_size / 4;
    let mut table = Vec::with_capacity(sectors.len().saturating_mul(per_sector));
    for &sector in sectors {
        let base = sector_byte_offset(sector, sector_size)?;
        let slice = bytes.get(base..base.checked_add(sector_size)?)?;
        for chunk in slice.as_chunks::<4>().0 {
            table.push(u32::from_le_bytes(*chunk));
        }
    }
    Some(table)
}

/// Concatenates bytes from `sectors` up to `limit` bytes.
pub(super) fn gather_sectors(
    bytes: &[u8],
    sectors: &[u32],
    sector_size: usize,
    limit: usize,
) -> Option<Vec<u8>> {
    let total = sectors.len().saturating_mul(sector_size).min(limit);
    let mut out = Vec::with_capacity(total);
    for &sector in sectors {
        let remaining = total.saturating_sub(out.len());
        if remaining == 0 {
            break;
        }
        let base = sector_byte_offset(sector, sector_size)?;
        let take = remaining.min(sector_size);
        let slice = bytes.get(base..base.checked_add(take)?)?;
        out.extend_from_slice(slice);
    }
    Some(out)
}

pub(super) fn sector_byte_offset(sector: u32, sector_size: usize) -> Option<usize> {
    usize::try_from(sector)
        .ok()?
        .checked_add(1)?
        .checked_mul(sector_size)
}
