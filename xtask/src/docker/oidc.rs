//! Single sign-on through a real provider: Keycloak 26, the image pinned by the digest of
//! its multi-architecture index, runs beside the installation on the network `edge`
//! with two realms imported. Its certificate is signed by an authority made for the
//! trial alone, which fvoci is given as `FVOCI_OIDC_EXTRA_CA_FILE`: discovery, keys and
//! tokens go over real TLS, checked as in production, and nothing is switched off.
//!
//! The trial's account is made first, as its organization names the address Keycloak must
//! send people back to; then Keycloak starts, fvoci is made again with the authority
//! and the leave to reach a private address (a provider on the same network), and the
//! journey runs from outside, with `curl` as the browser: the provider is set and
//! tried, a sign-in links the account and another signs in through PKCE, `state`,
//! `nonce` and the issuer of RFC 9207, the organization stops taking passwords, and its
//! provider moves to the second realm through pending settings. At the end fvoci is
//! made as it was and Keycloak, with every file of the step, is gone, whatever happened.

mod authority;
mod browser;
mod journey;
mod keycloak;
mod signin;
mod wiring;

pub(super) use keycloak::remove as remove_keycloak;

use std::fmt;
use std::fs;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context as _, Result, ensure};

use super::Trial;
use crate::steps::say;
use authority::Authority;
use browser::Route;
use keycloak::Keycloak;
use wiring::Wired;

/// The folder of the step in the trial's folder, which the take-down removes.
const FOLDER: &str = "oidc";

/// The folder of the step's files, secrets among them.
pub(super) fn folder(directory: &Path) -> PathBuf {
    directory.join(FOLDER)
}

/// One of the two realms of Keycloak and the person in it: the same address, at another
/// issuer, so that the organization's provider can move from one to the other.
pub(super) struct Realm {
    name: &'static str,
    client_id: &'static str,
    client_secret: String,
    username: &'static str,
    password: String,
}

/// The account of the organization at the provider: its email address, which the
/// provider vouches for, is the account's own, so that the sign-in can link to it.
const EMAIL: &str = "sso-admin@example.com";

impl fmt::Debug for Realm {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Realm")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// The secrets of the step, made anew for each trial: a client secret and a password in
/// each realm.
pub(super) struct Credentials {
    realms: [Realm; 2],
}

impl fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Credentials")
            .finish_non_exhaustive()
    }
}

impl Credentials {
    /// New secrets from the system's random source.
    pub(super) fn new() -> Result<Self> {
        let realm = |name, client_id| -> Result<Realm> {
            Ok(Realm {
                name,
                client_id,
                client_secret: super::hex(&super::random::<24>()?),
                username: "trial-person",
                password: super::hex(&super::random::<16>()?),
            })
        };
        Ok(Self {
            realms: [
                realm("fvoci-a", "fvoci-client-a")?,
                realm("fvoci-b", "fvoci-client-b")?,
            ],
        })
    }

    /// What must be found nowhere in the installation.
    pub(super) fn secrets(&self) -> Vec<String> {
        self.realms
            .iter()
            .flat_map(|realm| [realm.client_secret.clone(), realm.password.clone()])
            .collect()
    }

    #[cfg(test)]
    pub(super) fn for_tests() -> Self {
        let realm = |name, client_id| Realm {
            name,
            client_id,
            client_secret: "a-secret-value".to_owned(),
            username: "trial-person",
            password: "a-secret-value".to_owned(),
        };
        Self {
            realms: [realm("fvoci-a", "client-a"), realm("fvoci-b", "client-b")],
        }
    }

    /// The realm the provider is set to first.
    fn first(&self) -> &Realm {
        &self.realms[0]
    }

    /// The realm the provider moves to.
    fn second(&self) -> &Realm {
        &self.realms[1]
    }
}

/// The files of the step, under the trial's folder, and who owns them: Keycloak runs as
/// the owner, in the group root as its image is made for, so that what only the owner
/// reads is read.
#[derive(Debug)]
struct Work {
    root: PathBuf,
    uid: u32,
    gid: u32,
}

impl Work {
    fn new(directory: &Path) -> Result<Self> {
        let root = folder(directory);
        for name in ["pki", "import", "browsers"] {
            let path = root.join(name);
            fs::create_dir_all(&path).with_context(|| format!("creating {}", path.display()))?;
        }
        let owner = fs::metadata(&root).with_context(|| format!("reading {}", root.display()))?;
        Ok(Self {
            root,
            uid: owner.uid(),
            gid: owner.gid(),
        })
    }

