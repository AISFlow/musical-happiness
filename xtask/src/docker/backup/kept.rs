//! Pre-backup data seeding and post-restore state, file, and row-count verification.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context as _, Result, ensure};
use serde_json::json;

use super::super::Trial;
use super::super::scenario::{self, Client};
use super::integrity;

/// What the tables hold, table by table, as PostgreSQL's superuser counts; excluding
/// `operator_audit_log` (which gains the fail-closed admin-socket entry written by
/// `restore.sh` and is verified separately by [`integrity`]).
const COUNT_ROWS: &str = "SELECT table_name || '=' || (xpath('/row/c/text()', \
     query_to_xml(format('SELECT count(*) AS c FROM public.%I', table_name), false, true, '')))[1]::text \
     FROM information_schema.tables WHERE table_schema = 'public' AND table_type = 'BASE TABLE' \
     AND table_name NOT IN ('operator_audit_log') ORDER BY table_name";

/// Every file of the files' volume with its SHA-256, as fvoci's image lists them; the
/// readiness check's file and files being written are not the installation's.
const LIST_FILES: &str = "cd /data/files && find . -type f -not -path './.tmp/*' \
     -not -name .fvoci-ready -exec sha256sum {} + | sort -k 2";

/// The tables that [`Kept`] writes a row in beside the users and the blocks: the card's
/// activity, its reaction, the board's star, and the three exact-parity PIPA ledgers.
pub(super) const KEPT_TABLES: [&str; 6] = [
    "card_events",
    "reactions",
    "favorites",
    "admin_privilege_log",
    "privacy_destruction_log",
    "user_consent_log",
];

/// The emoji of the reaction [`Kept`] puts on its card.
const REACTION: &str = "\u{1f44d}";

/// [`REACTION`] in a path, its bytes encoded.
const REACTION_IN_PATH: &str = "%F0%9F%91%8D";

/// What a person keeps in the installation before the backup: an account, a card whose
/// body and `.docx` attachment the search finds, a plain file, and rows across all four
/// PIPA registers.
pub(super) struct Kept {
    password: String,
    workspace: String,
    /// The board, whose folder of the storage holds the files.
    pub(super) board: String,
    card: String,
    /// The path the plain-text file is read back from.
    file_path: String,
    contents: String,
    /// Stored identifier (`files.name`) of the extractable `.docx` attachment.
    docx_file: String,
    /// Extracted `files.search_text` snapshot recorded before `backup.sh`.
    docx_search_text: String,
}

/// Uploads `bytes` under `filename` to `board` and returns the server's `fileId`.
fn upload_board_file(
    client: &Client<'_>,
    w: &str,
    board: &str,
    directory: &Path,
    filename: &str,
    bytes: &[u8],
) -> Result<String> {
    let upload = directory.join(filename);
    super::super::write_private_bytes(&upload, bytes)?;
    let answer = client.upload(&format!("{w}/containers/{board}/files"), &upload);
    let _ = std::fs::remove_file(&upload);
    let answer = answer?;
    ensure!(
        answer.status == 201,
        "the upload of {filename} answered {}: {}",
        answer.status,
        answer.body
    );
    let uploaded: serde_json::Value =
        serde_json::from_str(&answer.body).context("the upload's answer")?;
    scenario::text(&uploaded, "fileId")
}

impl Kept {
    pub(super) fn write(trial: &Trial, directory: &Path) -> Result<Self> {
        let client = Client::new(&trial.base, directory)?;
        let password = super::super::hex(&super::super::random::<16>()?);
        client.expect(
            "POST",
            "/api/v1/register",
            Some(&json!({
                "username": "keeper",
                "email": "keeper@example.com",
                "password": password,
                "organizationName": "Kept",
            })),
        )?;
        client.expect(
            "POST",
            "/api/v1/login",
            Some(&json!({"email": "keeper@example.com", "password": password})),
        )?;
        let workspaces = client.expect("GET", "/api/v1/users/me/workspaces", None)?;
        let workspace = scenario::text(
            workspaces
                .get(0)
                .context("the new account has no workspace")?,
            "id",
        )?;
        let w = format!("/api/v1/w/{workspace}");
        let board = client.expect(
            "POST",
            &format!("{w}/boards"),
            Some(&json!({"visibility": "open", "title": "Kept"})),
        )?;
        let board = scenario::text(&board, "id")?;
        // Plain UTF-8 text so it can be downloaded and compared byte for byte.
        let contents = super::super::hex(&super::super::random::<1024>()?);
        let file = upload_board_file(
            &client,
            &w,
            &board,
            directory,
            "kept.txt",
            contents.as_bytes(),
        )?;
        // Minimal valid .docx so `files.search_text` and post-restore attachment search are exercised.
        let docx_bytes = integrity::build_minimal_docx(integrity::ATTACHMENT_TEXT);
        let docx_file =
            upload_board_file(&client, &w, &board, directory, "kept.docx", &docx_bytes)?;
        let docx_search_text = integrity::file_search_text(trial, &board, &docx_file)?;
        ensure!(
            docx_search_text.contains(integrity::ATTACHMENT_KOREAN)
                && docx_search_text.contains(integrity::ATTACHMENT_TOKEN),
            "files.search_text for kept.docx did not contain expected Korean/ASCII tokens: {docx_search_text:?}"
        );
        let card = scenario::write_card_with_file(&client, &w, &board, &docx_file)?;
        client.expect(
            "PUT",
            &format!("{w}/containers/{board}/blocks/{card}/reactions/{REACTION_IN_PATH}"),
            None,
        )?;
        client.expect("PUT", &format!("{w}/favorites/{board}"), None)?;
        integrity::seed_pipa_registers(trial, directory, &client)?;
        Ok(Self {
            password,
            file_path: format!("{w}/containers/{board}/files/{file}"),
            workspace: w,
            board,
            card,
            contents,
            docx_file,
            docx_search_text,
        })
    }

