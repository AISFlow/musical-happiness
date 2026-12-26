//! The mentions of a note that no link names (`getUnlinkedMentions`): the cards, pages
//! and units of the boards, wikis and courses of the workspace the asker reads whose
//! words hold the note's title or another name of it, and whose body has no reference
//! to it; and the reference put in the place of one (`linkUnlinkedMention`).
//!
//! A diary is never looked in, nor a trip: its texts are its owner's alone, and no
//! question of another note reads them. The note itself is found as a reference finds
//! it ([`App::resolve_references`]): one the asker does not read is not there.

use fvoci_model::knowledge::{
    ALIASES_MAX, UNLINKED_MENTIONS_MAX, UnlinkedMention, UnlinkedMentionLink, find_body_mention,
    frontmatter_of, link_mention, name_key,
};
use fvoci_model::{Block, BlockPatch, BodyChange, ContainerKind, LinkedBlock, LinkedKind};
use fvoci_store::ByAgent;

use super::super::App;
use super::super::blocks::ChangeNotification;
use crate::error::{AppError, ErrorKind, Reason};
use crate::permissions::ContainerPermission;

/// The most names of a note a search for its mentions looks for: its title and its other
/// names.
const MAX_MENTION_TERMS: usize = 1 + ALIASES_MAX;

/// What an asker who may not edit the text is refused linking a mention in it with.
pub const LINK_MENTION_DENIED: &str = "access denied to link the mention";

/// The characters of the text shown on either side of a mention.
const SNIPPET_CONTEXT_CHARS: usize = 40;

/// The kinds of container whose texts a search for mentions reads.
fn looked_in(kind: ContainerKind) -> bool {
    matches!(
        kind,
        ContainerKind::Board | ContainerKind::Wiki | ContainerKind::Course
    )
}

impl App {
    /// The texts of the workspace that mention the card, page or unit `block_id` without
    /// a reference to it, as [`UnlinkedMention`]s, at most [`UNLINKED_MENTIONS_MAX`], the
    /// one changed last first; `None` where the asker does not read such a block.
    ///
    /// # Errors
    ///
    /// Returns the store's error if a read fails.
    pub async fn unlinked_mentions(
        &self,
        user_id: &str,
        workspace_id: &str,
        block_id: &str,
    ) -> Result<Option<Vec<UnlinkedMention>>, AppError> {
        let Some(target) = self.mention_target(user_id, block_id).await? else {
            return Ok(None);
        };
        let terms = mention_terms(&target);
        if terms.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let containers = self.containers_held(user_id, workspace_id).await?;
        let read = self.containers_read(user_id, containers).await?;
        let ids: Vec<&str> = read
            .values()
            .filter(|container| looked_in(container.kind))
            .map(|container| container.id.as_str())
            .collect();
        let candidates = self
            .store()
            .mention_candidates(&ids, &target.id, &terms)
            .await?;
        let mut found = Vec::new();
        for candidate in candidates {
            if found.len() == UNLINKED_MENTIONS_MAX {
                break;
            }
            let block = candidate.block;
            let (Some(container), Some(kind)) = (
                read.get(&block.container_id),
                LinkedKind::of(&block.block_type),
            ) else {
                continue;
            };
            let Some(body) = block.body.as_ref() else {
                continue;
            };
            let Some((term, (run, (start, end)))) = terms
                .iter()
                .find_map(|term| Some((term, find_body_mention(body, term)?)))
            else {
                continue;
            };
            found.push(UnlinkedMention {
                source_id: block.id,
                source_kind: kind,
                source_title: block.title,
                container_id: block.container_id,
                container_title: container.title.clone(),
                snippet: snippet(&run, start, end),
                matched_term: term.clone(),
            });
        }
        Ok(Some(found))
    }

