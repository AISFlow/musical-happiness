use super::*;
use crate::files::testing::{scratch, write};
use crate::guard::assert_places;

#[test]
fn a_pointer_to_a_missing_document_is_refused() {
    let root = scratch("doc-links");
    write(&root, "docs/handoff.md", "# Handoff\n");
    write(&root, "apps/web/package.json", "{}\n");
    write(&root, "apps/web/src/lib/README.md", "# Layers\n");
    write(&root, "apps/web/docs/a.md", "");
    let top: BTreeSet<String> = ["docs", "apps", "crates"].map(str::to_owned).into();
    // Written with stand-ins, so that this file holds no pointer of its own: `^` is
    // a backtick and `~` opens a link's target.
    let text = "See ^docs/handoff.md^ and ^src/lib/README.md^.\n\
                The notes were in ^docs/notes.md^.\n\
                [layers]~../src/lib/README.md) [gone]~../docs/gone.md#top)\n\
                Data: ^Export/Home.md^, ^https://x.org/a/b.md^, ^README.md^.\n"
        .replace('^', "`")
        .replace('~', "](");
    let found: Vec<String> = find(&root, &top, "apps/web/docs/a.md", &text)
        .expect("the scratch package is read")
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_places(
        &found,
        &[
            ("apps/web/docs/a.md:2", "docs/notes.md"),
            ("apps/web/docs/a.md:3", "../docs/gone.md"),
        ],
    );
}

#[test]
fn the_copies_of_another_repository_are_those_its_manifest_lists() {
    assert_eq!(
        copied(
            "vendor/x/upstream.json",
            r#"{"LICENSE": "1c3a", "src/a.ts": "d35f"}"#
        )
        .expect("the manifest reads"),
        ["vendor/x/upstream/LICENSE", "vendor/x/upstream/src/a.ts"]
    );
}

#[test]
fn approved_md_and_txt_files_pass_and_unapproved_ones_are_rejected() {
    for approved in [
        "README.md",
        "AGENTS.md",
        "CLAUDE.md",
        "contracts/websocket.md",
        "docs/configuration.md",
        "docs/fvoci-cdn.md",
        "deploy/oci-embed/README.md",
        ".agents/skills/rust-best-practices/SKILL.md",
        ".agents/skills/rust-best-practices/references/effective-rust.md",
        "crates/analyzer/dictionary/NOTICE.txt",
        "crates/server/tests/api/role_table/board.txt",
        "crates/server/tests/api/role_table/wiki.txt",
        "crates/server/tests/regression/golden/permissions_open.txt",
        "crates/server/tests/regression/golden/permissions_private.txt",
        "apps/web/tools/fonts/charsets/joyo.txt",
        "apps/web/tools/licenses/OFL-1.1.txt",
        "apps/web/tools/licenses/tidy-wasm-license.txt",
        "crates/server/src/lib.rs",
    ] {
        assert!(is_approved_doc_or_txt(approved), "{approved} must pass");
    }
    for rejected in [
        "HANDOFF.md",
        "docs/handoff.md",
        "apps/web/docs/handoff.md",
        "apps/web/docs/notes.md",
        "apps/web/src/lib/README.md",
        "apps/web/src/lib/components/README.md",
        "apps/web/src/lib/features/README.md",
        "apps/web/src/lib/ui/README.md",
        "crates/server/assets/templates/README.md",
        "README.MD",
        "notes.txt",
        "xtask/exceptions.txt",
        "apps/web/tools/fonts/charsets/nested/sub.txt",
        "apps/web/tools/fonts/charsets/.txt",
        "apps/web/tools/licenses/extra.txt",
    ] {
        assert!(!is_approved_doc_or_txt(rejected), "{rejected} must fail");
    }
}

#[test]
fn allowlist_manifest_discovery_exempts_only_valid_vendor_manifests() {
    const MSG: &str = "unapproved tracked .md/.txt file";
    let root = scratch("doc-links-allowlist-manifests");
    write(
        &root,
        "vendor/pkg/upstream.json",
        r#"{"README.md": "1c3a", "LICENSE.txt": "d35f"}"#,
    );
    write(&root, "docs/upstream.json", r#"{"secret.md": "1c3a"}"#);
    write(
        &root,
        "vendor/a/b/upstream.json",
        r#"{"nested.md": "1c3a"}"#,
    );
    let files: Vec<String> = [
        "README.md",
        "vendor/pkg/upstream.json",
        "vendor/pkg/upstream/README.md",
        "vendor/pkg/upstream/LICENSE.txt",
        "docs/upstream.json",
        "docs/upstream/secret.md",
        "vendor/a/b/upstream.json",
        "vendor/a/b/upstream/nested.md",
        "stray.txt",
    ]
    .map(str::to_owned)
    .to_vec();
    let found: Vec<String> = allowlist_for_files(&root, &files)
        .expect("valid vendor manifest")
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_places(
        &found,
        &[
            ("docs/upstream/secret.md:1", MSG),
            ("vendor/a/b/upstream/nested.md:1", MSG),
            ("stray.txt:1", MSG),
        ],
    );
    assert!(copied("docs/upstream.json", r#"{"a.md": "1c3a"}"#).is_err());
    assert!(copied("vendor/x/upstream.json", r#"{"a.md": ""}"#).is_err());
    assert!(copied("vendor/x/upstream.json", r#"{"../a.md": "1c3a"}"#).is_err());
}

#[test]
fn allowlist_ignores_untracked_drafts_until_staged() {
    let root = scratch("doc-links-git-index");
    write(&root, "README.md", "# Repo\n");
    write(&root, "draft.md", "# Local draft\n");
    let run_git = |args: &[&str]| {
        let ok = git_in(&root).args(args).status().expect("git");
        assert!(ok.success(), "git {args:?} failed");
    };
    run_git(&["init", "-q"]);
    run_git(&["add", "README.md"]);
    let (count, before) = allowlist_in_root(&root).expect("index checked");
    assert_eq!((count, before.len()), (1, 0), "untracked draft: {before:?}");
    run_git(&["add", "draft.md"]);
    let (count, after) = allowlist_in_root(&root).expect("index checked after stage");
    assert_eq!(count, 2);
    let found: Vec<String> = after.iter().map(ToString::to_string).collect();
    assert_places(
        &found,
        &[("draft.md:1", "unapproved tracked .md/.txt file")],
    );
}

/// The variables git sets in a hook name the caller's repository, and none of them is
/// handed on. Read from the command: the environment of this process is every test's.
#[test]
fn git_is_run_without_the_repository_of_the_caller() {
    let git = git_in(Path::new("."));
    let mut dropped: Vec<&str> = git
        .get_envs()
        .filter_map(|(name, value)| value.is_none().then(|| name.to_str()).flatten())
        .collect();
    dropped.sort_unstable();
    assert_eq!(dropped, ["GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE"]);
}
