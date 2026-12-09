//! Read-only dry-run scanner for native `.fvoci` workspace archives.

use std::collections::{BTreeSet, HashMap, HashSet};

use fvoci_model::{BlockType, WorkspaceMember};

use super::inspect::RawInspection;
use super::registry::{MAX_DETECTED_AUTHORS, MigrationFormat, MigrationTargetModule};
use crate::app::App;
use crate::app::import::archive::{Archive, entry_name, entry_path};
use crate::app::import::native_stream::scan_native_board;
use crate::app::import::staged_authors::StagedAuthor;
use crate::app::import::zip_name::EntryPaths;
use crate::app::import::{ImportOptions, check_native_unpacked_budget, verify_native_header};
use crate::error::AppError;

pub(super) async fn inspect_native_fvoci(
    app: &App,
    zip: &Archive,
    workspace_id: &str,
    caller_id: &str,
    active_members: &[WorkspaceMember],
    largest_file: u64,
) -> Result<RawInspection, AppError> {
    verify_native_header(zip).await?;
    let mut paths = EntryPaths::default();
    let mut container_entries = Vec::new();
    for index in 0..zip.len() {
        let (dir, filename) = entry_name(zip, index)?;
        if filename == "container.jsonl" {
            container_entries.push((index, dir.clone()));
        }
        if !filename.is_empty() && !paths.claim(&entry_path(zip, index)?)? {
            return Err(AppError::bad_request(format_args!(
                "duplicate archive entry: {dir}/{filename}"
            )));
        }
    }
    check_native_unpacked_budget(zip, largest_file).await?;

    let options = ImportOptions {
        workspace_id: workspace_id.to_owned(),
        modified_by: caller_id.to_owned(),
        page_limits: app.limits().pages,
        ..ImportOptions::default()
    };
    let mut modules = BTreeSet::new();
    let mut estimated_items = 0_usize;
    let mut valid_dirs = HashSet::new();
    let mut missing_by_dir: HashMap<String, HashSet<String>> = HashMap::new();
    let mut member_ids = BTreeSet::new();
    let mut diaries: u32 = 0;

    for (index, dir) in container_entries {
        let scanned = scan_native_board(zip, index, dir.clone(), &options).await?;
        for (c_idx, container) in scanned.containers.iter().enumerate() {
            app.require_makes(container)
                .map_err(|error| error.under(&format!("/containers/{c_idx}")))?;
            modules.insert(MigrationTargetModule::from_container_kind(container.kind));
        }
        diaries = diaries.saturating_add(scanned.diaries);
        for (meta, &kept) in scanned.blocks.iter().zip(&scanned.keep) {
            if kept
                && matches!(
                    meta.block_type,
                    BlockType::Card
                        | BlockType::Page
                        | BlockType::Unit
                        | BlockType::Entry
                        | BlockType::Comment
                )
            {
                estimated_items += 1;
            }
        }
        // The commit maps each block by its `createdBy` (one that left the board is no
        // member line), and each member line by its user.
        let people = scanned.creators.into_iter();
        for user_id in people.chain(scanned.members.into_iter().map(|member| member.user_id)) {
            if !user_id.trim().is_empty() && member_ids.len() < MAX_DETECTED_AUTHORS {
                member_ids.insert(user_id);
            }
        }
        valid_dirs.insert(dir.clone());
        missing_by_dir.insert(dir, scanned.files.missing);
    }
    if diaries > 0 {
        // Only whether diaries may come here at all: how many may is the commit's to
        // check, after the duplicates it is asked to leave out are left out.
        app.store().check_room_for_diaries(workspace_id, 0).await?;
    }

    let attachment_count = count_native_files(zip, &valid_dirs, &missing_by_dir)?;
    let raw_authors = resolve_native_authors(active_members, member_ids);
    let target_modules = if modules.is_empty() {
        vec![MigrationTargetModule::Board]
    } else {
        modules.into_iter().collect()
    };

    Ok(RawInspection {
        format: MigrationFormat::Fvoci,
        source_product: MigrationFormat::Fvoci
            .descriptor()
            .source_product
            .to_owned(),
        target_modules,
        estimated_items,
        attachment_count,
        raw_authors,
        warnings: Vec::new(),
    })
}

fn count_native_files(
    zip: &Archive,
    valid_dirs: &HashSet<String>,
    missing_by_dir: &HashMap<String, HashSet<String>>,
) -> Result<usize, AppError> {
    let mut count = 0_usize;
    for index in 0..zip.len() {
        let (dir, filename) = entry_name(zip, index)?;
        if filename.is_empty() || filename == "version.json" || filename == "container.jsonl" {
            continue;
        }
        if valid_dirs.contains(&dir)
            && !missing_by_dir
                .get(&dir)
                .is_some_and(|missing| missing.contains(&filename))
        {
            count += 1;
        }
    }
    Ok(count)
}

/// Resolves display names strictly from active non-guest members of the current workspace
/// (behind `org_wall`), never touching the global `users` table for untrusted archive UUIDs.
fn resolve_native_authors(
    active_members: &[WorkspaceMember],
    member_ids: BTreeSet<String>,
) -> Vec<StagedAuthor> {
    let by_id: HashMap<&str, &WorkspaceMember> = active_members
        .iter()
        .map(|member| (member.user_id.as_str(), member))
        .collect();
    let mut out = Vec::with_capacity(member_ids.len());
    for uid in member_ids {
        let display = match by_id.get(uid.as_str()) {
            Some(member) if !member.display_name.is_empty() => member.display_name.clone(),
            Some(member) if !member.username.is_empty() => format!("@{}", member.username),
            _ => {
                let short = fvoci_model::first_chars(&uid, 8);
                format!("구성원 ({short})")
            }
        };
        out.push(StagedAuthor {
            external_key: uid,
            display_name: display,
            email: None,
        });
    }
    out
}
