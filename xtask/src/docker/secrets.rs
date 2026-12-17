//! Trial secret generation, private file writes, and secret-leakage scanning.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};

use super::{Trial, backup, hex, images};

/// Fails if `text` holds any of `values`, or a substantial fragment or escaped form of
/// one, saying what wrote it.
pub(super) fn no_values_in(values: &[&str], what: &str, text: &str) -> Result<()> {
    if values.iter().any(|value| value_appears_in(value, text)) {
        bail!("{what} wrote one of the trial's secrets");
    }
    Ok(())
}

/// Fails if `text` holds one of the trial's secrets (whole, fragmented, or escaped),
/// saying what wrote it.
pub(super) fn no_secret_in(trial: &Trial, what: &str, text: &str) -> Result<()> {
    let secrets: Vec<&str> = trial.secrets.iter().map(String::as_str).collect();
    no_values_in(&secrets, what, text)
}

/// Whether `secret` appears in `text` whole, by line, by any 12-character fragment
/// (stepped by 6 so any >=18-character slice is caught), or in JSON/compose escaped form.
fn value_appears_in(secret: &str, text: &str) -> bool {
    const FRAGMENT: usize = 12;
    const STEP: usize = 6;
    if secret.is_empty() {
        return false;
    }
    if text.contains(secret) {
        return true;
    }
    if secret.contains('$') && text.contains(&secret.replace('$', "$$")) {
        return true;
    }
    if secret.contains(['\\', '"', '\n', '\r'])
        && let Ok(json) = serde_json::to_string(secret)
        && let Some(inner) = json
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
        && !inner.is_empty()
        && text.contains(inner)
    {
        return true;
    }
    for line in secret.lines() {
        let chars: Vec<char> = line.chars().collect();
        if chars.len() < FRAGMENT {
            continue;
        }
        if text.contains(line) {
            return true;
        }
        let mut start = 0;
        while start + FRAGMENT <= chars.len() {
            let slice: String = chars[start..start + FRAGMENT].iter().collect();
            if text.contains(&slice) {
                return true;
            }
            start += STEP;
        }
        let tail: String = chars[chars.len() - FRAGMENT..].iter().collect();
        if text.contains(&tail) {
            return true;
        }
    }
    false
}

/// A path for a file that holds the trial's secrets, in the folder of its backups,
/// which the take-down removes however the trial ended.
pub(super) fn secrets_file(directory: &Path, name: &str) -> Result<PathBuf> {
    let folder = backup::folder(directory);
    fs::create_dir_all(&folder).with_context(|| format!("creating {}", folder.display()))?;
    Ok(folder.join(name))
}

/// Writes `text` to a file only its owner can read.
pub(super) fn write_private(path: &Path, text: &str) -> Result<()> {
    write_private_bytes(path, text.as_bytes())
}

/// Writes `bytes` to a file only its owner can read.
pub(super) fn write_private_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("writing {}", path.display()))?;
    // `mode` only takes effect when creating a new file; tighten an existing file too.
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .with_context(|| format!("setting permissions on {}", path.display()))?;
    file.write_all(bytes)
        .with_context(|| format!("writing {}", path.display()))
}

/// The secrets of one trial, made anew from the system's random source.
pub(super) struct Secrets {
    pub(super) postgres: String,
    pub(super) database: String,
    pub(super) secret_key: String,
    pub(super) metrics: String,
}

impl Secrets {
    pub(super) fn new() -> Result<Self> {
        Ok(Self {
            postgres: hex(&random::<24>()?),
            database: hex(&random::<24>()?),
            secret_key: base64(&random::<32>()?),
            metrics: hex(&random::<32>()?),
        })
    }

    pub(super) fn values(&self) -> Vec<String> {
        vec![
            self.postgres.clone(),
            self.database.clone(),
            self.secret_key.clone(),
            self.metrics.clone(),
        ]
    }

