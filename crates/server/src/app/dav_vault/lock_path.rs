//! The one rule by which a path of the vault becomes the key its write locks are kept
//! under ([`LockPath`]).
//!
//! Two users may see one container under different folder names, and one name may be two
//! containers', so a lock is kept under the container's identifier. The runtime compares
//! keys as text (`<key>/…` is inside `<key>`), and [`LockPath::key`] spells them.

use fvoci_model::ContainerKind;

use super::VaultWorkspace;
use super::parse::strip_md_ext;
use super::scratch::classify_scratch;
use super::tree::{ContainerTree, VaultContainerEntry};

pub(crate) const CONTAINER_PREFIX: &str = "c:";
const UNOWNED_PREFIX: &str = "s:";

/// What a write lock is kept under, whoever asks and by whatever name they see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LockPath {
    /// The root of the vault (key: empty).
    Root,
    /// A path inside no container the caller sees: root-level scratch, or a name that
    /// nothing has yet, such as the target of `MKCOL /New` (key: `s:<path>`).
    Unowned(String),
    /// A container, or with `rest` what is inside it (key: `c:<id>` or `c:<id>/<rest>`).
    Container { id: String, rest: Vec<String> },
}

/// Whether `segments` lie under dot metadata at the root of the vault (`.obsidian/…`),
/// which is the caller's own scratch and is never looked for among the containers.
#[must_use]
pub(crate) fn is_root_metadata(segments: &[String]) -> bool {
    segments
        .first()
        .is_some_and(|first| first.starts_with('.') && classify_scratch(&segments[..1]).is_some())
}

/// The half of a Wiki page a request names. A page shows as a note, and with pages below
/// it as a folder too (`Guide.md` and `Guide/`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageHalf {
    Note,
    Folder,
}

impl PageHalf {
    /// The name of the other half of the page whose this half is called `leaf`.
    #[must_use]
    pub(super) fn other_name(self, leaf: &str) -> String {
        match self {
            Self::Note => strip_md_ext(leaf).to_owned(),
            Self::Folder => format!("{leaf}.md"),
        }
    }
}

impl LockPath {
    /// The key of `segments`, whose first names `container` for the caller, if it names
    /// one. A note may go by a second name ([`VaultWorkspace::lock_path_of`]).
    pub(crate) fn resolve(segments: &[String], container: Option<&VaultContainerEntry>) -> Self {
        let Some((_, rest)) = segments.split_first() else {
            return Self::Root;
        };
        match container {
            Some(entry) if !is_root_metadata(segments) => Self::inside(&entry.container.id, rest),
            _ => Self::Unowned(segments.join("/")),
        }
    }

    /// The key of `rest` inside the container `container_id`, or of the container itself.
    pub(crate) fn inside(container_id: &str, rest: &[String]) -> Self {
        Self::Container {
            id: container_id.to_owned(),
            rest: rest.to_vec(),
        }
    }

    /// The text the runtime keeps and compares.
    pub(crate) fn key(&self) -> String {
        match self {
            Self::Root => String::new(),
            Self::Unowned(path) => format!("{UNOWNED_PREFIX}{path}"),
            Self::Container { id, rest } => std::iter::once(format!("{CONTAINER_PREFIX}{id}"))
                .chain(rest.iter().cloned())
                .collect::<Vec<_>>()
                .join("/"),
        }
    }

    /// The path a key of [`LockPath::key`] was made from; `None` for any other text.
    pub(crate) fn from_key(key: &str) -> Option<Self> {
        if key.is_empty() {
            return Some(Self::Root);
        }
        if let Some(path) = key.strip_prefix(UNOWNED_PREFIX) {
            return Some(Self::Unowned(path.to_owned()));
        }
        let mut parts = key.strip_prefix(CONTAINER_PREFIX)?.split('/');
        Some(Self::Container {
            id: parts.next()?.to_owned(),
            rest: parts.map(str::to_owned).collect(),
        })
    }

