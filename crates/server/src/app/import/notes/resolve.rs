//! What the links and images of a note reach: the files of its export (an entry of the
//! bundle, or an attachment a reader staged itself, as an `.enex` holds them) and the
//! other notes, by path or by the title `[[links]]` name. Nothing outside the export is
//! reached: an address with a scheme is a link, never fetched.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use fvoci_model::is_id;
use unicode_normalization::UnicodeNormalization as _;

use super::super::bundle::{BundleEntry, has_url_scheme, resolve_relative_bundle_path};
use super::super::markdown::{AssetResolver, ResolvedTarget};
use super::super::staged::{FileSource, StagedFile};
use crate::app::files::stored_extension;

/// File extensions shown as images rather than offered as files.
const IMAGE_EXTENSIONS: [&str; 10] = [
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "avif", "heic",
];

/// The files of an export that its notes may show.
#[derive(Debug, Default)]
pub(super) struct Assets {
    /// Entries of the bundle by their path.
    by_path: HashMap<String, BundleEntry>,
    /// Entries by the last segment of their path, the first in path order.
    by_name: HashMap<String, (String, BundleEntry)>,
    /// Files a reader staged itself, by their placeholder, and how each is shown.
    staged: HashMap<String, (StagedFile, Shown)>,
}

impl Assets {
    /// Offers `entry` to the notes, by its path and by its name.
    pub(super) fn offer(&mut self, entry: &BundleEntry) {
        let name = entry.path.rsplit('/').next().unwrap_or(&entry.path);
        self.by_name
            .entry(name.to_owned())
            .or_insert_with(|| (entry.path.clone(), entry.clone()));
        self.by_path.insert(entry.path.clone(), entry.clone());
    }

    /// Offers a file a reader staged itself, under its placeholder.
    pub(super) fn stage(&mut self, file: StagedFile, shown: Shown) {
        self.staged.insert(file.placeholder.clone(), (file, shown));
    }

    /// The entry at `path`, if the bundle has one.
    pub(super) fn entry(&self, path: &str) -> Option<&BundleEntry> {
        self.by_path.get(path)
    }
}

/// The pages notes become, by what reaches them: a title or another name in a `[[link]]`,
/// the path of the note in the bundle, or the page's identifier itself.
#[derive(Debug, Default)]
pub(super) struct Titles {
    by_key: HashMap<String, String>,
    by_path: HashMap<String, String>,
    ids: HashSet<String>,
}

impl Titles {
    /// Names the page `id` by `name`, unless an earlier page has that name.
    pub(super) fn name(&mut self, name: &str, id: &str) {
        let key = title_key(name);
        if !key.is_empty() {
            self.by_key.entry(key).or_insert_with(|| id.to_owned());
        }
        self.ids.insert(id.to_owned());
    }

    /// Says that the note at `path` in the bundle is the page `id`.
    pub(super) fn place(&mut self, path: &str, id: &str) {
        self.by_path.insert(path.to_owned(), id.to_owned());
    }

    /// The page a `[[link]]` to `name` reaches.
    pub(super) fn find<'s>(&'s self, name: &'s str) -> Option<&'s str> {
        if self.ids.contains(name) {
            return Some(name);
        }
        self.by_key.get(&title_key(name)).map(String::as_str)
    }
}

/// The files the notes show, staged for the wiki, each once.
#[derive(Debug, Default)]
pub(super) struct Shelf {
    pub(super) files: Vec<StagedFile>,
    /// The placeholder of each file staged, by its path or a reader's placeholder.
    placed: HashMap<String, String>,
}

impl Shelf {
    /// How many files are staged, to [`Shelf::rewind`] to.
    pub(super) fn mark(&self) -> usize {
        self.files.len()
    }

    /// Unstages the files staged since `mark`, for a body that is made again.
    pub(super) fn rewind(&mut self, mark: usize) {
        for file in self.files.drain(mark..) {
            self.placed
                .retain(|_, placeholder| *placeholder != file.placeholder);
        }
    }

    fn entry_placeholder(&mut self, path: &str, entry: &BundleEntry) -> String {
        if let Some(placeholder) = self.placed.get(path) {
            return placeholder.clone();
        }
        let name = path.rsplit('/').next().unwrap_or(path).to_owned();
        let placeholder = format!(
            "asset{:05}{}",
            self.files.len() + 1,
            stored_extension(&name)
        );
        self.files.push(StagedFile {
            placeholder: placeholder.clone(),
            original_name: name,
            source: FileSource::Entry(entry.clone()),
        });
        self.placed.insert(path.to_owned(), placeholder.clone());
        placeholder
    }

