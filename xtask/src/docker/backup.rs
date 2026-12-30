//! The scripts that keep an installation, run as an operator runs them: `backup.sh`
//! (with its files in the volume, and again as if they were in S3), the volumes taken
//! away, `restore.sh` into the new ones, and `update.sh`, which refuses an `.env` that
//! lacks a line before it stops anything, then updates and says how long fvoci was
//! down. `offsite.sh` copies the backup into the profile `s3`'s `SeaweedFS` and back;
//! then the profile `observability` scrapes the updated server.

mod integrity;
mod kept;
mod observability;
mod offsite;
mod refusals;
mod update;

pub(super) use update::kept_tags;

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail, ensure};

use kept::{KEPT_TABLES, Kept, counted_rows, listed_files, rows_in};

use super::{Trial, no_secret_in, script_output, secrets_file};
use crate::steps::{capture, say};

/// Where the migrations of PostgreSQL are, under the checkout: the newest one's number
/// is the schema a backup of the trial must have.
const MIGRATIONS: &str = "crates/store/schema/postgres";

/// Where the trial's backups go, in `main` and `s3`: removed with the trial's other
/// files.
pub(super) fn folder(directory: &Path) -> PathBuf {
    directory.join("trial-backups")
}

/// Backs up, takes the volumes away, restores, and updates.
///
/// # Errors
///
/// Fails at the first script or comparison that does not go as it should.
pub(super) fn round_trip(trial: &Trial, directory: &Path) -> Result<()> {
    let backups = folder(directory).join("main");
    let kept = Kept::write(trial, directory)?;
    let rows = counted_rows(trial)?;
    let audit_before = integrity::operator_audit_rows(trial)?;
    ensure!(
        !audit_before.is_empty(),
        "operator_audit_log has no row before backup"
    );
    let pipa_before = integrity::pipa_register_snapshots(trial)?;
    let functions_before = integrity::public_functions(trial)?;
    for table in KEPT_TABLES {
        ensure!(
            rows_in(&rows, table).is_some_and(|count| count > 0),
            "the account kept no row in {table}: {rows}"
        );
    }
    let files = listed_files(trial)?;
    ensure!(
        files.contains(&format!("/{}/", kept.board)),
        "the upload is not in the volume: {files}"
    );

    offsite::refuses_without_its_config(trial, directory)?;
    let made = run_script(trial, "backup.sh", &["--dir", &backups.to_string_lossy()])?;
    let backup = only_backup(&backups)?;
    check_private(&backups, &backup, trial)?;
    let schema = backup_schema(trial, &backup)?;
    say(&format!("    {}", last_said(&made, "backup")));
    offsite::round_trips(trial, directory, &backup)?;
    backs_up_no_files_from_s3(trial, directory)?;
    names_a_quoted_project(trial, directory)?;
    refusals::reads_the_key_as_compose_does(trial, directory)?;
    refusals::refuses_missing_key_and_mismatched_made(trial, directory)?;
    refusals::refuses_a_full_installation(trial, directory, &backup, &rows)?;

    take_volumes_away(trial)?;
    refusals::refuses_a_volume_with_files(trial, &backup)?;
    let restored = run_script(trial, "restore.sh", &[&backup.to_string_lossy()])?;
    ensure!(
        restored.contains("every file the records name is in the volume"),
        "restore.sh did not find every file: {restored}"
    );
    ensure!(
        restored.contains(&format!("restore: schema {schema}, ")),
        "restore.sh did not say the schema of the backup, {schema}: {restored}"
    );
    let rows_now = counted_rows(trial)?;
    ensure!(
        rows_now == rows,
        "the rows differ after the restore:\nbefore {rows}\nafter  {rows_now}"
    );
    integrity::verify_operator_audit_after_restore(
        &audit_before,
        &integrity::operator_audit_rows(trial)?,
    )?;
    integrity::verify_pipa_registers_after_restore(
        &pipa_before,
        &integrity::pipa_register_snapshots(trial)?,
    )?;
    integrity::verify_post_restore_security(trial, &functions_before)?;
    let files_now = listed_files(trial)?;
    ensure!(
        files_now == files,
        "the files differ after the restore:\nbefore {files}\nafter  {files_now}"
    );
    kept.check(trial, directory)?;
    say(&format!(
        "    {}: rows, files, login, the file's bytes, the reaction, the star and the search are as before",
        last_said(&restored, "restore")
    ));

    update::refuses_a_lacking_env(trial, directory)?;
    update::refuses_a_profile_off(trial, directory)?;
    update::updates(trial, &backups)?;
    observability::scrapes(trial)
}

