//! The plan of a batch of bibliographic entries against the items their owner has.

use std::collections::{BTreeMap, HashMap};

use fvoci_model::dav::library_item::{
    LibraryItem, LibraryVisibility, UpsertLibraryItem, ZoteroLibraryId,
};
use fvoci_model::paper::ParsedBibEntry;

use crate::error::StoreError;

fn merge_bib_entry(
    owner_id: &str,
    default_vis: &LibraryVisibility,
    entry: &ParsedBibEntry,
    prev: Option<&LibraryItem>,
) -> UpsertLibraryItem {
    match prev {
        Some(p) => UpsertLibraryItem {
            owner_id: owner_id.to_owned(),
            library_id: p.library_id,
            item_key: p.item_key.clone(),
            visibility: p.visibility.clone(),
            title: entry.title.clone().or_else(|| p.title.clone()),
            authors: entry.authors.clone().or_else(|| p.authors.clone()),
            year: entry.year.or(p.year),
            doi: entry.doi.clone().or_else(|| p.doi.clone()),
            venue: entry.venue.clone().or_else(|| p.venue.clone()),
            citekey: entry.citekey.clone().or_else(|| p.citekey.clone()),
            dav_node_id: p.dav_node_id.clone(),
        },
        None => UpsertLibraryItem {
            owner_id: owner_id.to_owned(),
            library_id: ZoteroLibraryId::User(1),
            item_key: entry.item_key.clone(),
            visibility: default_vis.clone(),
            title: entry.title.clone(),
            authors: entry.authors.clone(),
            year: entry.year,
            doi: entry.doi.clone(),
            venue: entry.venue.clone(),
            citekey: entry.citekey.clone(),
            dav_node_id: None,
        },
    }
}

/// What a batch of bibliographic entries does to the owner's items `pool`: how many it
/// adds, updates and leaves out, and the rows to write. An entry matches an item by its
/// DOI, by the citekey its source named, or by its item key (seeded from the first of
/// these it has, else from its title, year and first author); never by a citekey it
/// generated, which two works may share. An entry imported as the owner's alone (`default_vis` [`LibraryVisibility::Owner`]) that matches an item shared in a
/// workspace is left out: merging it would show what was imported privately (from the
/// person's own space, say) to that workspace.
pub(crate) fn plan_bib_upserts(
    owner_id: &str,
    default_vis: &LibraryVisibility,
    valid: &[&ParsedBibEntry],
    mut pool: Vec<LibraryItem>,
) -> Result<(u32, u32, u32, Vec<UpsertLibraryItem>), StoreError> {
    let (mut by_doi, mut by_ck, mut by_key) = (HashMap::new(), HashMap::new(), HashMap::new());
    for (i, it) in pool.iter().enumerate() {
        if let Some(ref d) = it.doi {
            by_doi.entry(d.to_ascii_lowercase()).or_insert(i);
        }
        if let Some(ref c) = it.citekey {
            by_ck.entry(c.clone()).or_insert(i);
        }
        by_key.entry(it.item_key.as_str().to_owned()).or_insert(i);
    }
    let mut planned: BTreeMap<(String, String), UpsertLibraryItem> = BTreeMap::new();
    let (mut imported, mut updated, mut left) = (0_u32, 0_u32, 0_u32);
    for entry in valid {
        let hit = entry
            .doi
            .as_deref()
            .and_then(|d| by_doi.get(&d.to_ascii_lowercase()).copied())
            .or_else(|| {
                // A citekey its source named is the entry's identity; one generated from
                // its author, year and title word may be another work's as well.
                entry.source_citekey().and_then(|c| {
                    by_ck
                        .get(c)
                        .copied()
                        .filter(|&i| entry.doi.is_none() || pool[i].doi.is_none())
                })
            })
            .or_else(|| by_key.get(entry.item_key.as_str()).copied());
        let private = *default_vis == LibraryVisibility::Owner;
        if private && hit.is_some_and(|i| pool[i].visibility != LibraryVisibility::Owner) {
            left += 1;
            continue;
        }
        let merged = merge_bib_entry(owner_id, default_vis, entry, hit.map(|i| &pool[i]));
        merged
            .check_lengths()
            .map_err(|_| StoreError::InvalidInput("a field of the library item is too long"))?;
        if hit.is_some() {
            updated += 1;
        } else {
            imported += 1;
        }
        let idx = if let Some(i) = hit {
            let p = &mut pool[i];
            (p.title, p.authors, p.year) =
                (merged.title.clone(), merged.authors.clone(), merged.year);
            (p.doi, p.venue, p.citekey) = (
                merged.doi.clone(),
                merged.venue.clone(),
                merged.citekey.clone(),
            );
            i
        } else {
            let i = pool.len();
            pool.push(LibraryItem {
                org_id: String::new(),
                owner_id: merged.owner_id.clone(),
                library_id: merged.library_id,
                item_key: merged.item_key.clone(),
                visibility: merged.visibility.clone(),
                title: merged.title.clone(),
                authors: merged.authors.clone(),
                year: merged.year,
                doi: merged.doi.clone(),
                venue: merged.venue.clone(),
                citekey: merged.citekey.clone(),
                dav_node_id: merged.dav_node_id.clone(),
                created_at: 0,
                updated_at: 0,
            });
            i
        };
        if let Some(ref d) = merged.doi {
            by_doi.insert(d.to_ascii_lowercase(), idx);
        }
        if let Some(ref c) = merged.citekey {
            by_ck.insert(c.clone(), idx);
        }
        by_key.insert(merged.item_key.as_str().to_owned(), idx);
        planned.insert(
            (
                merged.library_id.to_string(),
                merged.item_key.as_str().to_owned(),
            ),
            merged,
        );
    }
    Ok((imported, updated, left, planned.into_values().collect()))
}