    /// The certificate authority and the certificate it gave Keycloak.
    fn pki(&self) -> PathBuf {
        self.root.join("pki")
    }

    /// The realms Keycloak imports at its start.
    fn import(&self) -> PathBuf {
        self.root.join("import")
    }

    /// The cookie jars of the browsers.
    fn browsers(&self) -> PathBuf {
        self.root.join("browsers")
    }

    /// The user Keycloak runs as: the owner of the files, never root.
    fn keycloak_user(&self) -> String {
        match self.uid {
            0 => "1000:0".to_owned(),
            uid => format!("{uid}:0"),
        }
    }

    /// The mode of a file only Keycloak's user may read: the owner's; where the owner is
    /// root, the group's too, which Keycloak is in (`1000:0`) when root's group is 0, and
    /// anyone's when it is not.
    fn secret_mode(&self) -> u32 {
        match (self.uid, self.gid) {
            (0, 0) => 0o640,
            (0, _) => 0o644,
            _ => 0o600,
        }
    }

    /// Writes a file Keycloak reads and the others of the machine do not, as far as
    /// the owner allows.
    fn write_for_keycloak(&self, path: &Path, text: &str) -> Result<()> {
        use std::io::Write as _;

        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(self.secret_mode())
            .open(path)
            .with_context(|| format!("writing {}", path.display()))?;
        file.write_all(text.as_bytes())
            .with_context(|| format!("writing {}", path.display()))
    }
}

