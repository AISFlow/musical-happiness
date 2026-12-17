//! `cargo xtask docker`: builds the server's image of `docker/`, and once more from a
//! source older than the build cache, which must still be what is built. Then it starts
//! it with `docker/compose.yaml` as an installation would, and tries them from
//! outside: ping names the commit, sign up, a board, a card, words in its body, and a
//! search that finds them; a reset link mailed by each provider's settings to a fake
//! provider, and no start with `email_verification` and no mail. Then it looks at what
//! the installation must not do (secrets in the images, a database role past the wall,
//! ports open to the host, processes as root), reads the profile `tunnel` without
//! starting it, backs up, restores into new volumes and updates with the scripts of
//! `docker/`, and takes everything down with its volumes, whatever happened. Between
//! them a real provider, Keycloak 26 behind TLS of the trial's own authority, signs in
//! an organization's people, closes it to passwords and takes its provider to another
//! realm (`oidc`).
//! `--push-plan` prints how the images go to GHCR.
//!
//! It needs `docker` with compose 2.24 or newer, `curl`, `git` and `tar`. The images are built
//! natively, for the processor of the machine; the other one is built on a machine of
//! that kind. The images stay, to be pushed (`--push-plan`); `docker image rm` removes
//! them.

mod backup;
mod checks;
mod freshness;
mod images;
mod lifecycle;
mod mail;
mod oidc;
mod pasted;
mod scenario;
mod secrets;
mod tunnel;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context as _, Result, bail};

use crate::steps::{self, capture, say};
use crate::times::hexadecimal as hex;

pub(crate) use images::print_push_plan;
use lifecycle::{
    Teardown, clean_leftovers, curl, free_port, fvoci_started, script_output, take_down,
};
use secrets::{
    Secrets, base64, no_secret_in, no_values_in, random, secrets_file, write_private,
    write_private_bytes,
};

/// The prefix of the compose project of a trial; the rest names the checkout, so that
/// the trials of two worktrees do not take each other down, and a killed run's is found
/// and taken down by the next one in the same worktree.
const PROJECT_PREFIX: &str = "fvoci-smoke";

/// How long the services may take to become healthy, in seconds: PostgreSQL's first start
/// makes its cluster, and the migration then makes the schema.
const WAIT_SECONDS: &str = "300";

/// How long `docker compose down` gives each container to stop, in seconds: the server
/// finishes its requests and lets go of its lock.
const STOP_SECONDS: &str = "40";

/// The oldest compose this was tried with features of (secrets from the environment,
/// optional dependencies, `ps --format json` a line per container, `--wait-timeout`).
const OLDEST_COMPOSE: (u32, u32) = (2, 24);

/// Variables of the environment that would win over the trial's file or choose other
/// files and services: they are not passed on to compose.
const COMPOSE_VARIABLES: [&str; 4] = [
    "COMPOSE_PROFILES",
    "COMPOSE_FILE",
    "COMPOSE_PROJECT_NAME",
    "COMPOSE_ENV_FILES",
];

/// The installation under trial: where it answers and what it was given.
pub(crate) struct Trial {
    root: PathBuf,
    project: String,
    env_file: PathBuf,
    /// The names the trial's file sets, which the caller's environment must not override.
    env_names: Vec<String>,
    /// The address of fvoci on the host.
    pub(crate) base: String,
    /// The secrets the installation was given, to be found nowhere they must not be.
    pub(crate) secrets: Vec<String>,
    /// The password of the role fvoci, one of them.
    role_password: String,
    pub(crate) images: images::Names,
    /// The mail providers' keys the trial hands fvoci.
    mail: mail::Keys,
    /// What the realms of the trial's Keycloak are given: client secrets and passwords.
    oidc: oidc::Credentials,
}

impl std::fmt::Debug for Trial {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Trial")
            .field("project", &self.project)
            .field("base", &self.base)
            .field("secrets", &format_args!("<{} hidden>", self.secrets.len()))
            .finish_non_exhaustive()
    }
}