#[cfg(test)]
mod tests {
    use fvoci_model::dav::library_item::{
        LibraryItem, LibraryVisibility, ZoteroItemKey, ZoteroLibraryId,
    };
    use fvoci_model::paper::{
        BibliographyFormat, CitekeyOrigin, ParsedBibEntry, parse_bibliography,
    };

    use super::plan_bib_upserts;

    fn held(visibility: LibraryVisibility) -> LibraryItem {
        LibraryItem {
            org_id: "org".to_owned(),
            owner_id: "me".to_owned(),
            library_id: ZoteroLibraryId::User(1),
            item_key: ZoteroItemKey::parse("ABCD2345").expect("a key"),
            visibility,
            title: Some("Shared title".to_owned()),
            authors: None,
            year: None,
            doi: Some("10.1/x".to_owned()),
            venue: None,
            citekey: None,
            dav_node_id: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn a_private_import_never_writes_into_an_item_shared_in_a_workspace() {
        let entry = ParsedBibEntry {
            item_key: ZoteroItemKey::parse("WXYZ6789").expect("a key"),
            title: Some("Imported privately".to_owned()),
            authors: None,
            year: None,
            doi: Some("10.1/X".to_owned()),
            venue: None,
            citekey: None,
            citekey_origin: CitekeyOrigin::Source,
        };
        let shared = LibraryVisibility::Workspace("ws".to_owned());
        let (imported, updated, left, rows) = plan_bib_upserts(
            "me",
            &LibraryVisibility::Owner,
            &[&entry],
            vec![held(shared.clone())],
        )
        .expect("planned");
        assert_eq!((imported, updated, left), (0, 0, 1));
        assert!(rows.is_empty(), "the shared item is left as it is");
        let (_, updated, left, rows) =
            plan_bib_upserts("me", &shared, &[&entry], vec![held(shared.clone())])
                .expect("planned");
        assert_eq!((updated, left), (1, 0), "shared, it merges as ever");
        assert_eq!(rows[0].title.as_deref(), Some("Imported privately"));
        let (_, updated, left, _) = plan_bib_upserts(
            "me",
            &LibraryVisibility::Owner,
            &[&entry],
            vec![held(LibraryVisibility::Owner)],
        )
        .expect("planned");
        assert_eq!((updated, left), (1, 0), "private into private merges");
    }

    /// The item the plan writes for `entry`, as the store would hold it.
    fn stored(row: &fvoci_model::dav::library_item::UpsertLibraryItem) -> LibraryItem {
        LibraryItem {
            org_id: "org".to_owned(),
            owner_id: row.owner_id.clone(),
            library_id: row.library_id,
            item_key: row.item_key.clone(),
            visibility: row.visibility.clone(),
            title: row.title.clone(),
            authors: row.authors.clone(),
            year: row.year,
            doi: row.doi.clone(),
            venue: row.venue.clone(),
            citekey: row.citekey.clone(),
            dav_node_id: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn works_without_a_doi_never_merge_on_the_citekey_they_generated() {
        // One author, year and first title word: one generated key, `lecun2015deep`.
        let ris = "TY  - JOUR\nAU  - LeCun, Yann\nTI  - Deep learning\nPY  - 2015\nER  -\n\
                   TY  - JOUR\nAU  - LeCun, Yann\nTI  - Deep networks revisited\nPY  - 2015\nER  -\n";
        let enw = "%0 Journal Article\n%A LeCun, Yann\n%T Deep learning\n%D 2015\n\n\
                   %0 Journal Article\n%A LeCun, Yann\n%T Deep networks revisited\n%D 2015\n";
        let owner = LibraryVisibility::Owner;
        for (format, text) in [
            (BibliographyFormat::Ris, ris),
            (BibliographyFormat::Enw, enw),
        ] {
            let parsed = parse_bibliography(text.as_bytes(), Some(format)).expect("two works");
            let both: Vec<&ParsedBibEntry> = parsed.iter().collect();
            let (imported, updated, _, rows) =
                plan_bib_upserts("me", &owner, &both, Vec::new()).expect("planned");
            assert_eq!(
                (imported, updated, rows.len()),
                (2, 0, 2),
                "{format:?}: one file"
            );
            let first = plan_bib_upserts("me", &owner, &both[..1], Vec::new())
                .expect("planned")
                .3;
            let pool: Vec<LibraryItem> = first.iter().map(stored).collect();
            let (imported, updated, _, _) =
                plan_bib_upserts("me", &owner, &both[1..], pool).expect("planned");
            assert_eq!(
                (imported, updated),
                (1, 0),
                "{format:?}: after the first is stored"
            );
            let pool: Vec<LibraryItem> = rows.iter().map(stored).collect();
            let (imported, updated, _, _) =
                plan_bib_upserts("me", &owner, &both, pool).expect("planned");
            assert_eq!(
                (imported, updated),
                (0, 2),
                "{format:?}: the same file again"
            );
        }
    }
}
