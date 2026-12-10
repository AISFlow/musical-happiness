//! What a container that is already there was made with, held to what this task makes:
//! its image ([`check_image`]) and its environment ([`missing_environment`]).
//!
//! A container is made once and used by every later run of every checkout on this
//! machine, so a pin that moves (`postgres:18` to pgvector's image, when the schema began
//! to make `vector`) leaves the old container behind, still answering. Its schema then
//! fails in a way that names an extension, not the container. This check names both.
//!
//! It refuses such a container rather than making it again: the containers are shared
//! by the runs of every checkout, which hold them by the locks of [`super::Uses`], and a
//! run of another checkout may be using this one now; this task never removes a
//! container. The message says how to remove it, which takes its test data with it.

use anyhow::{Result, bail};

use super::images::POSTGRES_IMAGE;
use crate::steps::capture;

/// What a container was made from, as `docker inspect` says it.
#[derive(Debug, Clone, Copy)]
struct Made<'a> {
    /// The reference it was made from (`.Config.Image`).
    from: &'a str,
    /// The digests its image is known by (`RepoDigests`, `repository@sha256:…` a line):
    /// the image identifier docker gives a container is its configuration's digest on
    /// one image store and its index's on another, never what a pin names for sure.
    repo_digests: &'a str,
}

/// Checks that the container `name` runs `wanted`: the reference it was made from, or
/// an image known by the digest `wanted` is pinned to.
///
/// # Errors
///
/// Fails if docker cannot say, or if the container runs another image.
pub(super) fn check_image(name: &str, wanted: &str) -> Result<()> {
    let inspected = inspect(&["inspect", "--format", "{{.Config.Image}}\n{{.Image}}", name])?;
    let mut lines = inspected.lines().map(str::trim);
    let from = lines.next().unwrap_or_default();
    let image_id = lines.next().unwrap_or_default();
    let repo_digests = if from == wanted || image_id.is_empty() {
        String::new()
    } else {
        let format = "{{range .RepoDigests}}{{println .}}{{end}}";
        inspect(&["image", "inspect", "--format", format, image_id])?
    };
    let made = Made {
        from,
        repo_digests: &repo_digests,
    };
    match refusal(name, wanted, made) {
        Some(refusal) => bail!("{refusal}"),
        None => Ok(()),
    }
}

/// What `docker` prints for `arguments`.
fn inspect(arguments: &[&str]) -> Result<String> {
    let inspected = capture("docker", arguments)?;
    if !inspected.succeeded {
        bail!(
            "`docker {}` failed: {}",
            arguments.join(" "),
            inspected.error
        );
    }
    Ok(inspected.output)
}

/// Why the container `name` is refused, if it is: it was `made` neither from `wanted`
/// nor of an image known by the digest `wanted` is pinned to.
fn refusal(name: &str, wanted: &str, made: Made<'_>) -> Option<String> {
    let digest = wanted.split_once('@').map(|(_, digest)| digest);
    let known_by_digest = || {
        made.repo_digests
            .lines()
            .filter_map(|line| line.trim().split_once('@'))
            .any(|(_, known)| Some(known) == digest)
    };
    if made.from == wanted || known_by_digest() {
        return None;
    }
    let from = if made.from.is_empty() {
        "an image docker does not name"
    } else {
        made.from
    };
    // Each container's pin, and the variables that name another, are its own.
    let (needed, container, port) = if wanted == POSTGRES_IMAGE {
        (
            "the schema needs what the pinned image has (pgvector's `vector`)",
            "FVOCI_TEST_PG_CONTAINER",
            "FVOCI_TEST_PG_PORT",
        )
    } else {
        (
            "the storage test is held to the object store of the pinned image",
            "FVOCI_TEST_S3_CONTAINER",
            "FVOCI_TEST_S3_PORT",
        )
    };
    Some(format!(
        "the container {name} runs {from}, not {wanted}: it was made before the pin \
         moved, and {needed}. Remove it with `docker rm --force {name}` (its test data goes \
         with it) and run again, or name another container and port with {container} and \
         {port}"
    ))
}

/// The entries of `wanted` that a container's environment (`given`, one `NAME=value` a
/// line, as `docker inspect` lists it) does not have.
pub(super) fn missing_environment<'a>(wanted: &'a [String], given: &str) -> Vec<&'a str> {
    let given: Vec<&str> = given.lines().map(str::trim).collect();
    wanted
        .iter()
        .map(String::as_str)
        .filter(|entry| !given.contains(entry))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::images::OBJECT_STORE_IMAGE;
    use super::*;

    const PINNED_DIGEST: &str =
        "sha256:ab49524d18df7200b74ac9a475e1db6297fc1eb57da4c214c63d10ecc4b754fa";

    fn made<'a>(from: &'a str, repo_digests: &'a str) -> Made<'a> {
        Made { from, repo_digests }
    }

    #[test]
    fn a_container_made_from_the_pin_or_of_an_image_known_by_its_digest_is_used() {
        assert_eq!(
            refusal("pg", POSTGRES_IMAGE, made(POSTGRES_IMAGE, "")),
            None,
            "the pin itself"
        );
        let known = format!("pgvector/pgvector@{PINNED_DIGEST}\n");
        assert_eq!(
            refusal(
                "pg",
                POSTGRES_IMAGE,
                made("pgvector/pgvector:0.8.7-pg18-trixie", &known)
            ),
            None,
            "made by its tag, of an image known by the pinned digest"
        );
        let other = "pgvector/pgvector@sha256:00aa\nother/repo@sha256:11bb\n";
        assert!(
            refusal(
                "pg",
                POSTGRES_IMAGE,
                made("pgvector/pgvector:0.8.7-pg18-trixie", other)
            )
            .is_some(),
            "made by its tag of another image: the tag moved"
        );
    }

    #[test]
    fn a_stock_container_is_refused_with_its_name_and_the_command_that_removes_it() {
        let stock = made("postgres:18", "postgres@sha256:64c8b0d31e4a\n");
        let refusal = refusal("fvoci-pg-26a", POSTGRES_IMAGE, stock).expect("a stock container");
        assert!(
            refusal.contains("the container fvoci-pg-26a runs postgres:18, not pgvector/")
                && refusal.contains("`docker rm --force fvoci-pg-26a`")
                && refusal.contains("FVOCI_TEST_PG_CONTAINER"),
            "{refusal}"
        );
        assert!(
            super::refusal("pg", POSTGRES_IMAGE, made("", ""))
                .is_some_and(|refusal| refusal.contains("an image docker does not name")),
            "nothing printed is no match"
        );
        assert!(
            super::refusal("pg", "postgres:18", made("postgres:17", "")).is_some(),
            "an unpinned reference is matched as it is"
        );
    }

    #[test]
    fn an_object_store_of_another_image_is_refused_for_its_own_pin() {
        let refusal = refusal(
            "fvoci-s3-26a",
            OBJECT_STORE_IMAGE,
            made(
                "chrislusf/seaweedfs:latest",
                "chrislusf/seaweedfs@sha256:ccad\n",
            ),
        )
        .expect("another object store");
        assert!(
            refusal.contains("object store")
                && refusal.contains("FVOCI_TEST_S3_CONTAINER")
                && !refusal.contains("vector"),
            "{refusal}"
        );
    }
}
