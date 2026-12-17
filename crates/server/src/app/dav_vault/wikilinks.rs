//! Linear-time Wiki `[[path|title]]` and `![[attachment]]` rewriter with exact
//! `CommonMark`/GFM code-region protection via `pulldown_cmark`.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::ops::Range;

use fvoci_model::is_id;
use fvoci_model::knowledge::{frontmatter_of, name_key};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use unicode_normalization::UnicodeNormalization as _;

use super::parse::strip_md_ext;
use super::tree::ContainerTree;

/// Rewrites Wiki `[[path|title]]` and `![[attachment]]` links outside all Markdown code
/// blocks (top-level, blockquote/list nested, indented, strict closing fences) and inline
/// code spans (including multiline spans) into `[[<block_id>]]` and standard `CommonMark`
/// attachment links, in strictly linear `O(n)` time.
pub(super) fn rewrite_wikilinks(markdown: &str, tree: &ContainerTree) -> String {
    let lookup = WikiNoteLookup::from_tree(tree);
    let protected = collect_code_regions(markdown);
    let mut out = String::with_capacity(markdown.len());
    let mut cursor = 0_usize;
    for range in protected {
        if range.start > cursor {
            rewrite_inline_segment(&markdown[cursor..range.start], &lookup, tree, &mut out);
        }
        let end = range.end.max(cursor);
        if end > cursor {
            out.push_str(&markdown[cursor..end]);
            cursor = end;
        }
    }
    if cursor < markdown.len() {
        rewrite_inline_segment(&markdown[cursor..], &lookup, tree, &mut out);
    }
    out
}

/// Extracts sorted, merged byte ranges of every code block and inline code span using
/// `pulldown_cmark` with the same options as FVOCI's Markdown parser.
fn collect_code_regions(markdown: &str) -> Vec<Range<usize>> {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS;
    let mut raw: Vec<Range<usize>> = Vec::new();
    let mut code_block_depth = 0_usize;
    for (event, range) in Parser::new_ext(markdown, opts).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_)) => {
                code_block_depth += 1;
                raw.push(range);
            }
            Event::End(TagEnd::CodeBlock) => {
                code_block_depth = code_block_depth.saturating_sub(1);
            }
            Event::Code(_) => raw.push(range),
            Event::Text(_) if code_block_depth > 0 => raw.push(range),
            _ => {}
        }
    }
    if raw.is_empty() {
        return raw;
    }
    raw.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(raw.len());
    for r in raw {
        if let Some(last) = merged.last_mut()
            && r.start <= last.end
        {
            last.end = last.end.max(r.end);
        } else {
            merged.push(r);
        }
    }
    merged
}

struct WikiNoteLookup {
    known_ids: HashSet<String>,
    by_path: HashMap<String, String>,
    by_name: HashMap<String, Option<String>>,
}

impl WikiNoteLookup {
    fn from_tree(tree: &ContainerTree) -> Self {
        let mut known_ids = HashSet::with_capacity(tree.notes.len());
        let mut by_path = HashMap::new();
        let mut by_name: HashMap<String, Option<String>> = HashMap::new();
        let mut insert_name = |key: String, id: &str| {
            if key.is_empty() {
                return;
            }
            match by_name.get_mut(&key) {
                None => {
                    by_name.insert(key, Some(id.to_owned()));
                }
                Some(slot) if slot.as_deref() != Some(id) => *slot = None,
                Some(_) => {}
            }
        };
        for note in &tree.notes {
            known_ids.insert(note.block.id.clone());
            let rel_joined = note.rel_path.join("/");
            let rel_no_ext = strip_md_ext(&rel_joined);
            by_path.insert(name_key(rel_no_ext), note.block.id.clone());
            let stem = strip_md_ext(&note.name);
            insert_name(name_key(stem), &note.block.id);
            insert_name(name_key(&note.title), &note.block.id);
            for alias in &frontmatter_of(&note.block.fields).aliases {
                insert_name(name_key(alias), &note.block.id);
            }
        }
        Self {
            known_ids,
            by_path,
            by_name,
        }
    }

    fn resolve(&self, raw_target: &str) -> Option<&str> {
        let trimmed = raw_target.trim();
        let without_anchor = trimmed.split('#').next().unwrap_or(trimmed).trim();
        let cleaned = without_anchor.trim_start_matches("./");
        let without_ext = strip_md_ext(cleaned);
        let key = name_key(without_ext);
        if let Some(id) = self.by_path.get(&key) {
            return Some(id.as_str());
        }
        self.by_name.get(&key).and_then(Option::as_deref)
    }
}

