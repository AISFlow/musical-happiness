//! Unit regression tests for PR #448 R2 hardening fixes:
//! - Global per-`user_id` caps across orgs for scratch, locks, empty wiki dirs, and PUT aliases
//! - `Arc<[u8]>` zero-copy sharing on scratch reads
//! - Atomic `put_scratch` precondition & lock checks and `delete_promoted_scratch`
//! - Recursive scratch collection `MOVE`/`COPY`, descendant cleanup, and self-descendant refusal
//! - Truncated front matter rejection (`413`), Wiki property/kind preservation, and Trip date inference.

use std::sync::Arc;
use std::time::Duration;

use fvoci_model::ContainerKind;
use fvoci_model::dav::DavNodeKind;
use fvoci_model::knowledge::{PageFrontmatter, PageProperty, PropertyKind, PropertyScalar};
use fvoci_webdav::{Depth, Overwrite};

use super::locks_scratch::{LockSpec, LockVisibility, ScratchKey, VaultKey, VaultRuntime};
use super::parse::{
    infer_trip_day_from_filename, merge_existing_wiki_frontmatter, parse_markdown,
    title_from_filename,
};
use super::scratch::{
    EtagMatchSpec, ExpectedGeneration, ScratchClass, ScratchError, ScratchKind, ScratchPutGuard,
};
use super::scratch_transfer::{ScratchTransfer, TransferKind};

#[test]
fn scratch_arc_sharing_and_global_byte_cap_across_orgs() {
    let rt = VaultRuntime::default();
    let no_guard = ScratchPutGuard::default();
    let chunk = vec![b'a'; 4 * 1024 * 1024];

    // 4 MiB in org-1 + 4 MiB in org-2 reaches user's global 8 MiB ceiling.
    let k1 = ScratchKey::new("org-1", "ws-1", "user-a", ".a.tmp");
    let k2 = ScratchKey::new("org-2", "ws-2", "user-a", ".b.tmp");
    let k3 = ScratchKey::new("org-3", "ws-3", "user-a", ".c.tmp");
    assert!(
        rt.put_scratch(k1, ScratchClass::AtomicTemp, chunk.clone(), 1, &no_guard)
            .is_ok()
    );
    assert!(
        rt.put_scratch(k2, ScratchClass::AtomicTemp, chunk, 2, &no_guard)
            .is_ok()
    );
    assert_eq!(
        rt.put_scratch(k3, ScratchClass::AtomicTemp, b"z".to_vec(), 3, &no_guard),
        Err(ScratchError::StorageFull),
        "single user must not exceed 8 MiB across orgs"
    );

    // Another tenant's user still has full headroom.
    let other = ScratchKey::new("org-4", "ws-4", "user-b", ".ok.tmp");
    assert!(
        rt.put_scratch(
            other,
            ScratchClass::AtomicTemp,
            b"ok".to_vec(),
            4,
            &no_guard
        )
        .is_ok()
    );

    // `get_scratch` and `list_scratch_children` share the same `Arc<[u8]>` buffer (O(1) clone).
    let g1 = rt.get_scratch(k1).expect("k1 present");
    let g2 = rt.get_scratch(k1).expect("k1 present again");
    match (&g1.kind, &g2.kind) {
        (ScratchKind::Resource { bytes: b1, .. }, ScratchKind::Resource { bytes: b2, .. }) => {
            assert!(Arc::ptr_eq(b1, b2), "scratch bytes must clone in O(1)");
        }
        other => panic!("expected Resource, got {other:?}"),
    }
}

