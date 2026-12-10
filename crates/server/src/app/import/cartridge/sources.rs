//! The files of a cartridge a unit shows: the bundle's entries by path, the addresses its
//! HTML names resolved to them (`$IMS-CC-FILEBASE$` is the cartridge's `web_resources`),
//! and the files staged for the course, each once, its name a file's and its size within
//! the organization's largest file, or left out and counted.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use fvoci_model::CleanFilename;

use super::super::bundle::{BundleEntry, has_url_scheme, resolve_relative_bundle_path};
use super::super::markdown::{AssetResolver, ResolvedTarget};
use super::super::staged::{FileSource, StagedFile};
use super::super::xml_walk::{XmlRefusal, XmlStep, XmlWalk};
use crate::app::files::stored_extension;

/// The destination a unit's Markdown names a bundle file by: `cc-asset-<index>`.
const ASSET_PREFIX: &str = "cc-asset-";
/// What Canvas writes for the cartridge's folder of files in a page's addresses.
const FILE_BASE: &str = "$IMS-CC-FILEBASE$";
/// [`FILE_BASE`] as an exporter that escapes `$` writes it.
const FILE_BASE_ESCAPED: &str = "%24IMS-CC-FILEBASE%24";
/// The extensions of the files shown as images.
const IMAGE_EXTENSIONS: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif"];

/// The entries of the bundle by their path.
#[derive(Debug)]
pub(super) struct Entries {
    pub(super) list: Vec<BundleEntry>,
    by_path: HashMap<String, usize>,
}

impl Entries {
    pub(super) fn new(list: &[BundleEntry]) -> Self {
        let by_path = list
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.path.clone(), index))
            .collect();
        Self {
            list: list.to_vec(),
            by_path,
        }
    }

    /// The entry a manifest's `href` names, relative to the cartridge's root.
    pub(super) fn find(&self, href: &str) -> Option<usize> {
        let path = resolve_relative_bundle_path("", href)?;
        self.by_path.get(&path).copied()
    }

    /// The entry an address in a page of directory `dir` names, if it is a file of the
    /// bundle: read against the page, then the root, then `web_resources`.
    pub(super) fn find_from(&self, dir: &str, raw: &str) -> Option<usize> {
        let raw = raw.trim();
        if raw.is_empty() || has_url_scheme(raw) {
            return None;
        }
        if let Some(rest) = raw
            .strip_prefix(FILE_BASE)
            .or_else(|| raw.strip_prefix(FILE_BASE_ESCAPED))
        {
            let path = resolve_relative_bundle_path("web_resources", rest.trim_start_matches('/'))?;
            return self.by_path.get(&path).copied();
        }
        [dir, ""]
            .into_iter()
            .filter_map(|base| resolve_relative_bundle_path(base, raw))
            .find_map(|path| self.by_path.get(&path).copied())
    }

    /// The destination Markdown names entry `index` by.
    pub(super) fn destination(index: usize) -> String {
        format!("{ASSET_PREFIX}{index}")
    }
}

/// The directory of a bundle path (`a/b/c.html` is `a/b`).
pub(super) fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The last segment of a bundle path.
pub(super) fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether the file at `path` is shown as an image.
pub(crate) fn is_image(path: &str) -> bool {
    let ext = name_of(path).rsplit_once('.').map_or("", |(_, ext)| ext);
    IMAGE_EXTENSIONS
        .iter()
        .any(|known| ext.eq_ignore_ascii_case(known))
}

/// A local target for the reader's Markdown writer of a page in `dir`, recording the
/// entries it names in `named`.
pub(super) fn local_target<'a>(
    entries: &'a Entries,
    dir: &'a str,
    named: &'a RefCell<BTreeSet<usize>>,
) -> impl Fn(&str) -> Option<String> + 'a {
    move |raw: &str| {
        let index = entries.find_from(dir, raw)?;
        named.borrow_mut().insert(index);
        Some(Entries::destination(index))
    }
}

/// The files staged for the course, each entry once.
#[derive(Debug, Default)]
pub(super) struct StagedAssets {
    pub(super) files: Vec<StagedFile>,
    placeholders: HashMap<usize, Option<String>>,
    /// Files left out: a name no file may have, or past the largest file.
    pub(super) left_out: Vec<(String, &'static str)>,
}

/// Resolves a unit's Markdown destinations to the files staged for its course.
pub(super) struct AssetsResolver<'a> {
    pub(super) entries: &'a Entries,
    pub(super) assets: &'a mut StagedAssets,
    pub(super) max_file_bytes: u64,
}