/// The schema of the backup as its `made` says it, which must be the checkout's newest
/// migration: a trial at the head of its branch backs up all of it.
fn backup_schema(trial: &Trial, backup: &Path) -> Result<u32> {
    let record = std::fs::read_to_string(backup.join("made")).context("reading made")?;
    let schema = record
        .lines()
        .find_map(|line| line.strip_prefix("schema="))
        .with_context(|| format!("made says no schema: {record}"))?;
    let schema: u32 = schema
        .parse()
        .with_context(|| format!("made's schema is not a migration's number: {schema}"))?;
    let newest = newest_migration(&trial.root.join(MIGRATIONS))?;
    ensure!(
        schema == newest,
        "the backup's schema is {schema}, not the newest migration, {newest}"
    );
    Ok(schema)
}

/// The number of the newest migration in `directory`, whose files are `<number>_<name>.sql`.
fn newest_migration(directory: &Path) -> Result<u32> {
    let mut newest = None;
    for entry in
        std::fs::read_dir(directory).with_context(|| format!("reading {}", directory.display()))?
    {
        let name = entry
            .with_context(|| format!("reading {}", directory.display()))?
            .file_name();
        let number = name
            .to_str()
            .and_then(|name| name.strip_suffix(".sql"))
            .and_then(|name| name.split_once('_'))
            .and_then(|(number, _)| number.parse::<u32>().ok());
        newest = newest.max(number);
    }
    newest.with_context(|| format!("no migration in {}", directory.display()))
}

/// `docker compose down --volumes`, the fake mail provider first.
fn take_volumes_away(trial: &Trial) -> Result<()> {
    super::mail::remove_fake(trial)?;
    let down = trial.compose(&["down", "--volumes", "--timeout", super::STOP_SECONDS])?;
    ensure!(down.succeeded, "docker compose down failed: {}", down.error);
    Ok(())
}

/// Runs a script of `docker/` on the trial with `arguments`; it must succeed, and say
/// no secret of the trial. Returns what it wrote.
fn run_script(trial: &Trial, name: &str, arguments: &[&str]) -> Result<String> {
    let (succeeded, said) = script_output(trial.script(name, arguments), name)?;
    no_secret_in(trial, name, &said)?;
    ensure!(succeeded, "{name} failed:\n{said}");
    Ok(said)
}

/// The last line a script wrote itself (`backup: ...`), not compose's.
fn last_said<'text>(text: &'text str, script: &str) -> &'text str {
    text.lines()
        .rev()
        .find(|line| {
            line.strip_prefix(script)
                .is_some_and(|rest| rest.starts_with(": "))
        })
        .unwrap_or_default()
}

