//! The certificate authority of the trial, and the certificate it gives Keycloak.
//!
//! `openssl` runs in the image of the database, which the trial pulls anyway, as the
//! owner of the folder, with no network and no capability. The authority's key is
//! removed by the script that made it: it never reaches the host, and nothing but this
//! trial's fvoci trusts the certificate.

use std::path::PathBuf;

use anyhow::{Result, ensure};

use super::Work;
use super::keycloak::HOST;
use crate::steps::capture;

/// Makes the authority (valid for a day), a key and a certificate for [`HOST`] signed by
/// it, and removes the authority's key and what only the signing needed. The host's
/// name is its only name, and the certificate may serve a server and nothing else.
const SCRIPT: &str = r#"set -eu
umask 077
cd /work
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj "/CN=fvoci trial authority" \
  -addext "basicConstraints=critical,CA:TRUE,pathlen:0" \
  -addext "keyUsage=critical,keyCertSign,cRLSign" \
  -keyout ca.key -out ca.pem
openssl req -newkey rsa:2048 -nodes -subj "/CN=$HOST" -keyout server.key -out server.csr
printf 'subjectAltName=DNS:%s\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\n' "$HOST" > extensions.cnf
openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 1 \
  -extfile extensions.cnf -out server.pem
rm -f ca.key ca.srl server.csr extensions.cnf
chmod 644 ca.pem server.pem
chmod "$KEY_MODE" server.key
"#;

/// The files of the authority and of Keycloak's certificate, in the step's folder.
#[derive(Debug)]
pub(super) struct Authority {
    folder: PathBuf,
}

impl Authority {
    /// Makes the authority and the certificate in the step's `pki` folder.
    ///
    /// # Errors
    ///
    /// Fails if the container that runs `openssl` does not end well.
    pub(super) fn make(work: &Work) -> Result<Self> {
        let folder = work.pki();
        let user = format!("{}:{}", work.uid, work.gid);
        let mount = format!("type=bind,source={},target=/work", folder.display());
        let host = format!("HOST={HOST}");
        let key_mode = format!("KEY_MODE={:o}", work.secret_mode());
        let made = capture(
            "docker",
            &[
                "run",
                "--rm",
                "--user",
                &user,
                "--network",
                "none",
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges:true",
                "--mount",
                &mount,
                // Over the image's volume, which would otherwise be left anonymous.
                "--mount",
                "type=tmpfs,destination=/var/lib/postgresql",
                "--env",
                &host,
                "--env",
                &key_mode,
                "--entrypoint",
                "sh",
                "postgres:18",
                "-c",
                SCRIPT,
            ],
        )?;
        ensure!(
            made.succeeded,
            "the authority of the trial was not made: {}",
            made.error
        );
        let authority = Self { folder };
        ensure!(
            authority.ca_file().is_file()
                && authority.certificate().is_file()
                && authority.key().is_file()
                && !authority.folder.join("ca.key").exists(),
            "the authority's files are not as the script leaves them"
        );
        Ok(authority)
    }

    /// The authority's certificate, which fvoci trusts and the browsers' `curl` is given.
    pub(super) fn ca_file(&self) -> PathBuf {
        self.folder.join("ca.pem")
    }

    /// Keycloak's certificate, signed by the authority.
    fn certificate(&self) -> PathBuf {
        self.folder.join("server.pem")
    }

    /// Keycloak's key.
    fn key(&self) -> PathBuf {
        self.folder.join("server.key")
    }

    /// The folder that Keycloak reads its certificate and key from.
    pub(super) fn folder(&self) -> &std::path::Path {
        &self.folder
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_names_the_host_and_never_keeps_the_authority_key() {
        assert!(SCRIPT.contains("rm -f ca.key"), "the key is removed");
        assert!(
            SCRIPT.contains("subjectAltName=DNS:%s"),
            "the host is the certificate's name"
        );
        assert!(
            SCRIPT.contains("CA:FALSE"),
            "the certificate is no authority"
        );
        assert!(SCRIPT.contains("serverAuth"), "it serves, and nothing else");
    }
}