#[test]
fn aliases_and_empty_wiki_dirs_enforce_global_user_cap_and_fail_on_full_org() {
    let rt = VaultRuntime::default();
    // Fill org-full's empty_wiki_dirs org cap (256) using 4 distinct users (64 each).
    for u in 0..4 {
        let uid = format!("user-{u}");
        for i in 0..64 {
            let page_id = format!("p-{u}-{i}");
            assert!(
                rt.mark_empty_wiki_dir("org-full", "ws-1", &uid, &page_id)
                    .is_ok(),
                "u={u} i={i}"
            );
        }
    }
    // A 5th user owning zero markers in org-full receives StorageFull instead of silent drop.
    assert!(!rt.has_empty_wiki_dir_room("org-full", "ws-1", "user-new", "p-new"));
    assert_eq!(
        rt.mark_empty_wiki_dir("org-full", "ws-1", "user-new", "p-new"),
        Err(ScratchError::StorageFull)
    );
    assert!(!rt.has_empty_wiki_dir("org-full", "ws-1", "p-new"));

    // Same for PUT aliases: fill org-full (256) with 4 users (64 each), 5th user gets StorageFull.
    for u in 0..4 {
        let uid = format!("alias-u-{u}");
        for i in 0..64 {
            let rel = format!("f-{u}-{i}.md");
            assert!(
                rt.record_put_alias("org-full", "ws-1", "c-1", &uid, &rel, &rel)
                    .is_ok(),
                "alias u={u} i={i}"
            );
        }
    }
    assert!(!rt.has_put_alias_room("org-full", "ws-1", "c-1", "alias-new", "new.md"));
    assert_eq!(
        rt.record_put_alias("org-full", "ws-1", "c-1", "alias-new", "new.md", "b-new"),
        Err(ScratchError::StorageFull)
    );
    assert!(
        rt.lookup_put_alias("org-full", "ws-1", "c-1", "alias-new", "new.md")
            .is_none()
    );
    // PUT aliases are isolated per user_id: user-0's alias is invisible to user-1.
    assert_eq!(
        rt.lookup_put_alias("org-full", "ws-1", "c-1", "alias-u-0", "f-0-0.md")
            .as_deref(),
        Some("f-0-0.md")
    );
    assert!(
        rt.lookup_put_alias("org-full", "ws-1", "c-1", "alias-u-1", "f-0-0.md")
            .is_none(),
        "user B must never resolve user A's PUT creation alias"
    );
}

#[test]
fn atomic_put_scratch_preconditions() {
    let rt = VaultRuntime::default();
    let key = ScratchKey::new("org-1", "ws-1", "user-a", ".note.md.tmp");
    let no_guard = ScratchPutGuard::default();

    let (created, etag1) = rt
        .put_scratch(key, ScratchClass::AtomicTemp, b"v1".to_vec(), 10, &no_guard)
        .expect("initial put");
    assert!(created);
    let gen1 = rt.get_scratch(key).expect("entry1").generation;

    // Concurrent PUT succeeds and advances generation.
    let (created2, etag2) = rt
        .put_scratch(key, ScratchClass::AtomicTemp, b"v2".to_vec(), 20, &no_guard)
        .expect("second put");
    assert!(!created2);
    assert_ne!(etag1, etag2);
    let gen2 = rt.get_scratch(key).expect("entry2").generation;
    assert!(gen2 > gen1, "generation must increase monotonically");

    // Stale If-Match / If-None-Match: * / expected_generation all fail with 412 and preserve v2.
    let stale_if_match = ScratchPutGuard {
        if_match: Some(EtagMatchSpec::Tags(vec![format!("\"{etag1}\"")])),
        ..ScratchPutGuard::default()
    };
    assert_eq!(
        rt.put_scratch(
            key,
            ScratchClass::AtomicTemp,
            b"stale".to_vec(),
            30,
            &stale_if_match
        ),
        Err(ScratchError::PreconditionFailed)
    );
    let if_none_star = ScratchPutGuard {
        if_none_match: Some(EtagMatchSpec::Any),
        ..ScratchPutGuard::default()
    };
    assert_eq!(
        rt.put_scratch(
            key,
            ScratchClass::AtomicTemp,
            b"dup".to_vec(),
            31,
            &if_none_star
        ),
        Err(ScratchError::PreconditionFailed)
    );
    let stale_gen = ScratchPutGuard {
        expected_generation: ExpectedGeneration::Generation(gen1),
        ..ScratchPutGuard::default()
    };
    assert_eq!(
        rt.put_scratch(
            key,
            ScratchClass::AtomicTemp,
            b"old".to_vec(),
            32,
            &stale_gen
        ),
        Err(ScratchError::PreconditionFailed)
    );
}

