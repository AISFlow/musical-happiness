//! Refusal checks for `restore.sh`: mismatched keys, metadata, full databases, and non-empty volumes.

use std::path::Path;

use anyhow::{Context as _, Result, ensure};

use super::super::{Trial, no_secret_in, no_values_in, script_output, secrets_file};
use super::kept::counted_rows;
use super::{folder, take_volumes_away};
use crate::steps::say;

/// What is done before one run of `restore.sh` that must be refused.
enum Before {
    /// Nothing: fvoci's container is there.
    Nothing,
    /// The `.env` given has another `FVOCI_SECRET_KEY`.
    AnotherKey,
    /// fvoci's container is removed: the database is the full one.
    RemoveFvoci,
}

/// `restore.sh` refuses an `.env` with another secret key, then an installation with a
/// container of fvoci, then, the container removed, a database that holds tables; and
/// changes nothing.
pub(super) fn refuses_a_full_installation(
    trial: &Trial,
    directory: &Path,
    backup: &Path,
    rows: &str,
) -> Result<()> {
    let backup = backup.to_string_lossy();
    let other_env = secrets_file(directory, "another-key.env")?;
    let refusals = [
        ("FVOCI_SECRET_KEY is not the backup's", Before::AnotherKey),
        ("fvoci has a container", Before::Nothing),
        ("the database holds", Before::RemoveFvoci),
    ];
    for (refusal, before) in refusals {
        let other_env_text = other_env.to_string_lossy();
        let mut arguments = vec![backup.as_ref()];
        let mut extra_key = None;
        match before {
            Before::Nothing => {}
            Before::AnotherKey => {
                let text =
                    std::fs::read_to_string(&trial.env_file).context("reading the trial's .env")?;
                let mut lines: Vec<String> = text
                    .lines()
                    .filter(|line| !line.starts_with("FVOCI_SECRET_KEY="))
                    .map(str::to_owned)
                    .collect();
                let generated = super::super::base64(&super::super::random::<32>()?);
                lines.push(format!("FVOCI_SECRET_KEY={generated}"));
                extra_key = Some(generated);
                super::super::write_private(&other_env, &lines.join("\n"))?;
                arguments.extend(["--env-file", other_env_text.as_ref()]);
            }
            Before::RemoveFvoci => {
                let removed = trial.compose(&["rm", "--stop", "--force", "fvoci"])?;
                ensure!(
                    removed.succeeded,
                    "removing fvoci failed: {}",
                    removed.error
                );
            }
        }
        let outcome = script_output(trial.script("restore.sh", &arguments), "restore.sh");
        let _ = std::fs::remove_file(&other_env);
        let (succeeded, said) = outcome?;
        no_secret_in(trial, "restore.sh", &said)?;
        if let Some(key) = extra_key.as_deref() {
            no_values_in(&[key], "restore.sh", &said)?;
        }
        ensure!(
            !succeeded && said.contains(refusal) && said.contains("Nothing was changed"),
            "restore.sh did not refuse, saying \"{refusal}\": {said}"
        );
        let rows_now = counted_rows(trial)?;
        ensure!(rows_now == rows, "restore.sh refused but the rows changed");
    }
    say("    restore.sh refuses another secret key, fvoci's container and a full database");
    Ok(())
}

/// A backup whose `.env` writes `FVOCI_SECRET_KEY` some way, given to `restore.sh`.
struct KeyCase {
    what: &'static str,
    /// The lines of the backup's `.env` in place of the trial's key's line.
    backup: String,
    /// The lines of the `.env` given in place of the trial's key's line; the trial's
    /// `.env` when `None`.
    given: Option<String>,
    /// `FVOCI_SECRET_KEY` of the environment, which wins over the `.env` given.
    shell: Option<String>,
    /// What `restore.sh` must refuse saying.
    refusal: &'static str,
}

