//! The files of the step, under the trial's folder, and who may read them.

use std::fs;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};

use super::folder;

/// The files of the step, under the trial's folder, and who owns them: Keycloak runs as
/// the owner, in the group root as its image is made for, so that what only the owner
/// reads is read.
#[derive(Debug)]
pub(super) struct Work {
    pub(super) root: PathBuf,
    pub(super) uid: u32,
    pub(super) gid: u32,
}

impl Work {
    pub(super) fn new(directory: &Path) -> Result<Self> {
        let root = folder(directory);
        for name in ["pki", "import", "browsers"] {
            let path = root.join(name);
            fs::create_dir_all(&path).with_context(|| format!("creating {}", path.display()))?;
        }
        let owner = fs::metadata(&root).with_context(|| format!("reading {}", root.display()))?;
        let work = Self {
            root,
            uid: owner.uid(),
            gid: owner.gid(),
        };
        work.open_folders()?;
        Ok(work)
    }

    /// The certificate authority and the certificate it gave Keycloak.
    pub(super) fn pki(&self) -> PathBuf {
        self.root.join("pki")
    }

    /// The realms Keycloak imports at its start.
    pub(super) fn import(&self) -> PathBuf {
        self.root.join("import")
    }

    /// The cookie jars of the browsers.
    pub(super) fn browsers(&self) -> PathBuf {
        self.root.join("browsers")
    }

    /// The user Keycloak runs as: the owner of the files, never root.
    pub(super) fn keycloak_user(&self) -> String {
        match self.uid {
            0 => "1000:0".to_owned(),
            uid => format!("{uid}:0"),
        }
    }

    /// The mode of a file only Keycloak's user may read: the owner's; where the owner is
    /// root, the group's too, which Keycloak is in (`1000:0`) when root's group is 0, and
    /// anyone's when it is not.
    pub(super) fn secret_mode(&self) -> u32 {
        match (self.uid, self.gid) {
            (0, 0) => 0o640,
            (0, _) => 0o644,
            _ => 0o600,
        }
    }

    /// The mode of the folders of the step, whatever the umask left them: where the
    /// owner is root, open enough for Keycloak's user (`1000:0`) to walk them to the
    /// files it mounts; otherwise closed to everyone but the owner, which is the user
    /// Keycloak runs as.
    pub(super) fn folder_mode(&self) -> u32 {
        if self.uid == 0 { 0o755 } else { 0o700 }
    }

    /// Makes the folders of the step traversable as [`Work::folder_mode`] says: a umask
    /// of `077` leaves them `0700`, which Keycloak's user, no root, cannot walk.
    pub(super) fn open_folders(&self) -> Result<()> {
        let mode = self.folder_mode();
        for path in [
            self.root.clone(),
            self.root.join("pki"),
            self.root.join("import"),
            self.root.join("browsers"),
        ] {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode))
                .with_context(|| format!("opening {}", path.display()))?;
        }
        Ok(())
    }

    /// Writes a file Keycloak reads and the others of the machine do not, as far as
    /// the owner allows.
    pub(super) fn write_for_keycloak(&self, path: &Path, text: &str) -> Result<()> {
        use std::io::Write as _;

        let mode = self.secret_mode();
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(mode)
            .open(path)
            .with_context(|| format!("writing {}", path.display()))?;
        // The umask closes the file under the mode it was opened with: the mode is set
        // apart from it, so that Keycloak's user reads the file where the owner is root.
        file.set_permissions(fs::Permissions::from_mode(mode))
            .with_context(|| format!("writing {}", path.display()))?;
        file.write_all(text.as_bytes())
            .with_context(|| format!("writing {}", path.display()))
    }
}

impl Drop for Work {
    /// The files of the step go with it: the key, the realms with their secrets, the
    /// cookies. What a killed run leaves is found by [`clean_leftovers`].
    ///
    /// [`clean_leftovers`]: super::super::clean_leftovers
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
