//! What git holds besides the checkout: merges, the index, and patches that quote the
//! lines git writes. Each test makes a repository of its own in a temporary directory,
//! with git's configuration of the machine and the user left out.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::{joined, synthetic};
use crate::guard::{Place, assert_places};
use crate::secrets::rules::{NAMED_SECRET, WEBHOOK_SECRET};
use crate::secrets::{scan_history, scan_workspace};

/// A repository made for one test, removed when the test ends.
struct Repo {
    root: PathBuf,
}

impl Repo {
    fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "fvoci-xtask-secrets-{label}-{}",
            std::process::id()
        ));
        if root.exists() {
            std::fs::remove_dir_all(&root).expect("an old repository is removed");
        }
        std::fs::create_dir_all(&root).expect("the repository's directory is made");
        let repo = Self { root };
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    fn root(&self) -> &Path {
        &self.root
    }

    /// Runs git in the repository, with none of the machine's or the user's settings.
    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&self.root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_WORK_TREE")
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("git writes UTF-8 here")
            .trim()
            .to_owned()
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.root.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("the file's directory is made");
        }
        std::fs::write(path, text).expect("the file is written");
    }

    /// Commits every change, and returns the commit's hash.
    fn commit(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.root) {
            eprintln!("leaving {}: {error}", self.root.display());
        }
    }
}

fn shown(found: &[Place]) -> Vec<String> {
    found.iter().map(ToString::to_string).collect()
}

/// A token the server issues, made from parts.
fn issued(seed: u64) -> String {
    format!("{}{}", joined(&["fvoci", "_pat_"]), synthetic(40, seed))
}

#[test]
fn what_a_merge_adds_is_read_though_a_later_commit_takes_it_out() {
    let repo = Repo::new("merge");
    repo.write("notes.txt", "base\n");
    let base = repo.commit("base");
    repo.git(&["switch", "-q", "-c", "side"]);
    repo.write("side.txt", "side\n");
    repo.commit("side");
    repo.git(&["switch", "-q", "main"]);
    repo.write("main.txt", "main\n");
    repo.commit("main");
    repo.git(&["merge", "-q", "--no-ff", "--no-commit", "side"]);
    repo.write("notes.txt", &format!("base\nsent = \"{}\"\n", issued(61)));
    repo.commit("Merge side");
    repo.write("notes.txt", "base\n");
    repo.commit("take it out");
    let (commits, found) = scan_history(repo.root(), &base).expect("the history is read");
    let shown = shown(&found);
    assert_eq!(commits, 4, "{shown:#?}");
    assert!(
        shown
            .iter()
            .any(|place| place.contains(" notes.txt:2: ") && place.contains("fvoci_pat_")),
        "{shown:#?}"
    );
}

#[test]
fn what_is_staged_is_read_though_the_checkout_differs() {
    let repo = Repo::new("staged");
    repo.write("config.toml", "embed_api_key = \"\"\n");
    repo.commit("clean");
    repo.write(
        "config.toml",
        &format!("embed_api_key = \"{}\"\n", synthetic(40, 62)),
    );
    repo.git(&["add", "config.toml"]);
    repo.write("config.toml", "embed_api_key = \"\"\n");
    let (_, found) = scan_workspace(repo.root()).expect("the workspace is read");
    assert_places(&shown(&found), &[("config.toml (staged):1", NAMED_SECRET)]);
}

#[test]
fn a_diff_header_quoted_in_a_message_or_an_added_line_hides_nothing() {
    let repo = Repo::new("headers");
    repo.write("README.md", "# Notes\n");
    let base = repo.commit("base");
    let header = "diff --git a/x b/x";
    repo.write(
        "README.md",
        &format!("# Notes\nCompare `{header}`, then send {}\n", issued(63)),
    );
    let commit = repo.commit(&format!(
        "Explain what {header} prints\n\nIt sent {}\n",
        issued(64)
    ));
    let (_, found) = scan_history(repo.root(), &base).expect("the history is read");
    let shown = shown(&found);
    let short = &commit[..12];
    assert!(
        shown
            .iter()
            .any(|place| place.starts_with(&format!("commit {short}:"))
                && place.contains("fvoci_pat_")),
        "the message: {shown:#?}"
    );
    assert!(
        shown
            .iter()
            .any(|place| place.contains(" README.md:2: ") && place.contains("fvoci_pat_")),
        "the added line: {shown:#?}"
    );
}

#[test]
fn a_second_secret_in_a_file_with_a_fixture_is_refused() {
    let file = "crates/server/src/webhook.rs";
    let other = format!("{}{}", joined(&["wh", "sec_"]), synthetic(32, 65));
    let text = format!(
        "#[cfg(test)]\nmod tests {{\n    const OTHER: &str = \"{other}\";\n}}\n\n\
         const AFTER: &str = \"{other}\";\n"
    );
    assert_places(
        &super::scan(file, &text),
        &[
            (&format!("{file}:3"), WEBHOOK_SECRET),
            (&format!("{file}:6"), WEBHOOK_SECRET),
        ],
    );
}

