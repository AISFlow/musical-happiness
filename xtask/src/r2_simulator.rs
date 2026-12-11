//! `cargo xtask r2-simulator`: the R2 conformance tests (`crates/server/tests/r2_conformance.rs`)
//! on Cloudflare's local R2, which Wrangler serves over the S3 API with the keys of
//! `tools/r2-simulator/wrangler.jsonc`. That key, `experimental_s3_credentials`, is
//! Wrangler's experimental one and may change. A simulator passing is not R2 passing: the
//! tests run on a real bucket, with its own variables, say that. No secret is used here.

use std::fs;
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};

use crate::steps;

/// The workspace of the pinned Wrangler, with the Worker that does nothing.
const DIR: &str = "tools/r2-simulator";

/// The bucket and the keys of `wrangler.jsonc`: the simulator's alone.
const BUCKET: &str = "fvoci-sim";
const KEY_ID: &str = "fvoci-sim-key";
const SECRET: &str = "fvoci-sim-secret";

/// Where the simulator serves the S3 API, under its port.
const S3_PATH: &str = "/cdn-cgi/local/r2/s3";

/// The port it listens on unless `FVOCI_R2_SIMULATOR_PORT` says another: one of the
/// ports this work was given on the shared machine, apart from the S3 store of
/// `cargo xtask test` (18333).
const DEFAULT_PORT: u16 = 26_955;

/// The tests of what the simulator does not do, which run on the real bucket alone:
/// it names a part by an opaque string where R2 names it by its MD5, completes an
/// upload in parts over an object whatever `If-None-Match` says, and answers
/// `ListMultipartUploads` with 501.
const UNSIMULATED: &[&str] = &[
    "a_completed_upload_is_known_by_the_etag_its_parts_make",
    "a_completion_over_an_object_is_refused_and_the_object_kept",
    "uploads_in_parts_left_open_are_listed_by_key_and_ended_by_the_listed_identifier",
];

/// How long the simulator may take to answer once started.
const READY_WITHIN: Duration = Duration::from_mins(2);

/// The simulator, stopped when dropped with what it started: Wrangler serves through a
/// workerd of its own, which outlives a Wrangler ended alone and holds the port.
struct Simulator(Child);

impl Drop for Simulator {
    fn drop(&mut self) {
        // Wrangler leads a process group of its own (see `run`): the group ends whole.
        #[cfg(unix)]
        {
            let group = format!("-{}", self.0.id());
            let _ = Command::new("kill")
                .args(["-TERM", "--", &group])
                .stderr(Stdio::null())
                .status();
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Installs the pinned Wrangler, starts the simulator and runs the conformance tests on it.
///
/// # Errors
///
/// Fails if the install, the simulator or a test fails.
pub(crate) fn run(root: &Path) -> Result<()> {
    steps::say("==> R2 conformance on the local R2 (a simulator passing is not R2 passing)");
    let dir = root.join(DIR);
    steps::run(&dir, "pnpm", &["install", "--frozen-lockfile"], &[])?;
    let port = match std::env::var("FVOCI_R2_SIMULATOR_PORT") {
        Ok(port) => port.parse().context("FVOCI_R2_SIMULATOR_PORT is a port")?,
        Err(_) => DEFAULT_PORT,
    };
    let state = root.join("target/r2-simulator");
    let _ = fs::remove_dir_all(&state);
    fs::create_dir_all(&state).with_context(|| format!("creating {}", state.display()))?;
    let log = fs::File::create(state.join("wrangler.log")).context("the simulator's log")?;
    let port_text = port.to_string();
    let state_text = state.to_string_lossy().into_owned();
    steps::say(&format!("    starting the simulator on 127.0.0.1:{port}"));
    let mut wrangler = Command::new(dir.join("node_modules/.bin/wrangler"));
    wrangler
        .args(["dev", "--config", "wrangler.jsonc", "--ip", "127.0.0.1"])
        .args(["--port", &port_text, "--persist-to", &state_text])
        .args(["--log-level", "warn"])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(log.try_clone().context("the simulator's log")?)
        .stderr(log);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut wrangler, 0);
    let simulator = Simulator(wrangler.spawn().context("starting wrangler dev")?);
    wait_until_answering(port)?;
    let endpoint = format!("http://127.0.0.1:{port}{S3_PATH}");
    let mut arguments = vec![
        "test",
        "--locked",
        "--workspace",
        "--test",
        "r2_conformance",
        "--",
        "--ignored",
        "--test-threads=4",
    ];
    for name in UNSIMULATED {
        arguments.extend(["--skip", name]);
    }
    let ran = steps::run(
        root,
        steps::cargo(),
        &arguments,
        &[
            ("FVOCI_R2_CONFORMANCE_ENDPOINT", &endpoint),
            ("FVOCI_R2_CONFORMANCE_BUCKET", BUCKET),
            ("FVOCI_R2_CONFORMANCE_ACCESS_KEY_ID", KEY_ID),
            ("FVOCI_R2_CONFORMANCE_SECRET_ACCESS_KEY", SECRET),
        ],
    );
    drop(simulator);
    if ran.is_err() {
        steps::say(&format!(
            "    the simulator's log: {state_text}/wrangler.log"
        ));
    }
    ran
}

/// Waits until the simulator answers a request over HTTP, whatever it answers.
fn wait_until_answering(port: u16) -> Result<()> {
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let started = Instant::now();
    while started.elapsed() < READY_WITHIN {
        if answers(address) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    bail!("the simulator did not answer on {address} within {READY_WITHIN:?}")
}

/// Whether an unsigned `GET` of the bucket gets an HTTP answer.
fn answers(address: SocketAddr) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(2)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let request =
        format!("GET {S3_PATH}/{BUCKET} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut start = [0_u8; 12];
    stream.read_exact(&mut start).is_ok() && start.starts_with(b"HTTP/1.1 ")
}