impl Drop for Work {
    /// The files of the step go with it: the key, the realms with their secrets, the
    /// cookies. What a killed run leaves is found by [`clean_leftovers`].
    ///
    /// [`clean_leftovers`]: super::clean_leftovers
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Fails if one of the `places` (a name and the text found there) shows a secret of the
/// trial or one of `also`, saying whose it was and never the secret. A text that is
/// empty fails too, as nothing was looked at in it. Says how much was looked at, so that
/// a run that passes shows that it looked.
///
/// # Errors
///
/// Fails if a text is empty, or holds one of the secrets, whole or in part.
fn holds_no_secret(
    trial: &Trial,
    whose: &str,
    also: &[&str],
    places: &[(&str, &str)],
) -> Result<()> {
    for (place, text) in places {
        ensure!(
            !text.trim().is_empty(),
            "{whose}: the {place} is empty, so nothing was looked at"
        );
        let what = format!("{whose}'s {place}");
        super::no_secret_in(trial, &what, text)?;
        super::no_values_in(also, &what, text)?;
    }
    let sizes: Vec<String> = places
        .iter()
        .map(|(place, text)| format!("{place} {} bytes", text.len()))
        .collect();
    say(&format!(
        "    looked in {whose}: {}, for {} secrets",
        sizes.join(", "),
        trial.secrets.len() + also.len()
    ));
    Ok(())
}

/// The result of two things that were both done, whatever the first came to: the first
/// error, with the second's said beside it if there is one.
fn both(first: Result<()>, second: Result<()>) -> Result<()> {
    match (first, second) {
        (Err(first), Err(second)) => Err(anyhow::anyhow!("{first:#}; and then: {second:#}")),
        (first, second) => first.and(second),
    }
}

/// Runs the journey against Keycloak, and puts everything back.
///
/// # Errors
///
/// Fails at the first thing the installation or the provider does otherwise than a
/// sign-in through a real provider needs; fvoci is made as it was, and Keycloak is
/// removed, all the same.
pub(super) fn single_sign_on(trial: &Trial, directory: &Path) -> Result<()> {
    let started = Instant::now();
    // First, so that it goes last: its files stay until Keycloak is gone and fvoci is
    // as it was.
    let work = Work::new(directory)?;
    let authority = Authority::make(&work)?;
    let route = Route::new(authority.ca_file(), super::free_port()?);
    let account = journey::Account::register(trial, &work, &route)?;
    // The account's own secret, which the trial's list does not hold.
    let also = [account.password()];
    let redirect_uri = account.redirect_uri(trial);
    let keycloak = Keycloak::start(trial, &work, &authority, &route, &redirect_uri)?;
    keycloak.contained()?;
    let wired = Wired::start(trial, &work, &also)?;
    let rig = journey::Rig::new(trial, &work, &route, &keycloak, &account);
    let journey = journey::untrusted(&rig)
        .and_then(|()| wired.trust(&work, &authority, &also))
        .and_then(|()| journey::run(&rig));
    // Each is looked into before it goes: the checks of the trial come two steps later.
    let restored = wired.finish(&also);
    let seen = keycloak.shows_no_secret(&also);
    let removed = keycloak.finish();
    // The journey's error is the one returned; what failed after it is said, not lost.
    for error in [&restored, &seen, &removed]
        .into_iter()
        .filter_map(|result| result.as_ref().err())
    {
        say(&format!("    the clean-up failed: {error:#}"));
    }
    say(&format!(
        "    the journey and its clean-up took {:.0}s",
        started.elapsed().as_secs_f64()
    ));
    journey.and(restored).and(seen).and(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_secrets_are_four_and_none_shows_when_debugged() {
        let credentials = Credentials::for_tests();
        assert_eq!(
            credentials.secrets().len(),
            4,
            "a secret and a password a realm"
        );
        let shown = format!("{credentials:?}");
        assert!(!shown.contains("a-secret-value"), "{shown}");
        let realm = format!("{:?}", credentials.first());
        assert!(!realm.contains("a-secret-value"), "{realm}");
    }

    #[test]
    fn keycloak_never_runs_as_root_and_its_files_are_as_closed_as_their_owner_allows() {
        // A folder that is not there, which the drop of a `Work` removes.
        let work = |uid, gid| Work {
            root: std::env::temp_dir().join("fvoci-xtask-no-such-work/oidc"),
            uid,
            gid,
        };
        assert_eq!(work(1001, 1001).keycloak_user(), "1001:0");
        assert_eq!(work(0, 0).keycloak_user(), "1000:0");
        assert_eq!(work(1001, 1001).secret_mode(), 0o600);
        assert_eq!(
            work(0, 0).secret_mode(),
            0o640,
            "root's group, which Keycloak is in"
        );
        assert_eq!(
            work(0, 5).secret_mode(),
            0o644,
            "a group that Keycloak is not in"
        );
    }

    #[test]
    fn the_files_of_the_step_go_with_its_work() {
        let directory =
            std::env::temp_dir().join(format!("fvoci-xtask-work-{}", std::process::id()));
        let work = Work::new(&directory).expect("a folder for the step");
        fs::write(work.pki().join("server.key"), "a key").expect("a key");
        assert!(folder(&directory).join("pki/server.key").exists());
        drop(work);
        assert!(
            !folder(&directory).exists(),
            "the folder goes with the work"
        );
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn two_things_done_say_both_what_went_wrong_in_them() {
        let failed = |what: &str| -> Result<()> { Err(anyhow::anyhow!("{what} failed")) };
        assert!(both(Ok(()), Ok(())).is_ok());
        let first = both(failed("the first"), Ok(())).expect_err("the first");
        assert_eq!(format!("{first:#}"), "the first failed");
        let second = both(Ok(()), failed("the second")).expect_err("the second");
        assert_eq!(format!("{second:#}"), "the second failed");
        let both_failed = both(failed("the first"), failed("the second")).expect_err("both");
        let said = format!("{both_failed:#}");
        assert!(
            said.contains("the first failed") && said.contains("the second failed"),
            "{said}"
        );
    }

    #[test]
    fn a_secret_of_the_trial_or_of_the_account_in_a_text_is_found_without_being_named() {
        let secret = "c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00";
        let trial = Trial {
            root: PathBuf::from("/work"),
            project: "fvoci-smoke-0".to_owned(),
            env_file: PathBuf::from("/work/smoke.env"),
            env_names: Vec::new(),
            base: "http://localhost:1".to_owned(),
            secrets: vec![secret.to_owned()],
            role_password: "unused".to_owned(),
            images: crate::docker::images::Names::for_tests(),
            mail: crate::docker::mail::Keys::for_tests(),
            oidc: Credentials::for_tests(),
        };
        let found = holds_no_secret(
            &trial,
            "fvoci",
            &[],
            &[
                ("description", "{}"),
                ("log", &format!("a line\nand {secret} in it")),
            ],
        )
        .expect_err("a secret of the trial");
        assert!(
            !format!("{found:#}").contains(secret),
            "the secret is not named"
        );
        let password = "an-account-password-0123456789";
        let places =
            |text: &str| -> Vec<(String, String)> { vec![("log".to_owned(), text.to_owned())] };
        let looked = |text: &str| {
            let places = places(text);
            let places: Vec<(&str, &str)> = places
                .iter()
                .map(|(place, text)| (place.as_str(), text.as_str()))
                .collect();
            holds_no_secret(&trial, "keycloak", &[password], &places)
        };
        assert!(
            looked(&format!("x {password} y")).is_err(),
            "the account's password"
        );
        assert!(looked("nothing of them").is_ok());
        let empty = looked("  \n").expect_err("an empty log looks at nothing");
        assert!(format!("{empty:#}").contains("empty"), "{empty:#}");
    }
}