/// `restore.sh` reads the backup's `FVOCI_SECRET_KEY` as compose reads an `.env`: a key
/// written through a variable is the same key; a `$` that compose reads as a variable
/// makes another key, though the backup's text is the value of the `.env` given; and
/// the environment's key, which compose gives fvoci over the `.env`'s, is compared with
/// the backup's own; a backup's `.env` that compose refuses is refused without a word of
/// it. Each backup is a folder of empty files and an `env`: the key is compared before
/// they are read, and the same key is refused next for fvoci's container. No case may
/// pass by not finding the key.
pub(super) fn reads_the_key_as_compose_does(trial: &Trial, directory: &Path) -> Result<()> {
    let text = std::fs::read_to_string(&trial.env_file).context("reading the trial's .env")?;
    let key = text
        .lines()
        .find_map(|line| line.strip_prefix("FVOCI_SECRET_KEY="))
        .context("the trial's .env has no FVOCI_SECRET_KEY")?;
    let other = super::super::base64(&super::super::random::<32>()?);
    let pasted = format!("S{}", super::super::hex(&super::super::random::<8>()?));
    let with = |lines: &str| -> String {
        text.lines()
            .filter(|line| !line.starts_with("FVOCI_SECRET_KEY="))
            .chain(lines.lines())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let (same, another) = (
        "fvoci has a container",
        "FVOCI_SECRET_KEY is not the backup's",
    );
    let cases = [
        KeyCase {
            what: "the backup's key through a variable",
            backup: format!("FVOCI_KEY_PART={key}\nFVOCI_SECRET_KEY=${{FVOCI_KEY_PART}}"),
            given: None,
            shell: None,
            refusal: same,
        },
        KeyCase {
            what: "a $ in the backup's key, written in quotes in the .env given",
            backup: format!("FVOCI_SECRET_KEY={key}$FVOCI_KEY_TAIL"),
            given: Some(format!("FVOCI_SECRET_KEY='{key}$FVOCI_KEY_TAIL'")),
            shell: None,
            refusal: another,
        },
        KeyCase {
            what: "another key in the environment",
            backup: format!("FVOCI_SECRET_KEY={key}"),
            given: None,
            shell: Some(other.clone()),
            refusal: another,
        },
        KeyCase {
            what: "a multiline key with an inner NAME= line against its first line",
            backup: format!("FVOCI_SECRET_KEY=\"{key}\\nINNER=1\\n{other}\""),
            given: None,
            shell: None,
            refusal: another,
        },
        KeyCase {
            what: "a key's line pasted wrong in the backup's .env",
            backup: format!("FVOCI_SECRET_KEY={key}\nMIIEvQ+{pasted}="),
            given: None,
            shell: None,
            refusal: "compose cannot read",
        },
    ];
    let given_env = secrets_file(directory, "key-given.env")?;
    for (at, case) in cases.iter().enumerate() {
        let backup = folder(directory).join(format!("key-{at}"));
        std::fs::create_dir_all(&backup).context("making a backup's folder")?;
        for empty in ["db.dump", "files.tar"] {
            std::fs::write(backup.join(empty), "").context("writing a backup's file")?;
        }
        super::super::write_private(&backup.join("env"), &with(&case.backup))?;
        let (backup_text, given_text) = (backup.to_string_lossy(), given_env.to_string_lossy());
        let mut arguments = vec![backup_text.as_ref()];
        if let Some(lines) = &case.given {
            super::super::write_private(&given_env, &with(lines))?;
            arguments.extend(["--env-file", given_text.as_ref()]);
        }
        let mut command = trial.script("restore.sh", &arguments);
        if let Some(shell) = &case.shell {
            command.env("FVOCI_SECRET_KEY", shell);
        }
        let outcome = script_output(command, "restore.sh");
        let _ = std::fs::remove_file(&given_env);
        let _ = std::fs::remove_dir_all(&backup);
        let (succeeded, said) = outcome?;
        no_secret_in(trial, "restore.sh", &said)?;
        no_values_in(&[other.as_str(), pasted.as_str()], "restore.sh", &said)?;
        ensure!(
            !succeeded
                && said.contains(case.refusal)
                && said.contains("Nothing was changed")
                && !said.contains("does not say FVOCI_SECRET_KEY"),
            "restore.sh with {} did not refuse saying \"{}\": {said}",
            case.what,
            case.refusal
        );
    }
    say(
        "    restore.sh reads a backup's key as compose does (a variable, a $, the environment's, multiline NAME=, a line pasted wrong)",
    );
    Ok(())
}

/// `restore.sh` refuses a backup lacking `FVOCI_SECRET_KEY` (or `env`) unless
/// `--key-not-checked` is given, refuses a `<backup>/made` naming another project unless
/// `--other-project` is given, and refuses a `<backup>/made` naming another file storage.
pub(super) fn refuses_missing_key_and_mismatched_made(
    trial: &Trial,
    directory: &Path,
) -> Result<()> {
    let env_text = std::fs::read_to_string(&trial.env_file).context("reading the trial's .env")?;
    let without_key: String = env_text
        .lines()
        .filter(|line| !line.starts_with("FVOCI_SECRET_KEY="))
        .collect::<Vec<_>>()
        .join("\n");
    let backup = folder(directory).join("made-and-key");
    let make = |env: Option<&str>, made: Option<&str>| -> Result<()> {
        let _ = std::fs::remove_dir_all(&backup);
        std::fs::create_dir_all(&backup).context("making a backup's folder")?;
        for empty in ["db.dump", "files.tar"] {
            std::fs::write(backup.join(empty), "").context("writing a backup's file")?;
        }
        if let Some(env) = env {
            super::super::write_private(&backup.join("env"), env)?;
        }
        if let Some(made) = made {
            std::fs::write(backup.join("made"), made).context("writing made")?;
        }
        Ok(())
    };
    let backup_text = backup.to_string_lossy().into_owned();
    let check = |args: &[&str], expected: &str, what: &str| -> Result<()> {
        let (succeeded, said) = script_output(trial.script("restore.sh", args), "restore.sh")?;
        no_secret_in(trial, "restore.sh", &said)?;
        ensure!(
            !succeeded && said.contains(expected) && said.contains("Nothing was changed"),
            "restore.sh ({what}) did not refuse saying \"{expected}\": {said}"
        );
        Ok(())
    };

    // Missing env / empty key: refused without --key-not-checked, passes key check with it.
    make(None, None)?;
    check(&[&backup_text], "--key-not-checked", "missing env")?;
    check(
        &["--key-not-checked", &backup_text],
        "fvoci has a container",
        "missing env with --key-not-checked",
    )?;
    make(Some(&format!("{without_key}\nFVOCI_SECRET_KEY=\n")), None)?;
    check(&[&backup_text], "--key-not-checked", "empty backup key")?;

    // Mismatched project in made: refused without --other-project, passes with it.
    make(
        Some(&env_text),
        Some("project=other-project\nfile_storage=local\n"),
    )?;
    check(&[&backup_text], "--other-project", "mismatched project")?;
    check(
        &["--other-project", &backup_text],
        "fvoci has a container",
        "mismatched project with --other-project",
    )?;

    // Mismatched file_storage in made: always refused.
    make(
        Some(&env_text),
        Some(&format!("project={}\nfile_storage=s3\n", trial.project)),
    )?;
    check(&[&backup_text], "file_storage=s3", "mismatched storage")?;

    let _ = std::fs::remove_dir_all(&backup);
    say(
        "    restore.sh refuses missing keys without --key-not-checked and mismatched project/storage in made",
    );
    Ok(())
}

/// On new volumes, `restore.sh` refuses a files' volume that holds a file; the volumes
/// are taken away again.
pub(super) fn refuses_a_volume_with_files(trial: &Trial, backup: &Path) -> Result<()> {
    let stray = trial.compose(&[
        "run",
        "--rm",
        "--no-deps",
        "-T",
        "--entrypoint",
        "sh",
        "fvoci",
        "-c",
        "mkdir -p /data/files/stray && echo stray > /data/files/stray/file",
    ])?;
    ensure!(
        stray.succeeded,
        "writing a stray file failed: {}",
        stray.error
    );
    let (succeeded, said) = script_output(
        trial.script("restore.sh", &[&backup.to_string_lossy()]),
        "restore.sh",
    )?;
    no_secret_in(trial, "restore.sh", &said)?;
    ensure!(
        !succeeded
            && said.contains("the files' volume holds files")
            && said.contains("Nothing was changed"),
        "restore.sh did not refuse a volume with a file: {said}"
    );
    take_volumes_away(trial)?;
    say("    restore.sh refuses a files' volume that holds a file");
    Ok(())
}