    /// The other half of the Wiki page this names (`Guide/` for `Guide.md`): what trashes
    /// or renames one half takes the other along, and a lock inside `Guide/` is no lock on
    /// or below `Guide.md`.
    ///
    /// Goes by the name alone, not by what a loaded tree shows: a page may be given its
    /// first child, and that a lock, after the tree was loaded. `None` outside a Wiki,
    /// where a note and a folder are never one item.
    #[must_use]
    pub(crate) fn other_half(&self, kind: ContainerKind, named: PageHalf) -> Option<Self> {
        let Self::Container { id, rest } = self else {
            return None;
        };
        if kind != ContainerKind::Wiki {
            return None;
        }
        let (leaf, parent) = rest.split_last()?;
        Some(Self::inside(
            id,
            &[parent, &[named.other_name(leaf)]].concat(),
        ))
    }

    /// This and, for a Wiki page, its [`Self::other_half`].
    #[must_use]
    pub(crate) fn with_other_half(&self, kind: ContainerKind, named: PageHalf) -> Vec<Self> {
        std::iter::once(self.clone())
            .chain(self.other_half(kind, named))
            .collect()
    }
}

impl VaultWorkspace {
    /// The lock key of `rel` inside `tree`: a note has the one of the path it is listed at,
    /// also when the caller names it by the path their own `PUT` gave it
    /// ([`Self::find_note`]). Two names of one note would else hold two exclusive locks.
    pub(crate) fn lock_path_of(&self, tree: &ContainerTree, rel: &[String]) -> LockPath {
        let listed = match self.find_note(tree, rel) {
            Some(note) if tree.find_folder(rel).is_none() => &note.rel_path,
            _ => rel,
        };
        LockPath::inside(&tree.container.id, listed)
    }
}

#[cfg(test)]
mod tests {
    use fvoci_model::Container;

    use super::*;

    fn segments(path: &str) -> Vec<String> {
        path.split('/')
            .filter(|segment| !segment.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn container(id: &str, folder_name: &str) -> VaultContainerEntry {
        VaultContainerEntry {
            container: Container {
                id: id.to_owned(),
                ..Container::default()
            },
            folder_name: folder_name.to_owned(),
        }
    }

    #[test]
    fn a_path_has_one_key_whatever_container_the_caller_found() {
        let wiki = container("w1", "Projects (2)");
        for (path, found, key) in [
            ("", None, ""),
            (".obsidian/app.json", None, "s:.obsidian/app.json"),
            // Dot metadata at the root is scratch even beside a container of its name.
            (".obsidian/app.json", Some(&wiki), "s:.obsidian/app.json"),
            ("draft.tmp", None, "s:draft.tmp"),
            ("New", None, "s:New"),
            ("Projects (2)", Some(&wiki), "c:w1"),
            ("Projects (2)/Guide/A.md", Some(&wiki), "c:w1/Guide/A.md"),
            ("Projects (2)/.A.md.tmp", Some(&wiki), "c:w1/.A.md.tmp"),
        ] {
            let resolved = LockPath::resolve(&segments(path), found);
            assert_eq!(resolved.key(), key, "{path}");
            assert_eq!(LockPath::from_key(key), Some(resolved), "{path} back");
        }
        assert_eq!(LockPath::from_key("Wiki/A.md"), None, "no key of ours");
    }

    #[test]
    fn the_halves_of_a_wiki_page_name_each_other() {
        let at = |path: &str| LockPath::inside("w1", &segments(path));
        let wiki = ContainerKind::Wiki;
        for (note, folder) in [("Guide.md", "Guide"), ("A/B.c.md", "A/B.c")] {
            let (note, folder) = (at(note), at(folder));
            assert_eq!(note.other_half(wiki, PageHalf::Note), Some(folder.clone()));
            assert_eq!(folder.other_half(wiki, PageHalf::Folder), Some(note));
        }
        // A page may be called `A.md`: its folder is that, its note `A.md.md`.
        let half = at("A.md").other_half(wiki, PageHalf::Folder);
        assert_eq!(half, Some(at("A.md.md")));
        assert_eq!(at("").other_half(wiki, PageHalf::Folder), None, "the wiki");
        let course = at("Intro.md").other_half(ContainerKind::Course, PageHalf::Note);
        assert_eq!(
            course, None,
            "a unit and a chapter of one name are two items"
        );
    }
}