/// Counts consecutive ASCII backslashes immediately preceding `index` in `bytes`.
fn preceding_backslashes(bytes: &[u8], index: usize) -> usize {
    let mut count = 0_usize;
    let mut i = index;
    while i > 0 && bytes[i - 1] == b'\\' {
        count += 1;
        i -= 1;
    }
    count
}

/// Single-pass `O(n)` scanner rewriting valid `[[target|alias]]` and `![[attachment]]`
/// tokens without quadratic rescanning on pathological `[[[[...]]` inputs.
fn rewrite_inline_segment(
    text: &str,
    lookup: &WikiNoteLookup,
    tree: &ContainerTree,
    out: &mut String,
) {
    let bytes = text.as_bytes();
    let mut pos = 0_usize;
    while let Some(rel_open) = text[pos..].find("[[") {
        let open = pos + rel_open;
        // Odd preceding backslashes (`\[[...]]`) escape `[[`; even (`\\[[...]]`) do not.
        if !preceding_backslashes(bytes, open).is_multiple_of(2) {
            out.push_str(&text[pos..open + 2]);
            pos = open + 2;
            continue;
        }
        let syntax = if open > 0
            && bytes[open - 1] == b'!'
            && preceding_backslashes(bytes, open - 1).is_multiple_of(2)
        {
            LinkSyntax::Embed
        } else {
            LinkSyntax::Link
        };
        let prefix_end = if syntax == LinkSyntax::Embed {
            open - 1
        } else {
            open
        };

        let mut j = open + 2;
        let mut close = None;
        while j < bytes.len() {
            match bytes[j] {
                b'[' => {
                    // Advance past `open` (`O(1)` when `[[[`, or jumping straight to `j`).
                    let advance = if j == open + 2 { open + 1 } else { j };
                    out.push_str(&text[pos..advance]);
                    pos = advance;
                    close = Some(usize::MAX);
                    break;
                }
                b'\n' => {
                    out.push_str(&text[pos..=j]);
                    pos = j + 1;
                    close = Some(usize::MAX);
                    break;
                }
                b']' if j + 1 < bytes.len() && bytes[j + 1] == b']' => {
                    close = Some(j);
                    break;
                }
                _ => j += 1,
            }
        }
        let Some(end_idx) = close else {
            out.push_str(&text[pos..]);
            return;
        };
        if end_idx == usize::MAX {
            continue;
        }
        if end_idx == open + 2 {
            // Empty `[[]]` is not a wikilink.
            out.push_str(&text[pos..end_idx + 2]);
            pos = end_idx + 2;
            continue;
        }
        out.push_str(&text[pos..prefix_end]);
        let raw_token = &text[prefix_end..end_idx + 2];
        let raw_inner = &text[open + 2..end_idx];
        emit_rewritten_token(raw_token, raw_inner, syntax, lookup, tree, out);
        pos = end_idx + 2;
    }
    out.push_str(&text[pos..]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkSyntax {
    Link,
    Embed,
}

fn emit_rewritten_token(
    raw_token: &str,
    raw_inner: &str,
    syntax: LinkSyntax,
    lookup: &WikiNoteLookup,
    tree: &ContainerTree,
    out: &mut String,
) {
    let (target, alias) = split_wikilink_inner(raw_inner);
    if syntax == LinkSyntax::Embed {
        let base_target = target.split('#').next().unwrap_or(target).trim();
        if is_id(base_target) {
            out.push_str(raw_token);
        } else if let Some((stored, display_name)) = resolve_embed_attachment(target, tree) {
            let alt = alias.unwrap_or(display_name);
            let link = tree.attachments.relative_link(stored);
            if is_image_filename(display_name) {
                let _ = write!(out, "![{alt}]({link})");
            } else {
                let _ = write!(out, "[{alt}]({link})");
            }
        } else {
            out.push_str(raw_token);
        }
        return;
    }
    let trimmed = target.trim();
    if lookup.known_ids.contains(trimmed) {
        let _ = write!(out, "[[{trimmed}]]");
    } else if let Some(block_id) = lookup.resolve(target) {
        let _ = write!(out, "[[{block_id}]]");
    } else if is_id(trimmed) {
        let _ = write!(out, "[[{trimmed}]]");
    } else {
        out.push_str(raw_token);
    }
}

fn split_wikilink_inner(inner: &str) -> (&str, Option<&str>) {
    if let Some((target, alias)) = inner.split_once("\\|") {
        return (target.trim(), Some(alias.trim()).filter(|s| !s.is_empty()));
    }
    if let Some((target, alias)) = inner.split_once('|') {
        return (target.trim(), Some(alias.trim()).filter(|s| !s.is_empty()));
    }
    (inner.trim(), None)
}

fn resolve_embed_attachment<'a>(
    target: &str,
    tree: &'a ContainerTree,
) -> Option<(&'a str, &'a str)> {
    let mut cursor = target.trim();
    while let Some(next) = cursor
        .strip_prefix("../")
        .or_else(|| cursor.strip_prefix("./"))
    {
        cursor = next;
    }
    let name = cursor.strip_prefix("attachments/").unwrap_or(cursor);
    let nfc: String = name.nfc().collect();
    let stored = tree.attachments.resolve_name(&nfc)?;
    let display = tree.attachments.display_name(stored)?;
    Some((stored, display))
}

fn is_image_filename(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif")
    )
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use fvoci_model::{Block, BlockType, Container, ContainerKind};

    use super::*;
    use crate::app::body_markdown::ContainerAttachments;
    use crate::app::dav_vault::tree::VaultNoteEntry;

    fn sample_wiki_tree() -> ContainerTree {
        let id = "01900000-0000-7000-8000-000000000001".to_owned();
        let note = VaultNoteEntry {
            block: Block {
                id,
                block_type: BlockType::Page,
                title: "Known".to_owned(),
                ..Block::default()
            },
            folder: vec!["Wiki".to_owned()],
            name: "Known.md".to_owned(),
            title: "Known".to_owned(),
            rel_path: vec!["Known.md".to_owned()],
        };
        ContainerTree {
            container: Container {
                kind: ContainerKind::Wiki,
                title: "Wiki".to_owned(),
                ..Container::default()
            },
            folder_name: "Wiki".to_owned(),
            notes: vec![note],
            folders: Vec::new(),
            attachments: ContainerAttachments::default(),
            attachment_files: Vec::new(),
        }
    }

    #[test]
    fn code_regions_protect_nested_fences_indented_invalid_close_and_multiline_code() {
        let tree = sample_wiki_tree();
        let input = concat!(
            "> ```\n",
            "> [[Known]]\n",
            "> ```\n\n",
            "- ```\n",
            "  [[Known]]\n",
            "  ```\n\n",
            "    [[Known]]\n\n",
            "```text\n",
            "```not-a-close\n",
            "[[Known]]\n",
            "```\n\n",
            "`inline\n[[Known]]\nspan`\n\n",
            "Outside [[Known]] resolves.\n",
        );
        let rewritten = rewrite_wikilinks(input, &tree);
        assert!(rewritten.contains("> [[Known]]\n"), "{rewritten}");
        assert!(rewritten.contains("  [[Known]]\n"), "{rewritten}");
        assert!(rewritten.contains("    [[Known]]\n"), "{rewritten}");
        assert!(
            rewritten.contains("```not-a-close\n[[Known]]\n"),
            "{rewritten}"
        );
        assert!(
            rewritten.contains("`inline\n[[Known]]\nspan`"),
            "{rewritten}"
        );
        assert!(
            rewritten.contains("Outside [[01900000-0000-7000-8000-000000000001]] resolves."),
            "{rewritten}"
        );
    }

    #[test]
    fn backslash_parity_and_linear_time_on_adversarial_brackets() {
        let tree = sample_wiki_tree();
        assert_eq!(rewrite_wikilinks(r"\[[Known]]", &tree), r"\[[Known]]");
        assert_eq!(
            rewrite_wikilinks(r"\\[[Known]]", &tree),
            r"\\[[01900000-0000-7000-8000-000000000001]]"
        );
        assert_eq!(rewrite_wikilinks(r"\[\[Known\]\]", &tree), r"\[\[Known\]\]");
        assert_eq!(
            rewrite_wikilinks("[[[Known]]", &tree),
            "[[[01900000-0000-7000-8000-000000000001]]"
        );

        let hostile = format!("{}]]", "[".repeat(120_000));
        let start = Instant::now();
        let out = rewrite_wikilinks(&hostile, &tree);
        assert_eq!(out, hostile);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(1),
            "rewriter took {:?}",
            start.elapsed()
        );
    }
}
