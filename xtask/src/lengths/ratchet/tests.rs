use std::path::PathBuf;
use std::process::Command;

use super::*;
use crate::files::testing::{scratch, write};

/// What a change that grew nothing past its limit finds.
const NONE: [&str; 0] = [];

fn file(name: &str, lines: usize) -> Length {
    Length {
        subject: Subject::File(name.to_owned()),
        lines,
        at: 1,
    }
}

fn before(changed: &[(&str, usize, usize)], untracked: &[&str]) -> Before {
    Before {
        commit: "abc".to_owned(),
        changed: changed
            .iter()
            .map(|&(name, added, removed)| (name.to_owned(), Was::Counted { added, removed }))
            .collect(),
        untracked: untracked.iter().map(|name| (*name).to_owned()).collect(),
        ..Before::default()
    }
}

fn grown(measured: &[Length], before: &Before) -> Vec<String> {
    judge(measured, before)
        .into_iter()
        .map(|line| line.split(':').next().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_short_file_grows_to_the_limit_and_no_further() {
    let at_limit = before(&[("crates/a/src/lib.rs", 100, 0)], &[]);
    assert_eq!(grown(&[file("crates/a/src/lib.rs", 500)], &at_limit), NONE);
    let past = before(&[("crates/a/src/lib.rs", 101, 0)], &[]);
    assert_eq!(
        grown(&[file("crates/a/src/lib.rs", 501)], &past),
        ["crates/a/src/lib.rs"]
    );
}

#[test]
fn a_long_file_does_not_grow_and_may_shrink() {
    let grew = before(&[("crates/a/src/long.rs", 3, 2)], &[]);
    assert_eq!(
        grown(&[file("crates/a/src/long.rs", 801)], &grew),
        ["crates/a/src/long.rs"],
        "800 lines before, one more now"
    );
    let same = before(&[("crates/a/src/long.rs", 2, 2)], &[]);
    assert_eq!(grown(&[file("crates/a/src/long.rs", 800)], &same), NONE);
    let shrank = before(&[("crates/a/src/long.rs", 0, 9)], &[]);
    assert_eq!(grown(&[file("crates/a/src/long.rs", 791)], &shrank), NONE);
    let untouched = before(&[], &[]);
    assert_eq!(
        grown(&[file("crates/a/src/long.rs", 900)], &untouched),
        NONE,
        "a file the change did not touch is as it was"
    );
    let mut counted = before(&[], &[]);
    counted
        .changed
        .insert("crates/a/src/long.rs".to_owned(), Was::Lines(800));
    assert_eq!(
        grown(&[file("crates/a/src/long.rs", 801)], &counted),
        ["crates/a/src/long.rs"],
        "a file counted from its blob"
    );
}

#[test]
fn a_new_file_is_one_that_had_no_lines() {
    let added = before(&[("crates/a/src/new.rs", 501, 0)], &[]);
    assert_eq!(
        grown(&[file("crates/a/src/new.rs", 501)], &added),
        ["crates/a/src/new.rs"]
    );
    let untracked = before(&[], &["crates/a/src/new.rs"]);
    assert_eq!(
        grown(&[file("crates/a/src/new.rs", 501)], &untracked),
        ["crates/a/src/new.rs"]
    );
    assert_eq!(grown(&[file("crates/a/src/new.rs", 500)], &untracked), NONE);
}

#[test]
fn a_file_of_tests_grows_no_further_than_another() {
    // The lines now, those added and those removed since.
    let cases = [
        (500, 500, 0, true),
        (501, 501, 0, false),
        (501, 1, 0, false),
        (1500, 40, 40, true),
        (1501, 41, 40, false),
        (1499, 0, 1, true),
    ];
    for test in ["crates/a/tests/it.rs", "crates/a/src/b/tests.rs"] {
        for (now, added, removed, passes) in cases {
            let before = before(&[(test, added, removed)], &[]);
            let found = grown(&[file(test, now)], &before);
            assert_eq!(
                found.is_empty(),
                passes,
                "{test}: {now} +{added} -{removed}"
            );
        }
    }
}

#[test]
fn numstat_reads_counts_moves_and_binaries() {
    let read = numstat(
        "3\t1\tcrates/a/src/lib.rs\0-\t-\tcrates/a/raw.rs\0\
         0\t0\t\0crates/a/src/old.rs\0crates/a/src/new.rs\0",
    )
    .expect("the output reads");
    let entry = |path: &str, was: &str, counts| Entry {
        path: path.to_owned(),
        was: was.to_owned(),
        counts,
    };
    assert_eq!(
        read,
        [
            entry("crates/a/src/lib.rs", "crates/a/src/lib.rs", Some((3, 1))),
            entry("crates/a/raw.rs", "crates/a/raw.rs", None),
            entry("crates/a/src/new.rs", "crates/a/src/old.rs", Some((0, 0))),
        ]
    );
    assert!(numstat("3\tcrates/a/src/lib.rs\0").is_err());
    assert!(numstat("0\t0\t\0crates/a/src/old.rs\0").is_err());
}

#[test]
fn a_run_measures_a_pull_request_from_its_test_merge_and_a_push_from_before_it() {
    let of = |event, before, base| Against::of(event, before, base).ok();
    assert_eq!(
        of(Some("pull_request"), None, Some("fvoci/t1")),
        Some(Against::TestMerge)
    );
    assert_eq!(
        of(Some("push"), Some(" 1a2b "), None),
        Some(Against::Commit("1a2b".to_owned()))
    );
    for before in [
        None,
        Some(""),
        Some("0000000000000000000000000000000000000000"),
    ] {
        assert_eq!(of(Some("push"), before, None), None, "{before:?}");
    }
    assert_eq!(of(Some("workflow_dispatch"), None, None), None);
    assert_eq!(
        of(None, None, Some(" fvoci/t1 ")),
        Some(Against::MergeBase("origin/fvoci/t1".to_owned()))
    );
    assert_eq!(
        of(Some(""), None, None),
        Some(Against::MergeBase(MASTER.to_owned()))
    );
}

/// Runs git in the scratch repository `root`, as someone of its own, and returns what
/// it wrote.
fn git_in(root: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=xtask",
            "-c",
            "user.email=xtask@example.invalid",
        ])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(arguments)
        .current_dir(root)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("UTF-8")
}

