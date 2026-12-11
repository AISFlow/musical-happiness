//! The plan of a batch of bibliographic entries against the items their owner has.

use std::collections::{BTreeMap, HashMap};

use fvoci_model::dav::library_item::{
    LibraryItem, LibraryVisibility, UpsertLibraryItem, ZoteroLibraryId,
};
use fvoci_model::paper::{CitekeyOrigin, ParsedBibEntry};

use crate::error::StoreError;

/// An item of the owner's that an entry may match, and where its citekey came from
/// (`library_items.citekey_origin`).
#[derive(Debug, Clone)]
pub(crate) struct HeldItem {
    pub(crate) item: LibraryItem,
    pub(crate) origin: CitekeyOrigin,
}

/// What a batch of entries does to the owner's items: how many it adds, updates and
/// leaves out, and the rows to write paired with where each row's citekey came from.
#[derive(Debug)]
pub(crate) struct BibPlan {
    pub(crate) imported: u32,
    pub(crate) updated: u32,
    pub(crate) left: u32,
    /// Each planned upsert paired with its citekey origin ([`CitekeyOrigin::Source`]
    /// only for a key an entry's source gave, or one an item had from its source and keeps).
    pub(crate) entries: Vec<(UpsertLibraryItem, CitekeyOrigin)>,
}

/// The citekey of `entry` merged into `prev`, and where it came from: the entry's own
/// if its source gave it; else the item's if its source gave that (a generated key never
/// takes the place of a given one); else the entry's generated key, or the item's.
fn merged_citekey(
    entry: &ParsedBibEntry,
    prev: Option<&HeldItem>,
) -> (Option<String>, CitekeyOrigin) {
    if let Some(key) = entry.source_citekey() {
        return (Some(key.to_owned()), CitekeyOrigin::Source);
    }
    match prev {
        Some(p) if p.origin == CitekeyOrigin::Source && p.item.citekey.is_some() => {
            (p.item.citekey.clone(), CitekeyOrigin::Source)
        }
        Some(p) if entry.citekey.is_none() => (p.item.citekey.clone(), p.origin),
        _ => (entry.citekey.clone(), CitekeyOrigin::Generated),
    }
}

fn merge_bib_entry(
    owner_id: &str,
    default_vis: &LibraryVisibility,
    entry: &ParsedBibEntry,
    prev: Option<&HeldItem>,
) -> (UpsertLibraryItem, CitekeyOrigin) {
    let (citekey, origin) = merged_citekey(entry, prev);
    let upsert = match prev.map(|held| &held.item) {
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
            citekey,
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
            citekey,
            dav_node_id: None,
        },
    };
    (upsert, origin)
}

/// The item a new row of the plan is, as later entries of the batch match it.
fn held_of(merged: &UpsertLibraryItem, origin: CitekeyOrigin) -> HeldItem {
    HeldItem {
        item: LibraryItem {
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
        },
        origin,
    }
}

/// What a batch of bibliographic entries does to the owner's items `pool`. An entry
/// matches an item by its DOI, by the citekey its source named where the item's key is
/// one its source gave too, or by its item key (seeded from the first of these it has,
/// else from its title, year and first author); never by a citekey either side
/// generated, which two works may share. An entry imported as the owner's alone
/// (`default_vis` [`LibraryVisibility::Owner`]) that matches an item shared in a
/// workspace is left out: merging it would show what was imported privately (from the
/// person's own space, say) to that workspace.
pub(crate) fn plan_bib_upserts(
    owner_id: &str,
    default_vis: &LibraryVisibility,
    valid: &[&ParsedBibEntry],
    mut pool: Vec<HeldItem>,
) -> Result<BibPlan, StoreError> {
    let (mut by_doi, mut by_ck, mut by_key) = (HashMap::new(), HashMap::new(), HashMap::new());
    for (i, held) in pool.iter().enumerate() {
        let it = &held.item;
        if let Some(ref d) = it.doi {
            by_doi.entry(d.to_ascii_lowercase()).or_insert(i);
        }
        if let (Some(c), CitekeyOrigin::Source) = (&it.citekey, held.origin) {
            by_ck.entry(c.clone()).or_insert(i);
        }
        by_key.entry(it.item_key.as_str().to_owned()).or_insert(i);
    }
    let mut planned: BTreeMap<(String, String), (UpsertLibraryItem, CitekeyOrigin)> =
        BTreeMap::new();
    let (mut imported, mut updated, mut left) = (0_u32, 0_u32, 0_u32);
    for entry in valid {
        let hit = entry
            .doi
            .as_deref()
            .and_then(|d| by_doi.get(&d.to_ascii_lowercase()).copied())
            .or_else(|| {
                // A citekey its source named is the entry's identity, and matches an
                // item's only where that one's source named it too; one generated from
                // author, year and title word may be another work's as well.
                entry.source_citekey().and_then(|c| {
                    by_ck
                        .get(c)
                        .copied()
                        .filter(|&i| entry.doi.is_none() || pool[i].item.doi.is_none())
                })
            })
            .or_else(|| by_key.get(entry.item_key.as_str()).copied());
        let private = *default_vis == LibraryVisibility::Owner;
        if private && hit.is_some_and(|i| pool[i].item.visibility != LibraryVisibility::Owner) {
            left += 1;
            continue;
        }
        let (merged, origin) = merge_bib_entry(owner_id, default_vis, entry, hit.map(|i| &pool[i]));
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
            (p.item.title, p.item.authors, p.item.year) =
                (merged.title.clone(), merged.authors.clone(), merged.year);
            (p.item.doi, p.item.venue, p.item.citekey) = (
                merged.doi.clone(),
                merged.venue.clone(),
                merged.citekey.clone(),
            );
            p.origin = origin;
            i
        } else {
            pool.push(held_of(&merged, origin));
            pool.len() - 1
        };
        if let Some(ref d) = merged.doi {
            by_doi.insert(d.to_ascii_lowercase(), idx);
        }
        if let (Some(c), CitekeyOrigin::Source) = (&merged.citekey, origin) {
            by_ck.insert(c.clone(), idx);
        }
        by_key.insert(merged.item_key.as_str().to_owned(), idx);
        planned.insert(
            (
                merged.library_id.to_string(),
                merged.item_key.as_str().to_owned(),
            ),
            (merged, origin),
        );
    }
    Ok(BibPlan {
        imported,
        updated,
        left,
        entries: planned.into_values().collect(),
    })
}