    /// Puts a reference to the card, page or unit `block_id` in the place of the first
    /// mention of `link.term` (its title or another name of it) in the text
    /// `link.sourceId`, for an editor of that text, as [`link_mention`] does, and returns
    /// the text as a reference shows it.
    ///
    /// # Errors
    ///
    /// Returns a not-found error where the asker reads no such note or text,
    /// [`LINK_MENTION_DENIED`] where they may not edit the text, 400 at `/term` for a
    /// name the note is not called by, 409 where the text no longer mentions it outside
    /// a link (or was changed as it was read), and what writing the text returns.
    pub async fn link_unlinked_mention(
        &self,
        user_id: &str,
        block_id: &str,
        link: &UnlinkedMentionLink,
        agent: Option<ByAgent<'_>>,
    ) -> Result<LinkedBlock, AppError> {
        let target = self
            .mention_target(user_id, block_id)
            .await?
            .ok_or_else(|| AppError::not_found("block"))?;
        let wanted = name_key(link.term.trim());
        if !mention_terms(&target)
            .iter()
            .any(|term| name_key(term) == wanted)
        {
            return Err(
                AppError::bad_request("the term is no name of the note").with_pointer("/term")
            );
        }
        let mut retried = false;
        loop {
            let source = self.block(&link.source_id).await?;
            let on = self.reach(user_id, &source.container_id).await?;
            let container = on
                .container()
                .filter(|container| {
                    on.grant().reads() && looked_in(container.kind) && source.id != target.id
                })
                .ok_or_else(|| AppError::not_found("block"))?;
            let linked =
                LinkedBlock::of(&source, container).ok_or_else(|| AppError::not_found("block"))?;
            on.require_through(
                ContainerPermission::ManageCards,
                LINK_MENTION_DENIED,
                "block",
            )?;
            let body = source
                .body
                .as_ref()
                .and_then(|body| link_mention(body, link.term.trim(), &target.id))
                .ok_or_else(|| AppError::conflict("the text no longer mentions the note"))?;
            let patch = BlockPatch {
                body: BodyChange::Set(body),
                read_at: Some(source.updated_at),
                ..BlockPatch::default()
            };
            match self
                .patch_block_as(&source.id, &patch, user_id, ChangeNotification::Send, agent)
                .await
            {
                Ok(_) => return Ok(linked),
                Err(error)
                    if !retried
                        && error.kind() == ErrorKind::Conflict
                        && error.reason() != Some(Reason::RoomHasActiveEditors) =>
                {
                    retried = true;
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// The card, page or unit `block_id`, where the asker reads it; never a diary's entry.
    async fn mention_target(
        &self,
        user_id: &str,
        block_id: &str,
    ) -> Result<Option<Block>, AppError> {
        let told = self
            .resolve_references(user_id, &[block_id.to_owned()])
            .await?;
        let Some(linked) = told.first() else {
            return Ok(None);
        };
        if linked.kind == LinkedKind::View || !looked_in(linked.container_kind) {
            return Ok(None);
        }
        Ok(Some(self.block(&linked.id).await?))
    }
}

/// The names a note is mentioned by: its title, and a page's other names, each once.
fn mention_terms(block: &Block) -> Vec<String> {
    let mut terms: Vec<String> = Vec::with_capacity(MAX_MENTION_TERMS);
    let names =
        std::iter::once(block.title.trim().to_owned()).chain(frontmatter_of(&block.fields).aliases);
    for name in names {
        if !name.is_empty() && !terms.iter().any(|term| name_key(term) == name_key(&name)) {
            terms.push(name);
        }
    }
    terms.truncate(MAX_MENTION_TERMS);
    terms
}

/// The words around a mention, at most [`SNIPPET_CONTEXT_CHARS`] on either side, on one
/// line.
fn snippet(text: &str, start: usize, end: usize) -> String {
    let before: String = {
        let mut chars: Vec<char> = text[..start]
            .chars()
            .rev()
            .take(SNIPPET_CONTEXT_CHARS)
            .collect();
        chars.reverse();
        chars.into_iter().collect()
    };
    let after: String = text[end..].chars().take(SNIPPET_CONTEXT_CHARS).collect();
    let open = if before.len() < start { "…" } else { "" };
    let close = if after.len() < text.len() - end {
        "…"
    } else {
        ""
    };
    let joined = format!("{open}{before}{}{after}{close}", &text[start..end]);
    joined.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snippet_holds_the_mention_and_its_words() {
        let text = format!("{}Ledger here\nand there", "x".repeat(60));
        let start = 60;
        let shown = snippet(&text, start, start + 6);
        assert!(shown.starts_with('…'), "{shown}");
        assert!(shown.contains("Ledger here and there"), "{shown}");
        assert_eq!(snippet("회계 끝", 0, 6), "회계 끝");
    }

    #[test]
    fn the_terms_are_the_title_and_the_other_names_once() {
        let mut block = Block {
            title: " Plan ".into(),
            ..Block::default()
        };
        block.fields.insert(
            "frontmatter".to_owned(),
            serde_json::json!({"aliases": ["plan", "Roadmap"]}),
        );
        assert_eq!(mention_terms(&block), ["Plan", "Roadmap"]);
    }
}
