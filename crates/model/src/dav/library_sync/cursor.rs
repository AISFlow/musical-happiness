//! Keyset pagination cursors for synced library items and PDF annotations.

use std::fmt::Write as _;

use crate::dav::library_item::{ZoteroItemKey, ZoteroLibraryId};
use crate::dav::library_sync::annotation::LIBRARY_ANNOTATION_LABEL_MAX_CHARS;
use crate::is_id;

/// Default page size for synced library item and annotation listings.
pub const LIBRARY_SYNC_LIST_DEFAULT_LIMIT: u32 = 100;

/// Maximum page size for synced library item and annotation listings.
pub const LIBRARY_SYNC_LIST_MAX_LIMIT: u32 = 200;

/// Keyset cursor for `GET /api/v1/library/sync/items` (`ORDER BY updated_at DESC, item_key ASC`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedLibraryItemCursor {
    /// `updated_at` (ms since Unix epoch) of the last row on the previous page.
    pub updated_at: i64,
    /// `item_key` of the last row on the previous page.
    pub item_key: ZoteroItemKey,
}

impl SyncedLibraryItemCursor {
    /// Encodes the cursor as `<updatedAt>_<itemKey>`.
    #[must_use]
    pub fn to_text(&self) -> String {
        format!("{}_{}", self.updated_at, self.item_key.as_str())
    }

    /// Parses `<updatedAt>_<itemKey>`, returning `None` on malformed input.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let (ts, key) = raw.split_once('_')?;
        let updated_at = ts.parse::<i64>().ok().filter(|v| *v >= 0)?;
        let item_key = ZoteroItemKey::parse(key).ok()?;
        Some(Self {
            updated_at,
            item_key,
        })
    }
}

/// Keyset cursor for `GET /api/v1/library/sync/annotations`
/// (`ORDER BY item_key ASC, sort_index ASC NULLS LAST, annotation_key ASC`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerAnnotationCursor {
    /// Parent bibliographic item key of the last annotation on the previous page.
    pub item_key: ZoteroItemKey,
    /// Optional `sort_index` of the last annotation on the previous page.
    pub sort_index: Option<String>,
    /// Own annotation key of the last annotation on the previous page.
    pub annotation_key: ZoteroItemKey,
}

impl OwnerAnnotationCursor {
    /// Encodes the cursor as `<itemKey>.<annotationKey>.<0|1:<hex>>`.
    #[must_use]
    pub fn to_text(&self) -> String {
        format!(
            "{}.{}.{}",
            self.item_key.as_str(),
            self.annotation_key.as_str(),
            encode_opt_sort_index(self.sort_index.as_deref())
        )
    }

    /// Parses an [`OwnerAnnotationCursor`], returning `None` on malformed input.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.split('.');
        let item_key = ZoteroItemKey::parse(parts.next()?).ok()?;
        let annotation_key = ZoteroItemKey::parse(parts.next()?).ok()?;
        let sort_index = decode_opt_sort_index(parts.next()?).ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            item_key,
            sort_index,
            annotation_key,
        })
    }
}

/// Keyset cursor for `GET /api/v1/w/{workspaceId}/library/annotations`
/// (`ORDER BY item_key ASC, sort_index ASC NULLS LAST, annotation_key ASC, library_id ASC, owner_id ASC`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceAnnotationCursor {
    /// Parent bibliographic item key of the last annotation on the previous page.
    pub item_key: ZoteroItemKey,
    /// Optional `sort_index` of the last annotation on the previous page.
    pub sort_index: Option<String>,
    /// Own annotation key of the last annotation on the previous page.
    pub annotation_key: ZoteroItemKey,
    /// Zotero library identifier of the last annotation on the previous page.
    pub library_id: ZoteroLibraryId,
    /// Owner UUID of the last annotation on the previous page.
    pub owner_id: String,
}

impl WorkspaceAnnotationCursor {
    /// Encodes the cursor as `<itemKey>.<annotationKey>.<u|g><id>.<ownerId>.<0|1:<hex>>`.
    #[must_use]
    pub fn to_text(&self) -> String {
        let lib = match self.library_id {
            ZoteroLibraryId::User(id) => format!("u{id}"),
            ZoteroLibraryId::Group(id) => format!("g{id}"),
        };
        format!(
            "{}.{}.{}.{}.{}",
            self.item_key.as_str(),
            self.annotation_key.as_str(),
            lib,
            self.owner_id,
            encode_opt_sort_index(self.sort_index.as_deref())
        )
    }

