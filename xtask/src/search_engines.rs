//! `cargo xtask check`, in the step "names": the search servers fvoci searched through
//! before its search moved into PostgreSQL.
//!
//! fvoci has one search: the database's, under the wall between organizations. The
//! search servers it once spoke to, and the prefix of one's settings, are named nowhere
//! in the files git tracks: not in the code, compose, CI, the documents or
//! `Cargo.lock`, so that no setting, service, client or promise of one comes back by
//! accident. This module alone names them, to refuse them. `openSearch` and
//! `onOpenSearch`, the code's words for opening the search dialog, name none.

use anyhow::{Context as _, Result};

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::names;

pub(crate) const GUARD: Guard = Guard {
    name: "names of the search servers fvoci left",
    switch: Switch::On,
    fix: "the search is the database's (crates/server/src/search): drop the engine, its \
          setting or the mention of it",
};

/// What is refused, in lowercase, matched whatever the case: the engines, and the
/// prefix of one's environment.
const NAMES: [&str; 4] = ["opensearch", "elasticsearch", "meilisearch", "meili_"];

/// The spellings of a refused name that are words of the code's own: the text before
/// the name, and the name as it is written.
const OWN_WORDS: [(&str, &str); 2] = [("", "openSearch"), ("on", "OpenSearch")];

/// This module, which names them to refuse them.
const THIS: &str = "xtask/src/search_engines.rs";

/// The guard's places in the repository.
///
/// # Errors
///
/// Fails if git cannot list the files or one cannot be read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    let root = workspace.root();
    let files = names::tracked_files(root)?;
    let mut places = Vec::new();
    for file in files.iter().filter(|file| file.as_str() != THIS) {
        let text =
            names::tracked_text(&root.join(file)).with_context(|| format!("reading {file}"))?;
        places.extend(find(file, &text));
    }
    Ok((format!("{} files", files.len()), places))
}

/// The lines of `text`, the file `file`, that name a search server it refuses: one
/// place a name a line.
pub(crate) fn find(file: &str, text: &str) -> Vec<Place> {
    let mut places = Vec::new();
    for (index, line) in text.lines().enumerate() {
        // ASCII letters alone change, so a place in the lowercase line is the same place
        // in the line, on the boundaries of its characters.
        let lower = line.to_ascii_lowercase();
        for name in NAMES {
            let named = lower
                .match_indices(name)
                .find(|(at, _)| !is_own_word(line, *at, name.len()));
            if let Some((at, _)) = named {
                let written = &line[at..at + name.len()];
                places.push(Place::new(file, index + 1, format!("names {written}")));
            }
        }
    }
    places
}

/// Whether the `len` bytes of `line` at `at` are one of [`OWN_WORDS`].
fn is_own_word(line: &str, at: usize, len: usize) -> bool {
    let (before, rest) = line.split_at(at);
    OWN_WORDS
        .iter()
        .any(|(prefix, word)| rest.get(..len) == Some(*word) && before.ends_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::assert_places;

    #[test]
    fn every_spelling_of_a_search_server_is_refused_and_the_code_word_is_not() {
        let found = find(
            "probe.md",
            "The OpenSearch service.\n\
             function openSearch() {}\n\
             FVOCI_X=1 MEILI_MASTER_KEY=2\n\
             an ELASTICSEARCH cluster and a Meilisearch index\n\
             opensearch.yml beside openSearch()\n\
             onOpenSearch={open} but not useOpenSearch\n\
             meiling is a name\n",
        );
        let shown: Vec<String> = found.iter().map(ToString::to_string).collect();
        assert_places(
            &shown,
            &[
                ("probe.md:1", "names OpenSearch"),
                ("probe.md:3", "names MEILI_"),
                ("probe.md:4", "names ELASTICSEARCH"),
                ("probe.md:4", "names Meilisearch"),
                ("probe.md:5", "names opensearch"),
                ("probe.md:6", "names OpenSearch"),
            ],
        );
    }

    #[test]
    fn a_file_without_them_has_no_place() {
        assert_eq!(
            find("a.rs", "fn open_search() {}\nlet search = Search::new();\n"),
            Vec::<Place>::new()
        );
    }
}