    /// Signs in anew and verifies the plain file, `files.search_text`, reaction, star,
    /// card body search, and the `.docx` attachment search after the restore.
    pub(super) fn check(&self, trial: &Trial, directory: &Path) -> Result<()> {
        let client = Client::new(&trial.base, directory)?;
        client.expect(
            "POST",
            "/api/v1/login",
            Some(&json!({"email": "keeper@example.com", "password": self.password})),
        )?;
        let file = client.send("GET", &self.file_path, None)?;
        ensure!(
            file.status == 200 && file.body == self.contents,
            "the file is not read back as it was written ({})",
            file.status
        );
        let restored_search_text =
            integrity::file_search_text(trial, &self.board, &self.docx_file)?;
        ensure!(
            restored_search_text == self.docx_search_text,
            "files.search_text for kept.docx differed after restore:\nbefore {:?}\nafter  {:?}",
            self.docx_search_text,
            restored_search_text
        );
        let card = client.expect(
            "GET",
            &format!("{}/cards/{}", self.workspace, self.card),
            None,
        )?;
        ensure!(
            card["reactions"].to_string().contains(REACTION),
            "the card's reaction is gone: {}",
            card["reactions"]
        );
        let favorites = client.expect("GET", &format!("{}/favorites", self.workspace), None)?;
        ensure!(
            favorites.to_string().contains(&self.board),
            "the board's star is gone: {favorites}"
        );
        scenario::find_card(&client, &self.workspace, &self.card)?;
        scenario::find_card_for(
            &client,
            &self.workspace,
            &self.card,
            integrity::ATTACHMENT_QUERY,
        )
    }
}

/// The rows of `table` in what [`counted_rows`] wrote, if it counted it.
pub(super) fn rows_in(rows: &str, table: &str) -> Option<u64> {
    rows.split(' ')
        .find_map(|counted| counted.strip_prefix(table)?.strip_prefix('='))
        .and_then(|count| count.parse().ok())
}

/// The rows of every table, by table.
pub(super) fn counted_rows(trial: &Trial) -> Result<String> {
    let answer = trial.compose(&[
        "exec",
        "-T",
        "postgres",
        "psql",
        "--username=postgres",
        "--dbname=fvoci",
        "--no-align",
        "--tuples-only",
        "--command",
        COUNT_ROWS,
    ])?;
    ensure!(answer.succeeded, "psql failed: {}", answer.error);
    let counts: BTreeMap<&str, &str> = answer
        .output
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    ensure!(
        counts.contains_key("users"),
        "no table users: {}",
        answer.output
    );
    Ok(counts
        .iter()
        .map(|(table, count)| format!("{table}={count}"))
        .collect::<Vec<_>>()
        .join(" "))
}

/// The files of the volume with their SHA-256, one a line.
pub(super) fn listed_files(trial: &Trial) -> Result<String> {
    let answer = trial.compose(&["exec", "-T", "fvoci", "sh", "-c", LIST_FILES])?;
    ensure!(
        answer.succeeded,
        "listing the files failed: {}",
        answer.error
    );
    Ok(answer.output)
}

#[cfg(test)]
mod tests {
    use super::rows_in;

    #[test]
    fn rows_are_read_by_table_name_alone() {
        let rows = "card_events=2 favorites=1 reactions=0 users=1";
        assert_eq!(rows_in(rows, "card_events"), Some(2));
        assert_eq!(rows_in(rows, "reactions"), Some(0));
        assert_eq!(rows_in(rows, "events"), None);
        assert_eq!(rows_in(rows, "card"), None);
    }
}