    /// Parses a [`WorkspaceAnnotationCursor`], returning `None` on malformed input.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let mut parts = raw.split('.');
        let item_key = ZoteroItemKey::parse(parts.next()?).ok()?;
        let annotation_key = ZoteroItemKey::parse(parts.next()?).ok()?;
        let library_id = parse_compact_library_id(parts.next()?)?;
        let owner_id = parts.next()?;
        if !is_id(owner_id) {
            return None;
        }
        let sort_index = decode_opt_sort_index(parts.next()?).ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            item_key,
            sort_index,
            annotation_key,
            library_id,
            owner_id: owner_id.to_owned(),
        })
    }
}

fn parse_compact_library_id(raw: &str) -> Option<ZoteroLibraryId> {
    let (prefix, rest) = if let Some(rest) = raw.strip_prefix('u') {
        ("users", rest)
    } else {
        ("groups", raw.strip_prefix('g')?)
    };
    format!("{prefix}/{rest}").parse::<ZoteroLibraryId>().ok()
}

fn encode_opt_sort_index(sort_index: Option<&str>) -> String {
    match sort_index {
        None => "0".to_owned(),
        Some(text) => {
            let mut out = String::with_capacity(2 + text.len() * 2);
            out.push_str("1:");
            for byte in text.as_bytes() {
                let _ = write!(out, "{byte:02x}");
            }
            out
        }
    }
}

fn decode_opt_sort_index(raw: &str) -> Result<Option<String>, ()> {
    if raw == "0" {
        return Ok(None);
    }
    let hex = raw.strip_prefix("1:").ok_or(())?;
    if !hex.len().is_multiple_of(2) || hex.len() > LIBRARY_ANNOTATION_LABEL_MAX_CHARS * 8 {
        return Err(());
    }
    let (pairs, _) = hex.as_bytes().as_chunks::<2>();
    let mut bytes = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let hi = hex_nibble(pair[0]).ok_or(())?;
        let lo = hex_nibble(pair[1]).ok_or(())?;
        bytes.push((hi << 4) | lo);
    }
    let text = String::from_utf8(bytes).map_err(|_| ())?;
    if text.chars().count() > LIBRARY_ANNOTATION_LABEL_MAX_CHARS || text.contains('\0') {
        return Err(());
    }
    Ok(Some(text))
}

const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_sync_cursors_round_trip_and_reject_malformed_inputs() {
        let item_cur = SyncedLibraryItemCursor {
            updated_at: 1_700_000_000_123,
            item_key: ZoteroItemKey::parse("ITEM2345").expect("key"),
        };
        assert_eq!(
            SyncedLibraryItemCursor::parse(&item_cur.to_text()),
            Some(item_cur)
        );
        for bad in ["", "-1_ITEM2345", "123_bad", "123_ITEM2345_extra"] {
            assert!(SyncedLibraryItemCursor::parse(bad).is_none(), "{bad:?}");
        }

        for sort in [
            None,
            Some(String::new()),
            Some("00001|000100|00020".to_owned()),
        ] {
            let cur = OwnerAnnotationCursor {
                item_key: ZoteroItemKey::parse("ITEM2345").expect("key"),
                sort_index: sort.clone(),
                annotation_key: ZoteroItemKey::parse("ANNT6789").expect("key"),
            };
            assert_eq!(OwnerAnnotationCursor::parse(&cur.to_text()), Some(cur));

            let ws_cur = WorkspaceAnnotationCursor {
                item_key: ZoteroItemKey::parse("ITEM2345").expect("key"),
                sort_index: sort,
                annotation_key: ZoteroItemKey::parse("ANNT6789").expect("key"),
                library_id: ZoteroLibraryId::Group(42),
                owner_id: crate::new_id(),
            };
            assert_eq!(
                WorkspaceAnnotationCursor::parse(&ws_cur.to_text()),
                Some(ws_cur)
            );
        }
        assert!(OwnerAnnotationCursor::parse("ITEM2345.ANNT6789.1:00").is_none());
        assert!(WorkspaceAnnotationCursor::parse("ITEM2345.ANNT6789.u0.notauuid.0").is_none());
    }
}
