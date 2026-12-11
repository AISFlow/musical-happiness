//! The manifest of a Common Cartridge (`imsmanifest.xml`): its title, the outline of its
//! first organization and its resources, read through the bounded [`XmlWalk`] (no
//! document type, a depth of [`MAX_DEPTH`]). The outline is kept flat, each item with
//! its depth, so nothing that walks it later recurses either.

use std::collections::HashMap;

use super::super::xml_walk::{XmlElement, XmlRefusal, XmlStep, XmlWalk};

/// The most bytes of a manifest read.
pub(super) const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;
/// The deepest elements of a manifest nest.
const MAX_DEPTH: usize = 64;
/// The most items of an organization kept; the rest are counted.
const MAX_ITEMS: usize = 4_000;
/// The most resources kept; the rest are counted.
const MAX_RESOURCES: usize = 10_000;
/// The most files and dependencies of one resource kept.
const MAX_REFERENCES: usize = 1_000;
/// The most characters of a title read.
const MAX_TITLE_CHARS: usize = 500;

/// An item of the organization's outline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OrgItem {
    /// How deep it is below the organization: 1 for an item of its own.
    pub(super) depth: usize,
    pub(super) title: String,
    /// The identifier of the resource it shows, if any.
    pub(super) resource: Option<String>,
}

/// A resource of the cartridge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Resource {
    /// Its `type` (`webcontent`, `imsqti_xmlv1p2/imscc_xmlv1p1/assessment`, …).
    pub(super) kind: String,
    /// The file it opens on, if it names one.
    pub(super) href: Option<String>,
    /// The files it is made of, as the manifest names them.
    pub(super) files: Vec<String>,
    /// The identifiers of the resources it depends on.
    pub(super) dependencies: Vec<String>,
}

/// What a manifest says of its cartridge.
#[derive(Debug, Default)]
pub(super) struct Manifest {
    pub(super) title: Option<String>,
    pub(super) items: Vec<OrgItem>,
    pub(super) resources: HashMap<String, Resource>,
    /// Items and resources past the caps, left out.
    pub(super) left_out: usize,
}

/// Why a manifest was not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(super) enum ManifestError {
    #[error("imsmanifest.xml is not a manifest (its root element is not <manifest>)")]
    NotManifest,
    #[error("imsmanifest.xml: {0}")]
    Xml(#[from] XmlRefusal),
}

/// Reads a manifest.
pub(super) fn read_manifest(bytes: &[u8]) -> Result<Manifest, ManifestError> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut walk = XmlWalk::new(bytes, MAX_DEPTH);
    let mut reading = Reading::default();
    let mut rooted = false;
    loop {
        match walk.next_step()? {
            XmlStep::Open(element) => {
                rooted = true;
                if reading.path.is_empty() && element.name != "manifest" {
                    return Err(ManifestError::NotManifest);
                }
                if reading.wants_text(&element) {
                    let text = walk.text_of_open(MAX_TITLE_CHARS)?;
                    reading.take_text(&element.name, text.trim());
                } else {
                    reading.open(element);
                }
            }
            XmlStep::Close => reading.close(),
            XmlStep::Text(_) => {}
            XmlStep::End if rooted => return Ok(reading.manifest),
            XmlStep::End => return Err(ManifestError::NotManifest),
        }
    }
}

#[derive(Debug, Default)]
struct Reading {
    manifest: Manifest,
    path: Vec<String>,
    /// The items of the organization open, innermost last (indices into `items`).
    open_items: Vec<Option<usize>>,
    /// Whether the first organization was read to its end.
    organization_done: bool,
    resource: Option<(String, Resource)>,
}

impl Reading {
    fn parent(&self) -> &str {
        self.path.last().map_or("", String::as_str)
    }

    fn within_first_organization(&self) -> bool {
        !self.organization_done && self.path.iter().any(|name| name == "organization")
    }

    /// Whether the element opening is one whose text is read whole: the cartridge's
    /// title (a `string` of the `title` of `general`) or an item's `title`.
    fn wants_text(&self, element: &XmlElement) -> bool {
        match element.name.as_str() {
            "string" => {
                self.manifest.title.is_none()
                    && self.parent() == "title"
                    && self
                        .path
                        .iter()
                        .rev()
                        .nth(1)
                        .is_some_and(|g| g == "general")
            }
            "title" => self.parent() == "item" && self.within_first_organization(),
            _ => false,
        }
    }

    fn take_text(&mut self, name: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        if name == "string" {
            self.manifest.title = Some(text.to_owned());
        } else if let Some(Some(index)) = self.open_items.last()
            && let Some(item) = self.manifest.items.get_mut(*index)
        {
            text.clone_into(&mut item.title);
        }
    }