impl AssetsResolver<'_> {
    fn staged(&mut self, dest: &str) -> Option<(String, bool)> {
        let index: usize = dest.trim().strip_prefix(ASSET_PREFIX)?.parse().ok()?;
        let entries = self.entries;
        let entry = entries.list.get(index)?;
        let placeholder = if let Some(known) = self.assets.placeholders.get(&index) {
            known.clone()
        } else {
            let placeholder = self.stage(index, entry);
            self.assets.placeholders.insert(index, placeholder.clone());
            placeholder
        }?;
        Some((placeholder, is_image(&entry.path)))
    }

    fn stage(&mut self, index: usize, entry: &BundleEntry) -> Option<String> {
        let name = name_of(&entry.path).to_owned();
        if CleanFilename::parse(&name).is_err() {
            self.assets
                .left_out
                .push((entry.path.clone(), "its name is not one a file may have"));
            return None;
        }
        if entry.unpacked_bytes > self.max_file_bytes {
            self.assets
                .left_out
                .push((entry.path.clone(), "it is larger than the largest file"));
            return None;
        }
        let placeholder = format!("asset{:05}{}", index + 1, stored_extension(&name));
        self.assets.files.push(StagedFile {
            placeholder: placeholder.clone(),
            original_name: name,
            source: FileSource::Entry(entry.clone()),
        });
        Some(placeholder)
    }
}

impl AssetResolver for AssetsResolver<'_> {
    fn resolve_image(&mut self, dest: &str) -> ResolvedTarget {
        if has_url_scheme(dest.trim()) {
            return ResolvedTarget::ExternalUrl;
        }
        match self.staged(dest) {
            Some((file_id, true)) => ResolvedTarget::LocalImage { file_id },
            Some((file_id, false)) => ResolvedTarget::LocalFile { file_id },
            None => ResolvedTarget::MissingLocal,
        }
    }

    fn resolve_link(&mut self, dest: &str) -> ResolvedTarget {
        if has_url_scheme(dest.trim()) {
            return ResolvedTarget::ExternalUrl;
        }
        match self.staged(dest) {
            Some((file_id, _)) => ResolvedTarget::LocalFile { file_id },
            None => ResolvedTarget::MissingLocal,
        }
    }
}

/// A web link (`imswl`) or a discussion topic (`imsdt`): its title, its address or its
/// text (HTML), and the files a topic attaches.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct LinkOrTopic {
    pub(super) title: String,
    pub(super) url: Option<String>,
    pub(super) text_html: String,
    pub(super) attachments: Vec<String>,
}

/// Reads a web link's or a discussion topic's XML.
pub(super) fn read_link_or_topic(bytes: &[u8]) -> Result<LinkOrTopic, XmlRefusal> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut walk = XmlWalk::new(bytes, 16);
    let mut read = LinkOrTopic::default();
    loop {
        match walk.next_step()? {
            XmlStep::Open(element) if walk.depth() == 2 && element.name == "title" => {
                walk.text_of_open(500)?.trim().clone_into(&mut read.title);
            }
            XmlStep::Open(element) if walk.depth() == 2 && element.name == "text" => {
                read.text_html = walk.text_of_open(1_000_000)?;
            }
            XmlStep::Open(element) if element.name == "url" => {
                read.url = element.attribute("href").map(str::to_owned);
            }
            XmlStep::Open(element) if element.name == "attachment" => {
                if read.attachments.len() < 100
                    && let Some(href) = element.attribute("href")
                {
                    read.attachments.push(href.to_owned());
                }
            }
            XmlStep::End => return Ok(read),
            XmlStep::Open(_) | XmlStep::Close | XmlStep::Text(_) => {}
        }
    }
}

/// `text` escaped as the text of HTML.
pub(super) fn escape_html(text: &str) -> String {
    quick_xml::escape::escape(text).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_and_a_topic_are_read_with_their_attachments() {
        let link = br#"<webLink xmlns="http://www.imsglobal.org/xsd/imsccv1p1/imswl_v1p1"><title>PostgreSQL docs</title><url href="https://www.postgresql.org/docs/" target="_iframe"/></webLink>"#;
        let read = read_link_or_topic(link).expect("a link");
        assert_eq!(read.title, "PostgreSQL docs");
        assert_eq!(
            read.url.as_deref(),
            Some("https://www.postgresql.org/docs/")
        );
        let topic = br#"<topic><title>Week 1</title><text texttype="text/html">&lt;p&gt;Say hello&lt;/p&gt;</text><attachments><attachment href="web_resources/a.pdf"/></attachments></topic>"#;
        let read = read_link_or_topic(topic).expect("a topic");
        assert_eq!(read.text_html, "<p>Say hello</p>");
        assert_eq!(read.attachments, ["web_resources/a.pdf"]);
    }

    #[test]
    fn images_are_told_by_their_extension() {
        assert!(is_image("web_resources/ER Diagram.PNG"));
        assert!(!is_image("web_resources/syllabus.pdf"));
        assert_eq!(dir_of("wiki_content/notes.html"), "wiki_content");
        assert_eq!(name_of("wiki_content/notes.html"), "notes.html");
    }
}
