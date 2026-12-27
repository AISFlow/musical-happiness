//! What a model is told to do for each action of the assistant.

use std::borrow::Cow;

use fvoci_model::AiAction;
use fvoci_model::ai::{
    AI_ACTION_ITEM_NOTES_MAX_CHARS, AI_ACTION_ITEM_TITLE_MAX_CHARS, AI_ACTION_ITEMS_MAX,
    AI_FLASHCARD_DRAFTS_MAX,
};

/// What a model is told to do for `action`. A date the document writes without its year is
/// read by `today` (`YYYY-MM-DD`).
pub(super) fn instruction(action: AiAction, today: &str) -> Cow<'static, str> {
    match action {
        AiAction::Summarize => {
            "Summarize the document: what it is about and what it decides or asks, in a few \
             short sentences, or a short bulleted list in Markdown if it holds several \
             separate points."
                .into()
        }
        AiAction::Improve => {
            "Rewrite the body of the document so that it reads better: clearer and shorter \
             where it can be, with spelling and grammar corrected, keeping its meaning, its \
             facts, its tone and its structure (headings, lists). Answer with the rewritten \
             body in Markdown, and nothing else."
                .into()
        }
        AiAction::Checklist => {
            "List the tasks the document names or implies as a Markdown checklist, one task \
             a line, each line starting with \"- [ ] \", in the order they come. If it names \
             none, answer with one line saying so."
                .into()
        }
        AiAction::Quiz => {
            "Create 3 to 5 self-check quiz questions with concise answers based on the course \
             unit and any attached lecture documents. Write each question and answer as a \
             standalone Markdown <details> block separated by a blank line, using this exact \
             structure and no surrounding code fence:\n\
             <details>\n\
             <summary>Question</summary>\n\n\
             Answer paragraph.\n\n\
             </details>\n\
             Put only the question inside <summary> and the answer paragraph inside the block."
                .into()
        }
        AiAction::ExtractActions => extract_actions(today).into(),
        AiAction::DraftFlashcards => draft_flashcards().into(),
    }
}

/// What is said of the JSON an answer is to be (`AiDraftKind::read` reads it).
const JSON_ALONE: &str = "Answer with one JSON array and nothing else: no prose, no code fence. \
     Escape every double quote, backslash and line break inside its strings. If there is \
     nothing to write, answer with [].";

fn extract_actions(today: &str) -> String {
    format!(
        "Extract the action items of the document: what someone decided, promised or was asked \
         to do, in the order they come, at most {AI_ACTION_ITEMS_MAX}. Leave out what is done \
         already, and never invent one. Each is an object with \"title\", what is to be done as \
         a short phrase on one line (at most {AI_ACTION_ITEM_TITLE_MAX_CHARS} characters); \
         \"notes\", who does it and what else the document says of it, or null (at most \
         {AI_ACTION_ITEM_NOTES_MAX_CHARS} characters); and \"dueDate\", the day it is due as \
         \"YYYY-MM-DD\", or null. Give a dueDate only where the document writes a date of the \
         calendar: a date without its year is the nearest one to today, {today}; words such as \
         \"tomorrow\" or \"next week\" go into the notes as they are. {JSON_ALONE}"
    )
}

fn draft_flashcards() -> String {
    format!(
        "Draft flashcards for spaced repetition from what the document teaches, at most \
         {AI_FLASHCARD_DRAFTS_MAX}, the most worth remembering first. Each holds one fact, is \
         understood without the document, and says nothing the document does not. Each is an \
         object with \"kind\", \"front\" and \"back\". For \"kind\": \"qa\", front is a question \
         and back its short answer. For \"kind\": \"cloze\", front is a sentence with the words \
         to recall written as {{{{c1::words}}}}, and back a short note or \"\". Use cloze for \
         definitions, terms and formulas, and qa for the rest. {JSON_ALONE}"
    )
}