/// The one backup in `backups`.
fn only_backup(backups: &Path) -> Result<PathBuf> {
    let made: Vec<PathBuf> = std::fs::read_dir(backups)
        .with_context(|| format!("reading {}", backups.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    match &made[..] {
        [backup] => Ok(backup.clone()),
        _ => bail!("backup.sh made {made:?}, not one folder"),
    }
}

/// The backups' folder and each backup only its owner may read, and no file is named
/// after a secret.
fn check_private(backups: &Path, backup: &Path, trial: &Trial) -> Result<()> {
    let mode = |path: &Path| -> Result<u32> {
        Ok(std::fs::metadata(path)
            .with_context(|| format!("reading {}", path.display()))?
            .permissions()
            .mode()
            & 0o777)
    };
    for folder in [backups, backup] {
        ensure!(mode(folder)? == 0o700, "{} is not 700", folder.display());
    }
    let mut names = Vec::new();
    let entries =
        std::fs::read_dir(backup).with_context(|| format!("reading {}", backup.display()))?;
    for entry in entries {
        let path = entry
            .with_context(|| format!("reading {}", backup.display()))?
            .path();
        ensure!(mode(&path)? == 0o600, "{} is not 600", path.display());
        names.push(path.to_string_lossy().into_owned());
    }
    ensure!(
        names.iter().any(|name| name.ends_with("/db.dump"))
            && names.iter().any(|name| name.ends_with("/files.tar")),
        "the backup lacks the database or the files: {names:?}"
    );
    let record = std::fs::read_to_string(backup.join("made")).context("reading made")?;
    ensure!(
        record
            .lines()
            .any(|line| line == format!("project={}", trial.project))
            && record.lines().any(|line| line == "file_storage=local"),
        "backup made lacks project or file_storage=local: {record}"
    );
    no_secret_in(trial, "a backup's name", &names.join(" "))
}

/// `backup.sh` with an `.env` that keeps the files in S3 dumps the database alone, and
/// says the bucket is the operator's.
fn backs_up_no_files_from_s3(trial: &Trial, directory: &Path) -> Result<()> {
    let env = secrets_file(directory, "s3.env")?;
    let text = std::fs::read_to_string(&trial.env_file).context("reading the trial's .env")?;
    super::write_private(&env, &format!("{text}\nFVOCI_FILE_STORAGE=s3\n"))?;
    let backups = folder(directory).join("s3");
    let made = run_script(
        trial,
        "backup.sh",
        &[
            "--env-file",
            &env.to_string_lossy(),
            "--dir",
            &backups.to_string_lossy(),
        ],
    );
    let _ = std::fs::remove_file(&env);
    let made = made?;
    let backup = only_backup(&backups)?;
    let files = backup.join("files.tar").exists();
    let dump = backup.join("db.dump").exists();
    let made_file = std::fs::read_to_string(backup.join("made")).context("reading made")?;
    std::fs::remove_dir_all(&backups).context("removing the backup of S3's settings")?;
    ensure!(
        made_file
            .lines()
            .any(|line| line == format!("project={}", trial.project))
            && made_file.lines().any(|line| line == "file_storage=s3"),
        "S3 backup made lacks project or file_storage=s3: {made_file}"
    );
    ensure!(
        dump && !files && made.contains("they are in S3, whose bucket is yours to back up"),
        "with S3, backup.sh did not dump the database alone, saying so: {made}"
    );
    say("    with the files in S3, the database alone, and the bucket is the operator's");
    Ok(())
}

/// `backup.sh` without `-p` takes the project compose names, also one that compose's
/// YAML quotes (`0123`): of a project that does not run, it says PostgreSQL does not.
fn names_a_quoted_project(trial: &Trial, directory: &Path) -> Result<()> {
    let text = std::fs::read_to_string(&trial.env_file).context("reading the trial's .env")?;
    let env = secrets_file(directory, "quoted-name.env")?;
    super::write_private(&env, &format!("{text}\nCOMPOSE_PROJECT_NAME=0123\n"))?;
    let mut command = Command::new(trial.root.join("docker/backup.sh"));
    command
        .arg("--env-file")
        .arg(&env)
        .arg("--file")
        .arg(trial.root.join("docker/compose.yaml"))
        .arg("--dir")
        .arg(folder(directory).join("quoted-name"));
    trial.scrub(&mut command);
    let outcome = script_output(command, "backup.sh");
    let _ = std::fs::remove_file(&env);
    let (succeeded, said) = outcome?;
    no_secret_in(trial, "backup.sh", &said)?;
    ensure!(
        !succeeded && said.contains("PostgreSQL of the project 0123 does not run"),
        "backup.sh without -p did not take the project 0123 that compose names: {said}"
    );
    say("    without -p, backup.sh takes the project compose names, one its YAML quotes too");
    Ok(())
}

/// Removes the volume or network `name` (`kind`) of the trial, which `rm` of its
/// container leaves; one that is gone already is no failure.
fn remove_left(kind: &str, name: &str) -> Result<()> {
    let removed = capture("docker", &[kind, "rm", name])?;
    let gone = removed.error.contains("no such") || removed.error.contains("not found");
    ensure!(
        removed.succeeded || gone,
        "docker {kind} rm {name} failed: {}",
        removed.error
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of the system's temporary one, removed when dropped.
    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_newest_migration_is_the_greatest_number() {
        let directory = TempDir(
            std::env::temp_dir().join(format!("fvoci-xtask-migrations-{}", std::process::id())),
        );
        std::fs::create_dir_all(&directory.0).expect("temp dir");
        for name in [
            "0001_baseline.sql",
            "0010_later.sql",
            "0002_card_events.sql",
            "README",
        ] {
            std::fs::write(directory.0.join(name), "").expect("a migration's file");
        }
        assert_eq!(
            newest_migration(&directory.0).expect("a newest migration"),
            10
        );
    }

    #[test]
    fn the_last_line_said_is_the_scripts_not_composes() {
        let said = "restore: starting\nrestore: restored x in 2.0 s\n Container a Healthy\n";
        assert_eq!(last_said(said, "restore"), "restore: restored x in 2.0 s");
        assert_eq!(last_said(said, "backup"), "");
        assert_eq!(last_said("restored: no", "restore"), "");
    }
}