    /// The `.env` of the trial, as an operator writes it from `.env.example`.
    pub(super) fn env_file(&self, images: &images::Names, port: u16) -> String {
        format!(
            "FVOCI_IMAGE={}\nFVOCI_HOST_PORT={port}\n\
             FVOCI_SERVER_URL=http://localhost:{port}\nFVOCI_ORG_CREATION=open\n\
             POSTGRES_PASSWORD={}\nFVOCI_DB_PASSWORD={}\nFVOCI_SECRET_KEY={}\n\
             FVOCI_METRICS_TOKEN={}\n\
             FVOCI_S3_ACCESS_KEY_ID=\nFVOCI_S3_SECRET_ACCESS_KEY=\nFVOCI_SMTP_PASSWORD=\n\
             FVOCI_ANTHROPIC_API_KEY=\n",
            images.server.local, self.postgres, self.database, self.secret_key, self.metrics
        )
    }
}

/// `N` bytes from the system's random source.
pub(super) fn random<const N: usize>() -> Result<[u8; N]> {
    use std::io::Read as _;

    let mut bytes = [0; N];
    fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut bytes))
        .context("reading /dev/urandom")?;
    Ok(bytes)
}

/// Standard base64 with padding, as `FVOCI_SECRET_KEY` is written.
pub(super) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let group = chunk.iter().enumerate().fold(0_u32, |group, (at, byte)| {
            group | u32::from(*byte) << (16 - 8 * at)
        });
        for at in 0..4 {
            if at <= chunk.len() {
                let index = (group >> (18 - 6 * at)) & 0x3f;
                text.push(char::from(ALPHABET[usize::try_from(index).unwrap_or(0)]));
            } else {
                text.push('=');
            }
        }
    }
    text
}

/// A temporary test directory removed on drop.
#[cfg(test)]
pub(super) struct TempDir(pub(super) PathBuf);

#[cfg(test)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::super::mail;
    use super::*;

    #[test]
    fn base64_is_the_standard_alphabet_with_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(&[0xfb, 0xff]), "+/8=");
        assert_eq!(base64(&[0; 32]).len(), 44);
    }

    /// The environment variable names that `docker/compose.yaml` reads under `secrets:`:
    /// compose refuses to start while one is not set, naming it.
    fn compose_env_keys(compose: &str) -> Vec<&str> {
        let (_, section) = compose
            .rsplit_once("\nsecrets:\n")
            .expect("the compose file ends with its secrets");
        section
            .lines()
            .filter_map(|line| line.trim().strip_prefix("environment:"))
            .map(str::trim)
            .collect()
    }

    #[test]
    fn the_trials_env_sets_every_secret_the_compose_file_reads_but_the_tunnels() {
        let compose = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../docker/compose.yaml"),
        )
        .expect("the compose file of the installation");
        let keys = compose_env_keys(&compose);
        assert!(
            keys.len() >= 12,
            "expected at least 12 compose env entries, got {}",
            keys.len()
        );
        let secrets = Secrets::new().expect("random secrets");
        // As `run` writes it: the secrets' lines, then the mail providers'.
        let mut env = secrets.env_file(&images::Names::for_tests(), 18080);
        env.push_str(&mail::Keys::for_tests().env_lines());
        for (idx, key) in keys.iter().enumerate() {
            // The tunnel's token is read by its profile alone.
            if *key != "FVOCI_TUNNEL_TOKEN" {
                assert!(
                    env.lines().any(|line| line.starts_with(&format!("{key}="))),
                    "compose env entry #{idx} is missing from the trial's .env"
                );
            }
        }
    }

    #[test]
    fn hex_writes_two_digits_a_byte() {
        assert_eq!(hex(&[0, 0xab, 0x10]), "00ab10");
    }

    #[test]
    fn write_private_tightens_existing_looser_permissions() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir =
            TempDir(std::env::temp_dir().join(format!("fvoci-xtask-priv-{}", std::process::id())));
        fs::create_dir_all(&dir.0).expect("temp dir");
        let path = dir.0.join("secret.env");
        fs::write(&path, "old").expect("seed file");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("loosen mode");

        write_private(&path, "new secret").expect("write_private");
        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o600,
            "existing file mode must be tightened to 0600, got {mode:#o}"
        );
    }
}