/// Builds, starts, tries and takes down the installation.
///
/// # Errors
///
/// Fails if a step fails; the installation is taken down all the same.
pub(crate) fn run(root: &Path) -> Result<()> {
    let started = Instant::now();
    check_compose()?;
    let directory = root.join("target/docker-smoke");
    // Remove secrets and backups left behind by an earlier killed run right away, before
    // building images or starting a new trial.
    clean_leftovers(&directory)?;
    let names = images::Names::of_checkout(root)?;
    images::build(root, &names)?;
    freshness::probe(root)?;
    let built = started.elapsed();

    fs::create_dir_all(&directory).with_context(|| format!("creating {}", directory.display()))?;
    let port = free_port()?;
    let secrets = Secrets::new()?;
    let mail_keys = mail::Keys::new(root)?;
    let oidc_credentials = oidc::Credentials::new()?;
    let mut env_text = secrets.env_file(&names, port);
    env_text.push_str(&mail_keys.env_lines());
    let env_file = directory.join("smoke.env");
    let trial = Trial {
        root: root.to_owned(),
        project: format!("{PROJECT_PREFIX}-{}", checkout_key(root)),
        env_names: env_text
            .lines()
            .filter_map(|line| line.split_once('=').map(|(name, _)| name.to_owned()))
            .collect(),
        env_file,
        base: format!("http://localhost:{port}"),
        secrets: secrets
            .values()
            .into_iter()
            .chain(mail_keys.secrets())
            .chain(oidc_credentials.secrets())
            .collect(),
        role_password: secrets.database,
        images: names,
        mail: mail_keys,
        oidc: oidc_credentials,
    };
    let teardown = Teardown {
        trial: &trial,
        directory: directory.clone(),
        done: false,
    };
    write_private(&trial.env_file, &env_text)?;
    // What a killed run left behind is this trial's too.
    take_down(&trial)?;
    let outcome = try_installation(&trial, &directory);
    match (outcome, teardown.finish()) {
        (Err(failed), Err(down)) => {
            return Err(failed.context(format!("and taking the trial down failed: {down:#}")));
        }
        (outcome, down) => outcome.and(down)?,
    }
    say(&format!(
        "\ndocker: passed in {:.0}s (of which building {:.0}s)",
        started.elapsed().as_secs_f64(),
        built.as_secs_f64()
    ));
    Ok(())
}

/// Fails, saying why, if `docker compose` is older than [`OLDEST_COMPOSE`].
fn check_compose() -> Result<()> {
    let version = capture("docker", &["compose", "version", "--short"])?;
    if !version.succeeded {
        bail!("docker compose is needed: {}", version.error);
    }
    let parsed: Vec<u32> = version
        .output
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .take(2)
        .map_while(|part| part.parse().ok())
        .collect();
    match parsed[..] {
        [major, minor] if (major, minor) >= OLDEST_COMPOSE => Ok(()),
        _ => bail!(
            "docker compose {} is older than {}.{}, the oldest this trial was made for",
            version.output,
            OLDEST_COMPOSE.0,
            OLDEST_COMPOSE.1
        ),
    }
}

/// A short, stable name of the checkout at `root`: FNV-1a of its path.
fn checkout_key(root: &Path) -> String {
    let hash = root
        .to_string_lossy()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{:08x}", hash >> 32)
}

