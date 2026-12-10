//! What a page's links and images lead to: other pages of the export, by their new
//! identifiers, and its attachments, each staged once as a file of the wiki under a
//! placeholder its body names it by ([`StagedFile`]).

use std::collections::{HashMap, HashSet};

use crate::app::files::stored_extension;
use crate::app::import::bundle::{
    BundleEntry, has_url_scheme, percent_decode_utf8, resolve_relative_bundle_path,
};
use crate::app::import::markdown::{AssetResolver, ResolvedTarget};
use crate::app::import::staged::{FileSource, StagedFile};

use super::emit::Targets;
use super::sources::{SourceAttachment, is_attachment_path, page_path};

/// The extensions of files shown as images.
const IMAGE_EXTENSIONS: [&str; 9] = [
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "avif",
];

/// The pages of the export by what links name them by.
#[derive(Debug, Default)]
pub(crate) struct PageIndex {
    /// By title, the first page of each.
    pub(crate) by_title: HashMap<String, String>,
    /// By key: an identifier (XML) or a path (files).
    pub(crate) by_key: HashMap<String, String>,
    /// Every new identifier.
    pub(crate) ids: HashSet<String>,
}

/// The files of a wiki staged so far.
#[derive(Debug, Default)]
pub(crate) struct Staged {
    pub(crate) files: Vec<StagedFile>,
    /// The placeholder of each entry staged, by its path.
    by_path: HashMap<String, String>,
    /// Whether each placeholder is of an image.
    images: HashMap<String, bool>,
}

impl Staged {
    /// The placeholder of `entry`, staged as `name` if it is not yet.
    pub(crate) fn stage(&mut self, entry: &BundleEntry, name: &str) -> String {
        if let Some(placeholder) = self.by_path.get(&entry.path) {
            return placeholder.clone();
        }
        let extension = stored_extension(name);
        let placeholder = format!("asset{:05}{extension}", self.files.len() + 1);
        self.files.push(StagedFile {
            placeholder: placeholder.clone(),
            original_name: name.to_owned(),
            source: FileSource::Entry(entry.clone()),
        });
        self.by_path.insert(entry.path.clone(), placeholder.clone());
        self.images.insert(placeholder.clone(), is_image(name));
        placeholder
    }

    /// Whether `entry` is staged.
    pub(crate) fn has(&self, entry: &BundleEntry) -> bool {
        self.by_path.contains_key(&entry.path)
    }
}

fn is_image(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        IMAGE_EXTENSIONS
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

/// The links of one page: [`Targets`] as the page is written as Markdown, then
/// [`AssetResolver`] as that Markdown is read.
pub(crate) struct PageLinks<'a> {
    pub(crate) pages: &'a PageIndex,
    pub(crate) entries: &'a HashMap<String, BundleEntry>,
    pub(crate) attachments: &'a [SourceAttachment],
    /// The names of attachments by their paths, as the page's links show them.
    pub(crate) names: HashMap<String, String>,
    pub(crate) base_dir: &'a str,
    pub(crate) staged: &'a mut Staged,
    /// Whether the page was Markdown: its links are paths of the export.
    pub(crate) markdown: bool,
}

impl PageLinks<'_> {
    fn entry_at(&self, href: &str) -> Option<BundleEntry> {
        let href = href.split(['#', '?']).next()?.trim();
        let path = resolve_relative_bundle_path(self.base_dir, href)?;
        self.entries.get(&path).cloned()
    }

    fn name_of(&self, entry: &BundleEntry) -> String {
        self.names.get(&entry.path).cloned().unwrap_or_else(|| {
            entry
                .path
                .rsplit('/')
                .next()
                .unwrap_or(&entry.path)
                .to_owned()
        })
    }

    /// A Markdown page's link to a path of the export.
    fn local(&mut self, dest: &str) -> ResolvedTarget {
        if let Some(path) = page_path(self.base_dir, dest)
            && let Some(id) = self.pages.by_key.get(&path)
        {
            return ResolvedTarget::InternalReference {
                block_id: id.clone(),
            };
        }
        let Some(entry) = self.entry_at(dest) else {
            return ResolvedTarget::MissingLocal;
        };
        let name = self.name_of(&entry);
        let file_id = self.staged.stage(&entry, &name);
        if is_image(&name) {
            ResolvedTarget::LocalImage { file_id }
        } else {
            ResolvedTarget::LocalFile { file_id }
        }
    }

    fn resolve(&mut self, dest: &str) -> ResolvedTarget {
        let dest = dest.trim();
        // The placeholders of files are written by the writer of storage and HTML pages;
        // a Markdown page's links are paths of the export, also one named as one is.
        if self.markdown {
            return if has_url_scheme(dest) {
                ResolvedTarget::ExternalUrl
            } else {
                self.local(dest)
            };
        }
        if let Some(&shows_image) = self.staged.images.get(dest) {
            let file_id = dest.to_owned();
            return if shows_image {
                ResolvedTarget::LocalImage { file_id }
            } else {
                ResolvedTarget::LocalFile { file_id }
            };
        }
        if has_url_scheme(dest) {
            return ResolvedTarget::ExternalUrl;
        }
        ResolvedTarget::MissingLocal
    }
}

impl Targets for PageLinks<'_> {
    fn page_by_title(&self, title: &str) -> Option<String> {
        self.pages.by_title.get(title.trim()).cloned()
    }

    fn page_by_href(&self, href: &str) -> Option<String> {
        if let Some(path) = page_path(self.base_dir, href)
            && let Some(id) = self.pages.by_key.get(&path)
        {
            return Some(id.clone());
        }
        // An address of the site: `…/pages/<id>/…` or `…?pageId=<id>`.
        let decoded = percent_decode_utf8(href).unwrap_or_else(|| href.to_owned());
        let id = decoded
            .split_once("/pages/")
            .map(|(_, rest)| rest)
            .or_else(|| decoded.split_once("pageId=").map(|(_, rest)| rest))?;
        let id: String = id.chars().take_while(char::is_ascii_digit).collect();
        self.pages.by_key.get(&id).cloned()
    }

    fn attachment_by_name(&mut self, name: &str) -> Option<String> {
        let found = self
            .attachments
            .iter()
            .find(|attachment| attachment.name == name)
            .or_else(|| {
                self.attachments
                    .iter()
                    .find(|attachment| attachment.name.eq_ignore_ascii_case(name))
            })?
            .clone();
        Some(self.staged.stage(&found.entry, &found.name))
    }

    fn attachment_by_href(&mut self, href: &str) -> Option<String> {
        let entry = self
            .entry_at(href)
            .filter(|entry| is_attachment_path(&entry.path))?;
        let name = self.name_of(&entry);
        Some(self.staged.stage(&entry, &name))
    }
}

impl AssetResolver for PageLinks<'_> {
    fn resolve_image(&mut self, dest: &str) -> ResolvedTarget {
        self.resolve(dest)
    }

    fn resolve_link(&mut self, dest: &str) -> ResolvedTarget {
        self.resolve(dest)
    }

    fn resolve_wikilink(&mut self, dest: &str) -> ResolvedTarget {
        let dest = dest.trim();
        if self.pages.ids.contains(dest) {
            return ResolvedTarget::InternalReference {
                block_id: dest.to_owned(),
            };
        }
        match self.pages.by_title.get(dest) {
            Some(id) if self.markdown => ResolvedTarget::InternalReference {
                block_id: id.clone(),
            },
            _ => ResolvedTarget::MissingLocal,
        }
    }
}