    fn open(&mut self, element: XmlElement) {
        match element.name.as_str() {
            "item" if self.within_first_organization() => {
                let depth = self.open_items.len() + 1;
                let index = if self.manifest.items.len() < MAX_ITEMS {
                    self.manifest.items.push(OrgItem {
                        depth,
                        title: String::new(),
                        resource: element.attribute("identifierref").map(str::to_owned),
                    });
                    Some(self.manifest.items.len() - 1)
                } else {
                    self.manifest.left_out += 1;
                    None
                };
                self.open_items.push(index);
            }
            "resource" if self.parent() == "resources" => {
                let identifier = element.attribute("identifier").unwrap_or_default();
                self.resource = Some((
                    identifier.to_owned(),
                    Resource {
                        kind: element.attribute("type").unwrap_or_default().to_owned(),
                        href: element.attribute("href").map(str::to_owned),
                        ..Resource::default()
                    },
                ));
            }
            "file" | "dependency" if self.parent() == "resource" => {
                if let Some((_, resource)) = self.resource.as_mut() {
                    let (list, key) = if element.name == "file" {
                        (&mut resource.files, "href")
                    } else {
                        (&mut resource.dependencies, "identifierref")
                    };
                    if list.len() < MAX_REFERENCES
                        && let Some(value) = element.attribute(key)
                    {
                        list.push(value.to_owned());
                    }
                }
            }
            _ => {}
        }
        self.path.push(element.name);
    }

    fn close(&mut self) {
        match self.path.pop().as_deref() {
            Some("item") if !self.open_items.is_empty() => {
                self.open_items.pop();
            }
            Some("organization") => self.organization_done = true,
            Some("resource") => {
                if let Some((identifier, resource)) = self.resource.take() {
                    let resources = &mut self.manifest.resources;
                    if identifier.is_empty() || resources.contains_key(&identifier) {
                        return;
                    }
                    if resources.len() < MAX_RESOURCES {
                        resources.insert(identifier, resource);
                    } else {
                        self.manifest.left_out += 1;
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<manifest identifier="m1" xmlns="http://www.imsglobal.org/xsd/imsccv1p1/imscp_v1p1" xmlns:lom="http://ltsc.ieee.org/xsd/imsccv1p1/LOM/resource" xmlns:lomimscc="http://ltsc.ieee.org/xsd/imsccv1p1/LOM/manifest">
  <metadata><schema>IMS Common Cartridge</schema><schemaversion>1.1.0</schemaversion>
    <lomimscc:lom><lomimscc:general><lomimscc:title><lomimscc:string language="ko">데이터베이스 개론</lomimscc:string></lomimscc:title></lomimscc:general></lomimscc:lom>
  </metadata>
  <organizations><organization identifier="org_1" structure="rooted-hierarchy">
    <item identifier="LearningModules">
      <item identifier="m1"><title>1주차: 관계 모델</title>
        <item identifier="i1" identifierref="r1"><title>강의 노트</title></item>
        <item identifier="i2" identifierref="r2"><title>퀴즈 1</title></item>
      </item>
      <item identifier="m2"><title>2주차</title>
        <item identifier="i3" identifierref="r3"><title>참고 링크</title></item>
      </item>
    </item>
  </organization></organizations>
  <resources>
    <resource identifier="r1" type="webcontent" href="wiki_content/notes.html"><file href="wiki_content/notes.html"/><dependency identifierref="r4"/></resource>
    <resource identifier="r2" type="imsqti_xmlv1p2/imscc_xmlv1p1/assessment"><file href="r2/assessment_qti.xml"/></resource>
    <resource identifier="r3" type="imswl_xmlv1p1"><file href="r3.xml"/></resource>
    <resource identifier="r4" type="webcontent" href="web_resources/er.png"><file href="web_resources/er.png"/><dependency identifierref="r1"/></resource>
  </resources>
</manifest>"#;

    #[test]
    fn reads_the_title_the_outline_with_depths_and_the_resources() {
        let manifest = read_manifest(MANIFEST.as_bytes()).expect("a manifest");
        assert_eq!(manifest.title.as_deref(), Some("데이터베이스 개론"));
        let outline: Vec<(usize, &str, Option<&str>)> = manifest
            .items
            .iter()
            .map(|i| (i.depth, i.title.as_str(), i.resource.as_deref()))
            .collect();
        assert_eq!(
            outline,
            [
                (1, "", None),
                (2, "1주차: 관계 모델", None),
                (3, "강의 노트", Some("r1")),
                (3, "퀴즈 1", Some("r2")),
                (2, "2주차", None),
                (3, "참고 링크", Some("r3")),
            ]
        );
        let notes = &manifest.resources["r1"];
        assert_eq!(notes.kind, "webcontent");
        assert_eq!(notes.files, ["wiki_content/notes.html"]);
        assert_eq!(notes.dependencies, ["r4"]);
        assert_eq!(manifest.resources.len(), 4);
    }

    #[test]
    fn a_document_type_another_root_and_deep_nesting_are_refused() {
        let xxe = r#"<!DOCTYPE manifest [<!ENTITY e SYSTEM "file:///etc/passwd">]><manifest>&e;</manifest>"#;
        assert!(matches!(
            read_manifest(xxe.as_bytes()),
            Err(ManifestError::Xml(XmlRefusal::DocumentType))
        ));
        assert!(matches!(
            read_manifest(b"<xml><records/></xml>"),
            Err(ManifestError::NotManifest)
        ));
        for rootless in [&b""[..], b"<?xml version=\"1.0\"?>", b"<!-- no root -->"] {
            assert!(
                matches!(read_manifest(rootless), Err(ManifestError::NotManifest)),
                "{rootless:?}"
            );
        }
        let deep = format!(
            "<manifest><organizations><organization>{}{}</organization></organizations></manifest>",
            "<item>".repeat(5_000),
            "</item>".repeat(5_000)
        );
        assert!(matches!(
            read_manifest(deep.as_bytes()),
            Err(ManifestError::Xml(XmlRefusal::TooDeep(MAX_DEPTH)))
        ));
    }
}