#[test]
fn atomic_put_scratch_locks_and_generation_delete() {
    let rt = VaultRuntime::default();
    let key = ScratchKey::new("org-1", "ws-1", "user-a", ".note.md.tmp");
    let no_guard = ScratchPutGuard::default();
    rt.put_scratch(key, ScratchClass::AtomicTemp, b"v2".to_vec(), 20, &no_guard)
        .expect("seed");
    let gen2 = rt.get_scratch(key).expect("entry2").generation;

    // Active lock blocks put_scratch atomically under the same mutex unless token is submitted.
    let lock = rt
        .acquire_lock(
            VaultKey::new("org-1", "ws-1", ".note.md.tmp"),
            LockSpec {
                owner_user_id: "user-a",
                kind: DavNodeKind::Resource,
                visibility: LockVisibility::ScratchPrivate,
                depth: Depth::Zero,
                owner_xml: None,
                ttl: Duration::from_secs(60),
            },
        )
        .expect("acquire lock");
    assert!(matches!(
        rt.put_scratch(key, ScratchClass::AtomicTemp, b"v3".to_vec(), 33, &no_guard),
        Err(ScratchError::Locked { .. })
    ));
    let with_token = ScratchPutGuard {
        submitted_tokens: std::slice::from_ref(&lock.token),
        ..ScratchPutGuard::default()
    };
    assert!(
        rt.put_scratch(
            key,
            ScratchClass::AtomicTemp,
            b"v3".to_vec(),
            34,
            &with_token
        )
        .is_ok()
    );
    let gen3 = rt.get_scratch(key).expect("entry3").generation;

    // `delete_promoted_scratch` keeps a source that is newer than the one promoted, or that
    // is locked by now and the request holds no token of.
    let mut promoted = ScratchTransfer {
        kind: TransferKind::Move,
        overwrite: Overwrite::Allowed,
        expected_src_generation: None,
        src_lock_path: ".note.md.tmp",
        dst_lock_path: "c:wiki/note.md",
        submitted_tokens: std::slice::from_ref(&lock.token),
    };
    assert!(!rt.delete_promoted_scratch(key, gen2, &promoted));
    promoted.submitted_tokens = &[];
    assert!(!rt.delete_promoted_scratch(key, gen3, &promoted));
    assert!(rt.get_scratch(key).is_some(), "kept: newer, then locked");
    promoted.submitted_tokens = std::slice::from_ref(&lock.token);
    assert!(rt.delete_promoted_scratch(key, gen3, &promoted));
    assert!(rt.get_scratch(key).is_none(), "v3 deleted on matching gen");
}

#[test]
fn recursive_scratch_collection_move_copy_descendant_cleanup_and_self_refusal() {
    let rt = VaultRuntime::default();
    let no_guard = ScratchPutGuard::default();
    let root = ScratchKey::new("org-1", "ws-1", "user-a", ".obsidian");
    let nested = ScratchKey::new("org-1", "ws-1", "user-a", ".obsidian/plugins/app.json");
    assert!(
        rt.put_scratch(
            nested,
            ScratchClass::Metadata,
            b"{\"ok\":true}".to_vec(),
            1,
            &no_guard
        )
        .is_ok()
    );

    let moving = ScratchTransfer {
        kind: TransferKind::Move,
        overwrite: Overwrite::Allowed,
        expected_src_generation: None,
        src_lock_path: "s:source",
        dst_lock_path: "s:destination",
        submitted_tokens: &[],
    };
    let copying = ScratchTransfer {
        kind: TransferKind::Copy,
        ..moving
    };

    // Moving or copying a collection into its own descendant returns Forbidden (403).
    assert_eq!(
        rt.transfer_scratch(root, ".obsidian/plugins/sub", &moving, 2),
        Err(ScratchError::Forbidden)
    );
    assert_eq!(
        rt.transfer_scratch(root, ".obsidian/sub", &copying, 3),
        Err(ScratchError::Forbidden)
    );

    // Recursive COPY copies collection + all descendants.
    let created = rt
        .transfer_scratch(root, ".remotely-save-copy", &copying, 4)
        .expect("recursive copy");
    assert!(created);
    let copied_leaf = ScratchKey::new(
        "org-1",
        "ws-1",
        "user-a",
        ".remotely-save-copy/plugins/app.json",
    );
    assert!(rt.get_scratch(copied_leaf).is_some(), "copied descendant");
    assert!(rt.get_scratch(nested).is_some(), "original kept on copy");

    // Recursive MOVE moves collection + all descendants and removes old paths.
    let moved_created = rt
        .transfer_scratch(root, ".remotely-save-moved", &moving, 5)
        .expect("recursive move");
    assert!(moved_created);
    assert!(rt.get_scratch(root).is_none());
    assert!(rt.get_scratch(nested).is_none());
    let moved_leaf = ScratchKey::new(
        "org-1",
        "ws-1",
        "user-a",
        ".remotely-save-moved/plugins/app.json",
    );
    assert!(rt.get_scratch(moved_leaf).is_some(), "moved descendant");

    // Resource overwriting existing collection removes ALL orphaned descendants.
    let file_src = ScratchKey::new("org-1", "ws-1", "user-a", ".single.tmp");
    rt.put_scratch(
        file_src,
        ScratchClass::AtomicTemp,
        b"solo".to_vec(),
        6,
        &no_guard,
    )
    .expect("put single");
    let overwritten = rt
        .transfer_scratch(file_src, ".remotely-save-moved", &moving, 7)
        .expect("overwrite collection with resource");
    assert!(!overwritten);
    assert!(
        rt.get_scratch(moved_leaf).is_none(),
        "descendant of overwritten collection must be removed"
    );
    assert!(matches!(
        rt.get_scratch(ScratchKey::new(
            "org-1",
            "ws-1",
            "user-a",
            ".remotely-save-moved"
        ))
        .map(|e| e.kind),
        Some(ScratchKind::Resource { .. })
    ));
}