    fn staged_placeholder(&mut self, file: &StagedFile) -> String {
        if !self.placed.contains_key(&file.placeholder) {
            self.files.push(file.clone());
            self.placed
                .insert(file.placeholder.clone(), file.placeholder.clone());
        }
        file.placeholder.clone()
    }
}

/// Resolves the targets of one note's Markdown, read against `base_dir`.
pub(super) struct NoteResolver<'a> {
    pub(super) base_dir: &'a str,
    pub(super) assets: &'a Assets,
    pub(super) titles: &'a Titles,
    pub(super) shelf: &'a mut Shelf,
}

impl NoteResolver<'_> {
    fn local(&mut self, raw: &str) -> Option<ResolvedTarget> {
        let target = raw.trim();
        if let Some((file, shown)) = self.assets.staged.get(target) {
            let file_id = self.shelf.staged_placeholder(file);
            return Some(local_target(file_id, *shown));
        }
        let path = resolve_relative_bundle_path(self.base_dir, target)
            .filter(|path| self.assets.by_path.contains_key(path))
            .or_else(|| resolve_relative_bundle_path("", target))
            .filter(|path| self.assets.by_path.contains_key(path));
        let (path, entry) = if let Some(path) = path {
            let entry = self.assets.by_path.get(&path)?;
            (path, entry)
        } else {
            let decoded = resolve_relative_bundle_path("", target)?;
            let name = decoded.rsplit('/').next().unwrap_or(&decoded);
            let (path, entry) = self.assets.by_name.get(name)?;
            (path.clone(), entry)
        };
        let file_id = self.shelf.entry_placeholder(&path, entry);
        Some(local_target(file_id, Shown::of_path(&path)))
    }
}

impl AssetResolver for NoteResolver<'_> {
    fn resolve_image(&mut self, dest: &str) -> ResolvedTarget {
        if has_url_scheme(dest.trim()) {
            return ResolvedTarget::ExternalUrl;
        }
        self.local(dest).unwrap_or(ResolvedTarget::MissingLocal)
    }

    fn resolve_link(&mut self, dest: &str) -> ResolvedTarget {
        let dest = dest.trim();
        if is_id(dest) && self.titles.ids.contains(dest) {
            return ResolvedTarget::InternalReference {
                block_id: dest.to_owned(),
            };
        }
        if has_url_scheme(dest) {
            return ResolvedTarget::ExternalUrl;
        }
        if let Some(path) = resolve_relative_bundle_path(self.base_dir, dest)
            && let Some(id) = self.titles.by_path.get(&path)
        {
            return ResolvedTarget::InternalReference {
                block_id: id.clone(),
            };
        }
        self.local(dest).unwrap_or(ResolvedTarget::MissingLocal)
    }

    fn resolve_wikilink(&mut self, dest: &str) -> ResolvedTarget {
        let target = dest
            .trim()
            .split(['#', '^'])
            .next()
            .unwrap_or_default()
            .trim();
        if target.is_empty() || target.contains('\0') {
            return ResolvedTarget::MissingLocal;
        }
        if let Some(id) = self.titles.find(target) {
            return ResolvedTarget::InternalReference {
                block_id: id.to_owned(),
            };
        }
        self.local(target).unwrap_or(ResolvedTarget::MissingLocal)
    }
}

/// How a file of a note is shown: as an image, or as a file to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shown {
    Image,
    File,
}

impl Shown {
    /// How the file at `path` is shown, by its extension.
    pub(super) fn of_path(path: &str) -> Self {
        if is_image_path(path) {
            Self::Image
        } else {
            Self::File
        }
    }
}

const fn local_target(file_id: String, shown: Shown) -> ResolvedTarget {
    match shown {
        Shown::Image => ResolvedTarget::LocalImage { file_id },
        Shown::File => ResolvedTarget::LocalFile { file_id },
    }
}

/// Whether the file at `path` is shown as an image, by its extension.
pub(super) fn is_image_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|ext| {
            IMAGE_EXTENSIONS
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

/// What a title is looked up by: in NFC, in small letters, its runs of spaces one space.
pub(super) fn title_key(title: &str) -> String {
    let lowered: String = title.nfc().flat_map(char::to_lowercase).collect();
    lowered.split_whitespace().collect::<Vec<_>>().join(" ")
}