fn lines(count: usize) -> String {
    "// a line\n".repeat(count)
}

/// A test of `count` lines.
fn long_test(count: usize) -> String {
    format!("fn long() {{\n{}}}\n", lines(count - 2))
}

/// A repository of its own: a base, a change that grows one short file past its
/// limit, a long one written with a NUL (which git reads as binary) and a long test,
/// and moves another file, a base that moved on, and GitHub's test merge of the change
/// into it.
fn repository() -> PathBuf {
    let root = scratch("lengths-ratchet");
    std::fs::create_dir_all(&root).expect("the scratch is made");
    git_in(&root, &["init", "--quiet"]);
    assert!(
        root.join(".git").is_dir(),
        "the scratch is a repository of its own"
    );
    write(&root, "crates/a/src/short.rs", &lines(400));
    write(&root, "crates/a/src/raw.rs", &lines(600));
    write(&root, "crates/a/src/moved.rs", &lines(700));
    write(&root, "crates/a/tests/it.rs", &long_test(150));
    write(&root, "xtask/src/main.rs", "fn main() {}\n");
    git_in(&root, &["add", "--all"]);
    git_in(&root, &["commit", "--quiet", "-m", "base"]);
    git_in(&root, &["switch", "--quiet", "-c", "change"]);
    write(&root, "crates/a/src/short.rs", &lines(501));
    write(&root, "crates/a/tests/it.rs", &long_test(151));
    write(
        &root,
        "crates/a/src/raw.rs",
        &format!("const RAW: &str = \"\0\";\n{}", lines(600)),
    );
    git_in(
        &root,
        &["mv", "crates/a/src/moved.rs", "crates/a/src/renamed.rs"],
    );
    git_in(&root, &["commit", "--quiet", "--all", "-m", "change"]);
    git_in(&root, &["switch", "--quiet", "main"]);
    write(&root, "crates/a/src/other.rs", &lines(900));
    git_in(&root, &["add", "--all"]);
    git_in(&root, &["commit", "--quiet", "-m", "the base moves on"]);
    git_in(&root, &["switch", "--quiet", "--detach"]);
    git_in(
        &root,
        &["merge", "--quiet", "--no-ff", "--no-edit", "change"],
    );
    root
}

#[test]
fn a_test_merge_is_measured_from_its_base_as_it_moved() {
    let root = repository();
    let base = git_in(&root, &["rev-parse", "--short=12", "main"]);
    let before = super::before(&root, &Against::TestMerge).expect("git reads");
    assert_eq!(before.commit, base.trim());
    let measured = file_lengths(&root).expect("the files read");
    assert_eq!(
        grown(&measured, &before),
        ["crates/a/src/raw.rs", "crates/a/src/short.rs"],
        "a file moved is the file it was; one the base gained is not the change's"
    );
    let functions = functions::grown(&root, &before).expect("the functions read");
    assert_eq!(functions.len(), 1, "{functions:?}");
    assert!(functions[0].contains("151 lines, 150 at"), "{functions:?}");
    let pushed = super::before(&root, &Against::Commit(base.trim().to_owned())).expect("git reads");
    assert_eq!(
        grown(&measured, &pushed),
        grown(&measured, &before),
        "a push from before it"
    );
    let missing = Against::Commit("1111111111111111111111111111111111111111".to_owned());
    let refused = super::before(&root, &missing).expect_err("no such commit");
    assert!(
        format!("{refused:#}").contains("fetch its history"),
        "{refused:#}"
    );

    let shallow = scratch("lengths-ratchet-shallow");
    let url = format!("file://{}", root.display());
    git_in(
        root.parent().expect("a parent"),
        &[
            "clone",
            "--quiet",
            "--depth",
            "1",
            &url,
            &shallow.to_string_lossy(),
        ],
    );
    let refused = super::before(&shallow, &Against::TestMerge).expect_err("no parents");
    assert!(
        format!("{refused:#}").contains("fetch-depth: 2"),
        "{refused:#}"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&shallow);
}
