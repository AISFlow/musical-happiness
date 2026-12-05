//! The images of the test containers, each pinned by digest to a multi-architecture
//! index (`linux/amd64`, `linux/arm64`): what `cargo xtask test` runs, and what
//! `.github/scripts/test-services.sh` runs in CI. Their tests hold the script and
//! `docker/compose.yaml` to them; the script checks, in CI, what each digest names.

/// PostgreSQL 18: the official `postgres:18` on its Debian (trixie) with pgvector's `vector`.
///
/// `docker/compose.yaml` runs it too, and so do the trial's helpers (`docker/mail.rs`,
/// `docker/oidc/authority.rs`). pgvector pushes its images by hand, so their Debian
/// packages lag the stock image's; pgvector's own files are all they add. Bump this pin
/// and the 17 and 19 pins of `test-services.sh` together, and repeat the diff of the
/// installed packages (`dpkg-query -W`) against the stock pins, when either happens:
///
/// - pgvector pushes new `-trixie` builds (with its or PostgreSQL's releases, not
///   Debian's);
/// - Debian ships a security update to a library on PostgreSQL's path here:
///   `libgssapi-krb5-2` or `libkrb5-3` (the server answers GSSENC before
///   authentication), `libc6`, or `libssl3t64` if TLS is ever turned on.
///
/// If pgvector has not rebuilt within about two weeks of such an update, switch to an
/// image derived from the stock pin with PGDG's `postgresql-NN-pgvector`. The Debian
/// stays trixie whatever the bump: another glibc orders text otherwise, and the volumes
/// were made with trixie's (`test-services.sh` refuses any other).
pub(crate) const POSTGRES_IMAGE: &str = "pgvector/pgvector:0.8.7-pg18-trixie@sha256:ab49524d18df7200b74ac9a475e1db6297fc1eb57da4c214c63d10ecc4b754fa";

/// The S3-compatible object store.
pub(super) const OBJECT_STORE_IMAGE: &str = "chrislusf/seaweedfs:4.55@sha256:7ca46aeae2f223b37e5d91593c17ab37738eec6df6ab69b48a0487f7643342b9";
