//! Automated official `litmus 0.18` WebDAV compliance suite (`basic copymove props locks http`)
//! executed against both `/dav/personal/` and `/dav/w/{workspaceId}/`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;
use tokio::process::Command;

use crate::common::{Setup, TEST_WORKSPACE_ID};
use crate::dav_client::issue_dav_token;

#[path = "api/common.rs"]
mod common;

#[path = "api/dav_client.rs"]
mod dav_client;

const LITMUS_SUITES: &str = "basic copymove props locks http";
const EXPECTED_LITMUS_TESTS: usize = 106;
const LITMUS_TIMEOUT: Duration = Duration::from_secs(180);

fn litmus_script_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docker/litmus/run-litmus.sh")
}

fn parse_suite_passed(
    summary: &str,
    suite: &str,
    url: &str,
    stdout: &str,
) -> Result<usize, String> {
    let Some((_, after_of)) = summary.split_once("of ") else {
        return Err(format!(
            "unexpected summary for `{suite}` on {url}: {summary}\n--- stdout ---\n{stdout}"
        ));
    };
    let run: usize = after_of
        .split_whitespace()
        .next()
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| {
            format!("missing run count for `{suite}` on {url}: {summary}\n--- stdout ---\n{stdout}")
        })?;
    let Some((_, after_run)) = after_of.split_once("tests run:") else {
        return Err(format!(
            "missing passed count for `{suite}` on {url}: {summary}\n--- stdout ---\n{stdout}"
        ));
    };
    let passed: usize = after_run
        .split_whitespace()
        .next()
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| {
            format!(
                "invalid passed count for `{suite}` on {url}: {summary}\n--- stdout ---\n{stdout}"
            )
        })?;
    if run == 0 || passed != run || !summary.contains(", 0 failed.") {
        return Err(format!(
            "suite `{suite}` failed on {url} ({passed}/{run}): {summary}\n--- stdout ---\n{stdout}"
        ));
    }
    Ok(passed)
}

async fn run_litmus_against(script: &Path, url: &str, token: &str) -> Result<usize, String> {
    let mut cmd = Command::new("bash");
    cmd.arg(script)
        .arg(url)
        .arg("davuser")
        .arg(token)
        .env("TESTS", LITMUS_SUITES)
        .kill_on_drop(true);
    let output = tokio::time::timeout(LITMUS_TIMEOUT, cmd.output())
        .await
        .map_err(|_| {
            format!(
                "litmus 0.18 timed out after {}s for {url}",
                LITMUS_TIMEOUT.as_secs()
            )
        })?
        .map_err(|err| format!("failed to spawn {}: {err}", script.display()))?;

    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!(
            "litmus 0.18 failed for {url} (status: {:?})\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}",
            output.status
        ));
    }
    let mut total_passed = 0;
    for suite in LITMUS_SUITES.split_whitespace() {
        let prefix = format!("<- summary for `{suite}':");
        let summary = stdout
            .lines()
            .find(|line| line.starts_with(&prefix))
            .ok_or_else(|| {
                format!("missing summary for suite `{suite}` on {url}\n--- stdout ---\n{stdout}")
            })?;
        total_passed += parse_suite_passed(summary, suite, url, &stdout)?;
    }
    let fail_lines: Vec<&str> = stdout
        .lines()
        .filter(|line| line.contains("FAIL"))
        .collect();
    if !fail_lines.is_empty() {
        return Err(format!(
            "litmus 0.18 reported FAIL lines for {url} ({fail_lines:?})\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}"
        ));
    }
    if total_passed != EXPECTED_LITMUS_TESTS {
        return Err(format!(
            "expected {EXPECTED_LITMUS_TESTS} litmus 0.18 tests passed on {url}, got {total_passed}\n--- stdout ---\n{stdout}"
        ));
    }
    Ok(total_passed)
}

#[tokio::test]
async fn webdav_passes_official_litmus_0_18_suite() {
    let script = litmus_script_path();
    assert!(
        script.is_file(),
        "missing litmus runner script at {}",
        script.display()
    );

    let ts = Setup::native().start().await.init_basic().await;
    let personal_tok = issue_dav_token(
        &ts.client,
        json!({
            "name": "litmus 0.18 personal",
            "scopes": ["dav"],
            "access": "read_write",
        }),
    )
    .await;
    let workspace_tok = issue_dav_token(
        &ts.client,
        json!({
            "name": "litmus 0.18 workspace",
            "scopes": ["dav"],
            "access": "read_write",
            "workspaceId": TEST_WORKSPACE_ID,
        }),
    )
    .await;
    assert!(
        personal_tok.token.starts_with("fvoci_dav_")
            && workspace_tok.token.starts_with("fvoci_dav_"),
        "expected fvoci_dav_ token prefix"
    );

    let personal_url = format!("{}/dav/personal/", ts.base_url);
    let workspace_url = format!("{}/dav/w/{TEST_WORKSPACE_ID}/", ts.base_url);

    let personal_result = run_litmus_against(&script, &personal_url, &personal_tok.token).await;
    let workspace_result = run_litmus_against(&script, &workspace_url, &workspace_tok.token).await;
    ts.teardown().await;

    let personal_passed =
        personal_result.unwrap_or_else(|err| panic!("personal litmus failed: {err}"));
    let workspace_passed =
        workspace_result.unwrap_or_else(|err| panic!("workspace litmus failed: {err}"));
    assert_eq!(
        personal_passed, EXPECTED_LITMUS_TESTS,
        "personal litmus passed count"
    );
    assert_eq!(
        workspace_passed, EXPECTED_LITMUS_TESTS,
        "workspace litmus passed count"
    );
}
