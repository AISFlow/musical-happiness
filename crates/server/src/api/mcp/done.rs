//! What the tools that write share: a body written one way at a time, and what a tool
//! wrote before it was refused, told of with the refusal.

use super::tools::{McpPayload, Partly, ToolError, WrittenItem};
use crate::error::AppError;

/// Why a `readAt` sent with nothing written whole is refused: it would be checked by a
/// change of nothing.
pub(super) const READ_AT_ALONE: &str = "readAt is checked of what is written whole (the \
     title, the body and the like); appendMarkdown keeps what changed since and takes none";

/// Refuses the arguments that write a body two ways at once.
pub(super) fn one_body(
    body_markdown: Option<&String>,
    append_markdown: Option<&String>,
) -> Result<(), ToolError> {
    if body_markdown.is_some() && append_markdown.is_some() {
        return Err(ToolError::arguments(
            "bodyMarkdown writes the body whole and appendMarkdown adds to it: send one",
        ));
    }
    Ok(())
}

/// What a tool wrote before what came after it was refused: told of with the refusal
/// (`written`, its identifier and whether it was made or changed), so that an agent
/// changes what is there by its identifier rather than make it again.
pub(super) struct Done {
    /// The identifier of what is written.
    pub(super) id: String,
    /// Whether it was made, or one that was there was changed.
    made: bool,
    /// Whether anything of it is written yet.
    wrote: bool,
}

impl Done {
    /// The card, page, unit or comment `id`, just made.
    pub(super) fn made(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            made: true,
            wrote: true,
        }
    }

    /// The card, page or unit `id`, which is there, before anything of it is changed.
    pub(super) fn changing(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            made: false,
            wrote: false,
        }
    }

    /// Something of it is written.
    pub(super) fn wrote(&mut self) {
        self.wrote = true;
    }

    /// `error`, which refused what came after what is written, if anything is.
    pub(super) fn told(&self, error: AppError) -> ToolError {
        if !self.wrote {
            return error.into();
        }
        let was = if self.made { "made" } else { "changed" };
        let written = WrittenItem {
            id: self.id.clone(),
            was,
        };
        ToolError::Partly(Box::new(Partly { error, written }))
    }

    pub(super) fn finish(
        &self,
        result: Result<McpPayload, AppError>,
    ) -> Result<McpPayload, ToolError> {
        result.map_err(|e| self.told(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_after_a_write_names_what_was_written() {
        let mut done = Done::changing("card-1");
        assert!(matches!(
            done.told(AppError::not_found("card")),
            ToolError::App(_)
        ));
        done.wrote();
        let ToolError::Partly(partly) = done.told(AppError::not_found("card")) else {
            panic!("a refusal after a change is told of with it");
        };
        assert_eq!(
            (partly.written.id.as_str(), partly.written.was),
            ("card-1", "changed")
        );
        let ToolError::Partly(partly) = Done::made("page-1").told(AppError::conflict("late"))
        else {
            panic!("a refusal after a page is made is told of with it");
        };
        assert_eq!(
            (partly.written.id.as_str(), partly.written.was),
            ("page-1", "made")
        );
    }

    #[test]
    fn a_body_is_written_one_way() {
        let markdown = "text".to_owned();
        assert!(one_body(Some(&markdown), None).is_ok());
        assert!(matches!(
            one_body(Some(&markdown), Some(&markdown)),
            Err(ToolError::Arguments(_))
        ));
    }
}