/// Starts the installation and puts it through the scenario and the checks.
fn try_installation(trial: &Trial, directory: &Path) -> Result<()> {
    say("\n==> starting the installation");
    let up = trial.compose(&[
        "up",
        "--detach",
        "--no-build",
        "--wait",
        "--wait-timeout",
        WAIT_SECONDS,
    ])?;
    if !up.succeeded {
        let logs = trial.compose(&["logs", "--no-color", "--tail", "60"])?;
        bail!(
            "the installation did not become healthy: {}\n{}",
            up.error,
            logs.output
        );
    }
    let checks = steps::run_all(
        "docker",
        vec![
            steps::Step::new("sign up, board, card, body, search", || {
                scenario::run(trial, directory)
            }),
            steps::Step::new(
                "mail by each provider, and none refused at the start",
                || mail::providers(trial, directory),
            ),
            steps::Step::new(
                "single sign-on through Keycloak 26: set, PKCE, sso_required, provider move",
                || oidc::single_sign_on(trial, directory),
            ),
            steps::Step::new("the server's database role", || {
                checks::database_role(trial)
            }),
            steps::Step::new("only fvoci's port is published", || {
                checks::published_ports(trial)
            }),
            steps::Step::new("no process runs as root", || checks::processes(trial)),
            steps::Step::new("the worker of editing together starts", || {
                checks::collab_worker(trial)
            }),
            steps::Step::new("no secret in the images, containers or logs", || {
                checks::secrets(trial)
            }),
            steps::Step::new("the profile tunnel, and nothing of it without", || {
                tunnel::profile(trial)
            }),
            steps::Step::new(
                "lines pasted wrong in the .env: each script stops, hiding them",
                || pasted::refused_hidden(trial, directory),
            ),
            // Last: it takes the volumes away and makes the installation anew.
            steps::Step::new("back up, take the volumes away, restore, update", || {
                backup::round_trip(trial, directory)
            }),
        ],
    )
    .into_result();
    if checks.is_err() {
        let logs = trial.compose(&["logs", "--no-color", "--tail", "60", "fvoci"])?;
        say(&format!("\nfvoci's last lines:\n{}", logs.output));
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checkout_is_named_the_same_each_time_and_apart_from_another() {
        let here = checkout_key(Path::new("/work/one"));
        assert_eq!(here, checkout_key(Path::new("/work/one")));
        assert_ne!(here, checkout_key(Path::new("/work/two")));
        assert_eq!(here.len(), 8);
    }

    #[test]
    fn a_trial_shows_no_secret_when_debugged() {
        let trial = Trial {
            root: PathBuf::from("/work"),
            project: "fvoci-smoke-0".to_owned(),
            env_file: PathBuf::from("/work/smoke.env"),
            env_names: Vec::new(),
            base: "http://localhost:1".to_owned(),
            secrets: vec!["a-secret-value".to_owned()],
            role_password: "a-secret-value".to_owned(),
            images: images::Names::for_tests(),
            mail: mail::Keys::for_tests(),
            oidc: oidc::Credentials::for_tests(),
        };
        let shown = format!("{trial:?}");
        assert!(!shown.contains("a-secret-value"), "{shown}");
    }

    #[test]
    fn no_secret_in_catches_fragments_and_escaped_forms() {
        let secret = "AbCdEf0123456789GhIjKlMnOpQrStUvWxYz0123456=";
        let trial = Trial {
            root: PathBuf::from("/work"),
            project: "fvoci-smoke-0".to_owned(),
            env_file: PathBuf::from("/work/smoke.env"),
            env_names: Vec::new(),
            base: "http://localhost:1".to_owned(),
            secrets: vec![secret.to_owned()],
            role_password: "unused".to_owned(),
            images: images::Names::for_tests(),
            mail: mail::Keys::for_tests(),
            oidc: oidc::Credentials::for_tests(),
        };
        assert!(no_secret_in(&trial, "clean", "ordinary log output").is_ok());
        assert!(
            no_secret_in(&trial, "full", &format!("leaked {secret}")).is_err(),
            "full secret must be caught"
        );
        // Truncated/quoted fragment of the secret (e.g., compose quoting before a $ or line break).
        assert!(
            no_secret_in(&trial, "prefix", &format!("prefix '{}'", &secret[..16])).is_err(),
            "prefix fragment must be caught"
        );
        assert!(
            no_secret_in(
                &trial,
                "suffix",
                &format!("suffix \"{}\"", &secret[secret.len() - 16..])
            )
            .is_err(),
            "suffix fragment must be caught"
        );
        let multiline = "part1\npart2$tail";
        assert!(
            no_values_in(&[multiline], "json", r#"value="part1\npart2$tail""#).is_err(),
            "JSON-escaped secret must be caught"
        );
        assert!(
            no_values_in(&["abc$def12345"], "dollar", "abc$$def12345").is_err(),
            "compose-escaped $$ secret must be caught"
        );
        // Trailing quote in a secret keeps its escaped quote rather than collapsing to `\`.
        assert!(
            no_values_in(&["token\""], "escaped-quote", r#"value="token\"""#).is_err(),
            "JSON-escaped trailing quote must be caught"
        );
        assert!(
            no_values_in(&["\""], "lone-backslash", r"path\to\file").is_ok(),
            "escaped quote must not collapse to a lone backslash"
        );
    }
}
