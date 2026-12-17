//! Trial compose commands, teardown lifecycle, leftover cleanup, and local probe helpers.

use std::fs;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail, ensure};

use super::{COMPOSE_VARIABLES, STOP_SECONDS, Trial, backup, mail, oidc};
use crate::steps::{Captured, capture, say};

impl Trial {
    /// `docker compose` on the trial's project and file, with nothing of the caller's
    /// environment that would override them.
    pub(super) fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new("docker");
        command
            .args(["compose", "--project-name", &self.project, "--env-file"])
            .arg(&self.env_file)
            .arg("--file")
            .arg(self.root.join("docker/compose.yaml"))
            .args(arguments);
        self.scrub(&mut command);
        command
    }

    /// One of the scripts of `docker/` (`backup.sh`, ...) on the trial's project, files
    /// and `.env`, as an operator runs it, with nothing of the caller's environment that
    /// would override them.
    pub(super) fn script(&self, name: &str, arguments: &[&str]) -> Command {
        let mut command = Command::new(self.root.join("docker").join(name));
        command
            .args(["--project-name", &self.project, "--env-file"])
            .arg(&self.env_file)
            .arg("--file")
            .arg(self.root.join("docker/compose.yaml"))
            .args(arguments);
        self.scrub(&mut command);
        command
    }

    /// Takes out of `command`'s environment what would win over the trial's file.
    pub(super) fn scrub(&self, command: &mut Command) {
        for name in self
            .env_names
            .iter()
            .map(String::as_str)
            .chain(COMPOSE_VARIABLES)
        {
            command.env_remove(name);
        }
        // Every setting of the server and the database the compose file reads: a value
        // exported for a server run by hand would win over the trial's file.
        for (name, _) in std::env::vars_os() {
            if name
                .to_str()
                .is_some_and(|name| name.starts_with("FVOCI_") || name.starts_with("POSTGRES_"))
            {
                command.env_remove(&name);
            }
        }
    }

    /// Runs `docker compose` on the trial's project, and returns what it wrote.
    pub(crate) fn compose(&self, arguments: &[&str]) -> Result<Captured> {
        let output = self
            .command(arguments)
            .output()
            .context("starting docker compose")?;
        Ok(Captured {
            succeeded: output.status.success(),
            output: String::from_utf8_lossy(&output.stdout).trim().to_owned(),
            error: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        })
    }

    /// The label of every container, volume and network of the trial.
    fn label(&self) -> String {
        format!("label=com.docker.compose.project={}", self.project)
    }
}

/// Takes the trial down and removes its files when it is dropped, also on an early
/// return or a panic; [`Teardown::finish`] does it and says how it went.
pub(super) struct Teardown<'a> {
    pub(super) trial: &'a Trial,
    pub(super) directory: PathBuf,
    pub(super) done: bool,
}

impl Teardown<'_> {
    pub(super) fn finish(mut self) -> Result<()> {
        self.done = true;
        let down = take_down(self.trial);
        let removed = remove_files(self.trial, &self.directory);
        down.and(removed)
    }
}

impl Drop for Teardown<'_> {
    fn drop(&mut self) {
        if !self.done {
            if let Err(error) = take_down(self.trial) {
                say(&format!(
                    "the trial {} may be left up: {error:#}; the next run takes it down",
                    self.trial.project
                ));
            }
            let _ = remove_files(self.trial, &self.directory);
        }
    }
}

/// Removes leftovers of a trial (or of a previous killed run) under `directory`: its
/// secrets file, session cookies, trial backup folders, and the files of the sign-in
/// through Keycloak. Each is tried whatever the others did: all may hold secrets.
pub(super) fn clean_leftovers(directory: &Path) -> Result<()> {
    let cookies = match fs::remove_file(directory.join("cookies.txt")) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).context("removing the trial's cookies")
        }
        _ => Ok(()),
    };
    let env = match fs::remove_file(directory.join("smoke.env")) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).context("removing the file of the trial's secrets")
        }
        _ => Ok(()),
    };
    let backups = backup::folder(directory);
    let removed = match fs::remove_dir_all(&backups) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error)
            .with_context(|| format!("removing the trial's backups, {}", backups.display())),
        _ => Ok(()),
    };
    let provider = oidc::folder(directory);
    let provider = match fs::remove_dir_all(&provider) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| {
                format!(
                    "removing the files of the sign-in through Keycloak, {}",
                    provider.display()
                )
            })
        }
        _ => Ok(()),
    };
    cookies.and(env).and(removed).and(provider)
}

/// Removes the trial's files: its secrets, the session of a server that is gone, and
/// any trial backups. Each is tried whatever the others did.
fn remove_files(trial: &Trial, directory: &Path) -> Result<()> {
    let extra_env = if trial.env_file == directory.join("smoke.env") {
        Ok(())
    } else {
        match fs::remove_file(&trial.env_file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(error).context("removing the file of the trial's secrets")
            }
            _ => Ok(()),
        }
    };
    clean_leftovers(directory).and(extra_env)
}

