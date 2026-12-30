//! The dependencies a manifest declares, and the ones of the server that no layer and no
//! list places.

use std::path::Path;

use anyhow::{Context as _, Result};

use super::{CRATES, NO_LAYER, layer_of};
use crate::files;

/// The dependencies of the crates of [`CRATES`] that nobody has placed: neither claimed
/// by a layer nor in [`NO_LAYER`]. Dependencies of the tests alone are not looked at.
pub(super) fn undecided_dependencies(root: &Path) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    for (_, directory) in CRATES {
        let manifest = Path::new(directory).with_file_name("Cargo.toml");
        let text = std::fs::read_to_string(root.join(&manifest))
            .with_context(|| format!("reading {}", manifest.display()))?;
        for name in dependencies(&text) {
            if layer_of(&name).is_none() && !NO_LAYER.contains(&name.as_str()) {
                problems.push(format!(
                    "{}: the dependency {name} is in no layer: claim it for a layer or add it \
                     to NO_LAYER, in xtask/src/layers.rs",
                    files::shown_path(root, &root.join(&manifest))
                ));
            }
        }
    }
    Ok(problems)
}

/// The names of a manifest's dependencies, as paths write them (`tower_http`): those
/// under `[dependencies]` and under `[target.'cfg(…)'.dependencies]`, and each with a
/// table of its own (`[dependencies.tokio]`). Those of the tests and the build are not.
pub(super) fn dependencies(manifest: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut listing = false;
    for line in manifest.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[') {
            let table = Table::of(header.trim_end_matches(']').trim());
            listing = table == Table::Dependencies;
            if let Table::Dependency(name) = table {
                names.push(name);
            }
        } else if listing && line.starts_with(|first: char| first.is_ascii_alphanumeric()) {
            // A dependency's line, not a comment or a line of a list it spreads over.
            names.extend(line.split(['=', '.', ' ']).next());
        }
    }
    names
        .into_iter()
        .map(|name| name.replace('-', "_"))
        .collect()
}

/// A table of a manifest, as [`dependencies`] reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Table<'manifest> {
    /// The crate's dependencies, for every platform or one.
    Dependencies,
    /// One of them, with a table of its own.
    Dependency(&'manifest str),
    /// Anything else, those of the tests and the build among them.
    Other,
}

impl<'manifest> Table<'manifest> {
    /// The table whose header is `header`, without its brackets.
    fn of(header: &'manifest str) -> Self {
        let table = match header.strip_prefix("target.") {
            // A platform's `cfg(…)`, then `.dependencies` and perhaps a dependency's name.
            Some(platform) => match platform.find(".dependencies") {
                Some(at) => &platform[at + 1..],
                None => return Self::Other,
            },
            None => header,
        };
        match table.strip_prefix("dependencies") {
            Some("") => Self::Dependencies,
            Some(name) => name.strip_prefix('.').map_or(Self::Other, Self::Dependency),
            None => Self::Other,
        }
    }
}