#[test]
fn a_placeholder_word_inside_a_value_does_not_hide_it() {
    let body = format!("{}test{}", synthetic(16, 66), synthetic(20, 67));
    let planted = format!("{}{body}", joined(&["fvoci", "_pat_"]));
    let staging = format!("{}test{}", synthetic(12, 68), synthetic(12, 69));
    let text = format!("const SENT: &str = \"{planted}\";\napi_token = \"{staging}\"\n");
    assert_places(
        &super::scan("deploy/app.toml", &text),
        &[
            ("deploy/app.toml:1", "personal API token"),
            ("deploy/app.toml:2", NAMED_SECRET),
        ],
    );
}

#[test]
fn a_short_strong_value_of_a_configured_name_is_refused_but_a_reference_passes() {
    let short = format!("{}&7{}!", synthetic(6, 70), synthetic(5, 71));
    let text =
        format!("smtp_password = \"{short}\"\nsmtp_password = \"${{FVOCI_SMTP_PASSWORD}}\"\n");
    assert_places(
        &super::scan("deploy/mail.toml", &text),
        &[("deploy/mail.toml:1", NAMED_SECRET)],
    );
}

#[test]
fn the_commits_a_change_adds_are_read_with_their_messages_and_files() {
    let repo = Repo::new("commits");
    repo.write("src/a.rs", &"let a = 1;\n".repeat(10));
    let base = repo.commit("base");
    repo.write(".env", "");
    repo.write("dir \"q\"\t/.env", "PORT=8000\n");
    repo.write(
        "src/a.rs",
        &format!(
            "{}let a = 1;\nlet sent = \"{}\";\n",
            "let a = 1;\n".repeat(10),
            issued(72)
        ),
    );
    let first = repo.commit(&format!("feat: add the lane\n\nIts key: {}\n", issued(73)));
    repo.write("src/a.rs", &"let a = 1;\n".repeat(10));
    repo.commit("fix: take the key out");
    let (commits, found) = scan_history(repo.root(), &base).expect("the history is read");
    assert_eq!(commits, 2);
    let short = &first[..12];
    assert_places(
        &shown(&found),
        &[
            (&format!("commit {short}:3"), "fvoci_pat_"),
            (&format!("commit {short} .env"), "committed .env file"),
            (
                &format!("commit {short} dir \"q\"\t/.env"),
                "committed .env file",
            ),
            (&format!("commit {short} src/a.rs:12"), "fvoci_pat_"),
        ],
    );
}

#[test]
fn text_in_utf16_is_read_in_the_checkout_and_in_the_commits() {
    let repo = Repo::new("utf16");
    let base = repo.commit("base");
    let text = format!("embed_api_key = \"{}\"\n", synthetic(40, 74));
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(repo.root().join("export.ini"), bytes).expect("the file is written");
    let commit = repo.commit("export");
    let (_, files) = scan_workspace(repo.root()).expect("the workspace is read");
    assert_places(&shown(&files), &[("export.ini:1", NAMED_SECRET)]);
    let (_, commits) = scan_history(repo.root(), &base).expect("the history is read");
    let short = &commit[..12];
    assert_places(
        &shown(&commits),
        &[(&format!("commit {short} export.ini:1"), NAMED_SECRET)],
    );
}

#[test]
fn the_configuration_of_gitleaks_is_read_as_any_file_is() {
    let repo = Repo::new("gitleaks");
    let base = repo.commit("base");
    let host = joined(&["node.synthetic-tailnet", ".ts", ".net"]);
    repo.write(".gitleaks.toml", &format!("# The lane at {host}\n"));
    let commit = repo.commit("gitleaks");
    let (_, files) = scan_workspace(repo.root()).expect("the workspace is read");
    assert_places(&shown(&files), &[(".gitleaks.toml:1", "private host name")]);
    let (_, commits) = scan_history(repo.root(), &base).expect("the history is read");
    let short = &commit[..12];
    assert_places(
        &shown(&commits),
        &[(
            &format!("commit {short} .gitleaks.toml:1"),
            "private host name",
        )],
    );
}

#[test]
fn a_text_larger_than_the_guard_reads_fails_the_check() {
    let repo = Repo::new("large");
    repo.write("big.txt", &"text\n".repeat(2048));
    repo.commit("big");
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(repo.root().join("big.txt"))
        .expect("the file opens");
    file.set_len(crate::secrets::MAX_TEXT_BYTES + 1)
        .expect("the file grows");
    let error = scan_workspace(repo.root()).expect_err("too large to read");
    assert!(
        format!("{error:#}").contains("larger than the guard reads"),
        "{error:#}"
    );
}