/// Takes the installation down with its volumes and makes sure nothing of it is left.
/// The `down` runs in a process group of its own, so that a second Ctrl-C does not
/// stop it half-way.
pub(super) fn take_down(trial: &Trial) -> Result<()> {
    use std::os::unix::process::CommandExt as _;

    // It shares fvoci's network, which goes with fvoci; what is left of it is said
    // once the rest is down. Keycloak is on fvoci's network `edge`, which stays while
    // it is there: it goes first, and what is left of it is said at the end too.
    let fake_left = mail::remove_fake(trial);
    let keycloak_left = oidc::remove_keycloak(trial);
    let status = trial
        .command(&[
            "--profile",
            "s3",
            "--profile",
            "mail",
            "--profile",
            "tunnel",
            "--profile",
            "observability",
            "--profile",
            "offsite",
            "down",
            "--volumes",
            "--remove-orphans",
            "--timeout",
            STOP_SECONDS,
        ])
        .process_group(0)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .context("starting docker compose down")?;
    if !status.success() {
        bail!("docker compose down ended with {status}");
    }
    // The tags update.sh gave the images it replaced, the trial's own: each image keeps
    // its other names. Absent unless an update ran.
    if let Ok(tags) = backup::kept_tags(trial) {
        for tag in tags {
            let _ = capture("docker", &["image", "rm", &tag]);
        }
    }
    let label = trial.label();
    let listings: [&[&str]; 3] = [
        &["container", "ls", "--all"],
        &["volume", "ls"],
        &["network", "ls"],
    ];
    for listing in listings {
        let mut arguments = listing.to_vec();
        arguments.extend(["--quiet", "--filter", &label]);
        let left = capture("docker", &arguments)?;
        if !left.succeeded {
            bail!("docker {} failed: {}", listing.join(" "), left.error);
        }
        if !left.output.is_empty() {
            bail!("the trial left a {}: {}", listing[0], left.output);
        }
    }
    fake_left.and(keycloak_left)
}

/// What a script wrote, both streams, and whether it succeeded.
pub(super) fn script_output(mut command: Command, name: &str) -> Result<(bool, String)> {
    let output = command
        .output()
        .with_context(|| format!("starting {name}"))?;
    let said = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
    Ok((output.status.success(), said.into_owned()))
}

/// fvoci's container and when it started.
pub(super) fn fvoci_started(trial: &Trial) -> Result<String> {
    let container = trial.compose(&["ps", "--quiet", "fvoci"])?;
    ensure!(
        container.succeeded && !container.output.is_empty(),
        "fvoci has no container: {}",
        container.error
    );
    let started = capture(
        "docker",
        &[
            "inspect",
            "--format",
            "{{.Id}} {{.State.StartedAt}}",
            &container.output,
        ],
    )?;
    ensure!(
        started.succeeded,
        "docker inspect failed: {}",
        started.error
    );
    Ok(started.output)
}

/// Builds `curl` arguments with `--disable` first, as curl requires, so a `~/.curlrc`
/// on the machine (such as `fail`) cannot alter the trial's HTTP probes.
fn curl_args<'a>(arguments: &[&'a str]) -> Vec<&'a str> {
    let mut full = Vec::with_capacity(arguments.len() + 1);
    full.push("--disable");
    full.extend_from_slice(arguments);
    full
}

/// Runs `curl` with `--disable` as its first argument.
pub(super) fn curl(arguments: &[&str]) -> Result<Captured> {
    let full = curl_args(arguments);
    capture("curl", &full)
}

/// A port of the loopback interface that nothing listens on now.
pub(super) fn free_port() -> Result<u16> {
    let listener =
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).context("finding a free local port")?;
    Ok(listener.local_addr()?.port())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn curl_places_disable_first() {
        let args = curl_args(&["--silent", "--show-error", "http://localhost:1/ping"]);
        assert_eq!(args.first().copied(), Some("--disable"));
        assert_eq!(
            args,
            [
                "--disable",
                "--silent",
                "--show-error",
                "http://localhost:1/ping"
            ]
        );
        assert_eq!(curl_args(&[]), ["--disable"]);
    }

    #[test]
    fn clean_leftovers_removes_stale_smoke_env_cookies_backups_and_the_keycloak_files() {
        let dir =
            TempDir(std::env::temp_dir().join(format!("fvoci-xtask-clean-{}", std::process::id())));
        let stale_backup = backup::folder(&dir.0).join("old-run");
        fs::create_dir_all(&stale_backup).expect("backup dir");
        fs::write(dir.0.join("smoke.env"), "FVOCI_SECRET_KEY=stale").expect("env");
        fs::write(dir.0.join("cookies.txt"), "session=stale").expect("cookies");
        fs::write(stale_backup.join("env"), "FVOCI_SECRET_KEY=stale").expect("backup env");
        let stale_keys = oidc::folder(&dir.0).join("pki");
        fs::create_dir_all(&stale_keys).expect("keycloak dir");
        fs::write(stale_keys.join("server.key"), "stale key").expect("key");

        clean_leftovers(&dir.0).expect("clean_leftovers");
        assert!(!oidc::folder(&dir.0).exists());
        assert!(!dir.0.join("smoke.env").exists());
        assert!(!dir.0.join("cookies.txt").exists());
        assert!(!backup::folder(&dir.0).exists());
        // Calling again when absent succeeds cleanly.
        clean_leftovers(&dir.0).expect("clean_leftovers when absent");
    }
}