#[cfg(test)]
mod tests {
    use fvoci_model::dav::library_item::{
        LibraryItem, LibraryVisibility, UpsertLibraryItem, ZoteroItemKey, ZoteroLibraryId,
    };
    use fvoci_model::paper::{
        BibliographyFormat, CitekeyOrigin, ParsedBibEntry, parse_bibliography,
    };

    use super::{BibPlan, HeldItem, plan_bib_upserts};

    fn held(visibility: LibraryVisibility) -> HeldItem {
        HeldItem {
            item: LibraryItem {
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
            },
            origin: CitekeyOrigin::Generated,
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
        let plan = plan_bib_upserts(
            "me",
            &LibraryVisibility::Owner,
            &[&entry],
            vec![held(shared.clone())],
        )
        .expect("planned");
        assert_eq!((plan.imported, plan.updated, plan.left), (0, 0, 1));
        assert!(plan.entries.is_empty(), "the shared item is left as it is");
        let plan = plan_bib_upserts("me", &shared, &[&entry], vec![held(shared.clone())])
            .expect("planned");
        assert_eq!(
            (plan.updated, plan.left),
            (1, 0),
            "shared, it merges as ever"
        );
        assert_eq!(
            plan.entries[0].0.title.as_deref(),
            Some("Imported privately")
        );
        let plan = plan_bib_upserts(
            "me",
            &LibraryVisibility::Owner,
            &[&entry],
            vec![held(LibraryVisibility::Owner)],
        )
        .expect("planned");
        assert_eq!(
            (plan.updated, plan.left),
            (1, 0),
            "private into private merges"
        );
    }

    /// The item the plan writes for `row`, as the store would hold it.
    fn stored(row: &UpsertLibraryItem) -> LibraryItem {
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

    /// The items `plan` writes, as the store would hold them, each with its key's origin.
    fn pool_of(plan: &BibPlan) -> Vec<HeldItem> {
        plan.entries
            .iter()
            .map(|(row, origin)| HeldItem {
                item: stored(row),
                origin: *origin,
            })
            .collect()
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
            let all = plan_bib_upserts("me", &owner, &both, Vec::new()).expect("planned");
            assert_eq!(
                (all.imported, all.updated, all.entries.len()),
                (2, 0, 2),
                "{format:?}: one file"
            );
            let first = plan_bib_upserts("me", &owner, &both[..1], Vec::new()).expect("planned");
            let BibPlan {
                imported, updated, ..
            } = plan_bib_upserts("me", &owner, &both[1..], pool_of(&first)).expect("planned");
            assert_eq!(
                (imported, updated),
                (1, 0),
                "{format:?}: after the first is stored"
            );
            let BibPlan {
                imported, updated, ..
            } = plan_bib_upserts("me", &owner, &both, pool_of(&all)).expect("planned");
            assert_eq!(
                (imported, updated),
                (0, 2),
                "{format:?}: the same file again"
            );
        }
    }

    #[test]
    fn a_key_its_source_gives_never_merges_into_an_item_whose_key_was_generated() {
        let owner = LibraryVisibility::Owner;
        // No DOI and no key of its source's: the key `lecun2015deep` is generated.
        let deep = "TY  - JOUR\nAU  - LeCun, Yann\nTI  - Deep learning\nPY  - 2015\nER  -\n";
        let parsed =
            parse_bibliography(deep.as_bytes(), Some(BibliographyFormat::Ris)).expect("one work");
        let first = plan_bib_upserts("me", &owner, &[&parsed[0]], Vec::new()).expect("planned");
        assert_eq!(first.entries[0].0.citekey.as_deref(), Some("lecun2015deep"));
        assert_eq!(first.entries[0].1, CitekeyOrigin::Generated);
        // Another work that gives that key as its own, in each format that can.
        for (format, text) in [
            (
                BibliographyFormat::Enw,
                "%0 Journal Article\n%A Bengio, Yoshua\n%T Learning deep architectures\n\
                 %D 2009\n%F lecun2015deep\n",
            ),
            (
                BibliographyFormat::Ris,
                "TY  - JOUR\nAU  - Bengio, Yoshua\nTI  - Learning deep architectures\n\
                 PY  - 2009\nID  - lecun2015deep\nER  -\n",
            ),
            (
                BibliographyFormat::BibTex,
                "@article{lecun2015deep,\n  title = {Learning deep architectures},\n  \
                 author = {Bengio, Yoshua},\n  year = {2009}\n}\n",
            ),
        ] {
            let given = parse_bibliography(text.as_bytes(), Some(format)).expect("one work");
            assert_eq!(
                given[0].source_citekey(),
                Some("lecun2015deep"),
                "{format:?}"
            );
            let second =
                plan_bib_upserts("me", &owner, &[&given[0]], pool_of(&first)).expect("planned");
            assert_eq!(
                (second.imported, second.updated),
                (1, 0),
                "{format:?}: an item of its own"
            );
            assert_ne!(
                second.entries[0].0.item_key, first.entries[0].0.item_key,
                "{format:?}: the first work's item is not written"
            );
            assert_eq!(second.entries[0].1, CitekeyOrigin::Source, "{format:?}");
            // The same file again merges into the item it made, by its item key.
            let mut pool = pool_of(&first);
            pool.extend(pool_of(&second));
            let again = plan_bib_upserts("me", &owner, &[&given[0]], pool).expect("planned");
            assert_eq!((again.imported, again.updated), (0, 1), "{format:?}: again");
            assert_eq!(again.entries[0].0.item_key, second.entries[0].0.item_key);
            // With the DOI of the generated key's item, it is that work, and merges.
            let mut with_doi = given[0].clone();
            with_doi.doi = Some("10.1038/nature14539".to_owned());
            let mut pool = pool_of(&first);
            pool[0].item.doi = with_doi.doi.clone();
            let same = plan_bib_upserts("me", &owner, &[&with_doi], pool).expect("planned");
            assert_eq!((same.imported, same.updated), (0, 1), "{format:?}: one DOI");
        }
    }

    #[test]
    fn a_generated_key_never_takes_the_place_of_one_its_source_gave() {
        let owner = LibraryVisibility::Owner;
        let bib = "@article{kim2025,\n  title = {Deep retrieval},\n  author = {Kim, Jisu},\n  \
                   year = {2025},\n  doi = {10.1000/kim2025}\n}\n";
        let parsed =
            parse_bibliography(bib.as_bytes(), Some(BibliographyFormat::BibTex)).expect("one work");
        let first = plan_bib_upserts("me", &owner, &[&parsed[0]], Vec::new()).expect("planned");
        assert_eq!(first.entries[0].1, CitekeyOrigin::Source);
        // The same work from RIS, with no `ID`: its key is generated.
        let ris = "TY  - JOUR\nAU  - Kim, Jisu\nTI  - Deep retrieval, revised\nPY  - 2025\n\
                   DO  - 10.1000/kim2025\nER  -\n";
        let parsed =
            parse_bibliography(ris.as_bytes(), Some(BibliographyFormat::Ris)).expect("one work");
        assert_eq!(parsed[0].citekey_origin, CitekeyOrigin::Generated);
        let merged =
            plan_bib_upserts("me", &owner, &[&parsed[0]], pool_of(&first)).expect("planned");
        assert_eq!(
            (merged.imported, merged.updated),
            (0, 1),
            "one DOI, one work"
        );
        assert_eq!(merged.entries[0].0.citekey.as_deref(), Some("kim2025"));
        assert_eq!(merged.entries[0].1, CitekeyOrigin::Source);
        assert_eq!(
            merged.entries[0].0.title.as_deref(),
            Some("Deep retrieval, revised")
        );
    }
}
