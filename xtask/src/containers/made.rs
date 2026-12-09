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

use crate::steps::capture;

/// Checks that the container `name` runs `wanted`: the reference it was made from, or
/// an image of the same digest.
///
/// # Errors
///
/// Fails if docker cannot say, or if the container runs another image.
pub(super) fn check_image(name: &str, wanted: &str) -> Result<()> {
    let inspected = capture(
        "docker",
        &["inspect", "--format", "{{.Config.Image}}\n{{.Image}}", name],
    )?;
    if !inspected.succeeded {
        bail!("`docker inspect {name}` failed: {}", inspected.error);
    }
    match refusal(name, wanted, &inspected.output) {
        Some(refusal) => bail!("{refusal}"),
        None => Ok(()),
    }
}

/// Why the container `name` is refused, if it is: what `docker inspect` printed of it
/// (`inspected`: the reference it was made from, then its image's identifier, a line
/// each) names neither `wanted` nor the digest `wanted` is pinned to.
fn refusal(name: &str, wanted: &str, inspected: &str) -> Option<String> {
    let mut lines = inspected.lines().map(str::trim);
    let made_from = lines.next().unwrap_or_default();
    let image_id = lines.next().unwrap_or_default();
    let digest = wanted.split_once('@').map(|(_, digest)| digest);
    if made_from == wanted || digest.is_some_and(|digest| digest == image_id) {
        return None;
    }
    let made_from = if made_from.is_empty() {
        "an image docker does not name"
    } else {
        made_from
    };
    Some(format!(
        "the container {name} runs {made_from}, not {wanted}: it was made before the pin \
         moved, and the schema needs what the pinned image has (pgvector's `vector`). Remove \
         it with `docker rm --force {name}` (its test data goes with it) and run again, or \
         name another container and port with FVOCI_TEST_PG_CONTAINER and FVOCI_TEST_PG_PORT \
         (FVOCI_TEST_S3_CONTAINER and FVOCI_TEST_S3_PORT for the object store)"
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
    use super::*;

    const PINNED: &str = "pgvector/pgvector:0.8.7-pg18-trixie@sha256:ab49524d18df7200b74ac9a475e1db6297fc1eb57da4c214c63d10ecc4b754fa";

    #[test]
    fn a_container_made_from_the_pin_or_its_digest_is_used() {
        let made_from_pin = format!(
            "{PINNED}\nsha256:ab49524d18df7200b74ac9a475e1db6297fc1eb57da4c214c63d10ecc4b754fa\n"
        );
        assert_eq!(
            refusal("pg", PINNED, &made_from_pin),
            None,
            "the pin itself"
        );
        let by_tag = "pgvector/pgvector:0.8.7-pg18-trixie\n\
                      sha256:ab49524d18df7200b74ac9a475e1db6297fc1eb57da4c214c63d10ecc4b754fa";
        assert_eq!(
            refusal("pg", PINNED, by_tag),
            None,
            "made by its tag, of the same digest"
        );
    }

    #[test]
    fn a_stock_container_is_refused_with_its_name_and_the_command_that_removes_it() {
        let stock = "postgres:18\n\
                     sha256:64c8b0d31e4ab6ea665e8426ea406a94bf52de3c05b3a4a8bf713704eefa9328";
        let refusal = refusal("fvoci-pg-26a", PINNED, stock).expect("a stock container");
        assert!(
            refusal.contains("the container fvoci-pg-26a runs postgres:18, not pgvector/")
                && refusal.contains("`docker rm --force fvoci-pg-26a`"),
            "{refusal}"
        );
        assert!(
            super::refusal("pg", PINNED, "")
                .is_some_and(|refusal| refusal.contains("an image docker does not name")),
            "nothing printed is no match"
        );
        assert!(
            super::refusal("pg", "postgres:18", "postgres:17\nsha256:00").is_some(),
            "an unpinned reference is matched as it is"
        );
    }
}
