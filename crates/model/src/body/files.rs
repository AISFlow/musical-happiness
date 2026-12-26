//! The files a body names: the pictures its images show and the files its file blocks
//! give to download, both by the stored name in `fileId`.

use std::collections::HashSet;

use serde_json::Value;

use super::{Body, any_node, is_empty_document, visit};

/// The kind of node that is a picture of a file.
const IMAGE: &str = "image";

/// The kind of node that is a file to download.
const FILE_BLOCK: &str = "file";

/// The kinds of node that name a file of the board in `fileId`.
const FILE_NODES: [&str; 2] = [IMAGE, FILE_BLOCK];

impl Body {
    /// The stored names of the files that the images and the file blocks of the body
    /// name, in the order they come, each once. Whatever holds the files of a body (their
    /// references, copies, archives) asks this: both kinds of node live by its rules.
    #[must_use]
    pub fn file_ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        visit(&self.document.0, &mut |node| {
            if let Some(id) = named_file(node, &FILE_NODES)
                && seen.insert(id)
            {
                ids.push(id);
            }
        });
        ids
    }

    /// The stored name of the file the body's first image shows, in document order
    /// (also inside lists and tables), if it has one. Stops at that image. A file block
    /// is no picture and is passed over.
    #[must_use]
    pub fn first_image_file_id(&self) -> Option<&str> {
        first_image(&self.document.0)
    }

    /// Whether the body has a file block, which a comment's body may not have. Stops at
    /// the first.
    #[must_use]
    pub fn has_file_blocks(&self) -> bool {
        any_node(&self.document.0, &|node| {
            node.get("type").and_then(Value::as_str) == Some(FILE_BLOCK)
        })
    }

    /// The body with its images and file blocks pointed at other files: `rename` gives
    /// the new name of a file, or `None` for a file that has none, whose node becomes an
    /// empty paragraph (a body names no file it does not have, and the place of a block
    /// stays filled). `None` if nothing is left but an empty paragraph: that is no
    /// body. A copy of a body whose files were copied is made so.
    #[must_use]
    pub fn with_files_renamed(mut self, rename: impl Fn(&str) -> Option<String>) -> Option<Self> {
        rename_files_in(&mut self.document.0, &rename);
        (!is_empty_document(&self.document.0)).then_some(self)
    }
}

/// The stored name of the file a node names, if it is of one of `kinds`.
fn named_file<'v>(node: &'v Value, kinds: &[&str]) -> Option<&'v str> {
    let kind = node.get("type").and_then(Value::as_str)?;
    if !kinds.contains(&kind) {
        return None;
    }
    node.get("attrs")?.get("fileId")?.as_str()
}

/// Renames the file of every image and file block below and at `node`, and turns one
/// whose file has no new name into an empty paragraph.
fn rename_files_in(node: &mut Value, rename: &impl Fn(&str) -> Option<String>) {
    if let Some(old_name) = named_file(node, &FILE_NODES) {
        match rename(old_name) {
            Some(new_name) => {
                if let Some(attrs) = node.get_mut("attrs").and_then(Value::as_object_mut) {
                    attrs.insert("fileId".to_owned(), Value::String(new_name));
                }
            }
            None => *node = serde_json::json!({"type": "paragraph"}),
        }
        return;
    }
    if let Some(children) = node.get_mut("content").and_then(Value::as_array_mut) {
        for child in children {
            rename_files_in(child, rename);
        }
    }
}

/// The file of the first image at or below `node`, in document order.
fn first_image(node: &Value) -> Option<&str> {
    named_file(node, &[IMAGE]).or_else(|| {
        node.get("content")?
            .as_array()?
            .iter()
            .find_map(first_image)
    })
}