#[test]
fn frontmatter_truncation_property_preservation_and_trip_date_inference() {
    // 1) Truncated YAML front matter (> 64 KiB) returns 413 Payload Too Large.
    let big_val = "x".repeat(70 * 1024);
    let huge_md = format!("---\ntitle: \"Huge\"\nprop: \"{big_val}\"\n---\nBody\n");
    let err = parse_markdown(ContainerKind::Wiki, &huge_md).expect_err("must reject truncated fm");
    assert_eq!(err.status(), 413, "truncated front matter must be 413");

    // 2) `publish`, `cssclass`, `cssclasses` are parsed as user properties, and merging with
    // existing Wiki frontmatter preserves Select/Url kinds and colliding generated-key props.
    let md = concat!(
        "---\n",
        "id: \"page-uuid\"\n",
        "title: \"Spec\"\n",
        "status: \"Open\"\n",
        "endpoint: \"https://example.test/a:\"\n",
        "publish: true\n",
        "cssclasses: \"wide\"\n",
        "---\nBody\n",
    );
    let parsed = parse_markdown(ContainerKind::Wiki, md).expect("parse ok");
    let parsed_fm = parsed.wiki_frontmatter.expect("wiki fm");
    assert!(parsed_fm.properties.iter().any(|p| p.key == "publish"));
    assert!(parsed_fm.properties.iter().any(|p| p.key == "cssclasses"));

    let existing = PageFrontmatter {
        aliases: Vec::new(),
        tags: Vec::new(),
        properties: vec![
            PageProperty {
                key: "status".into(),
                kind: PropertyKind::Select,
                value: PropertyScalar::Text("Open".into()),
            },
            PageProperty {
                key: "endpoint".into(),
                kind: PropertyKind::Url,
                value: PropertyScalar::Text("https://example.test/a:".into()),
            },
            PageProperty {
                key: "id".into(),
                kind: PropertyKind::Text,
                value: PropertyScalar::Text("custom-user-id".into()),
            },
        ],
    };
    let merged = merge_existing_wiki_frontmatter(parsed_fm, &existing);
    let status = merged
        .properties
        .iter()
        .find(|p| p.key == "status")
        .expect("status");
    assert_eq!(status.kind, PropertyKind::Select, "Select kind preserved");
    let endpoint = merged
        .properties
        .iter()
        .find(|p| p.key == "endpoint")
        .expect("endpoint");
    assert_eq!(endpoint.kind, PropertyKind::Url, "Url kind preserved");
    let custom_id = merged
        .properties
        .iter()
        .find(|p| p.key == "id")
        .expect("colliding user id preserved");
    assert_eq!(
        custom_id.value,
        PropertyScalar::Text("custom-user-id".into())
    );

    // 3) Trip filename date inference checks calendar date BEFORE stripping digits-dash.
    assert_eq!(
        infer_trip_day_from_filename("2026-12-18-Day-1.md").as_deref(),
        Some("2026-12-18")
    );
    assert_eq!(
        title_from_filename(ContainerKind::Trip, "2026-12-18-Day-1.md", None),
        "Day-1"
    );
    assert_eq!(
        infer_trip_day_from_filename("02-2026-12-18-Day-1.md").as_deref(),
        Some("2026-12-18")
    );
    assert_eq!(
        title_from_filename(ContainerKind::Trip, "02-2026-12-18-Day-1.md", None),
        "Day-1"
    );
}
