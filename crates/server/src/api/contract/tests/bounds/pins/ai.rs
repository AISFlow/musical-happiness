//! The bounds of what the assistant is asked, set up with and answers.

use fvoci_model::ai::{
    AI_ACTION_ITEM_NOTES_MAX_CHARS as ITEM_NOTES, AI_ACTION_ITEM_TITLE_MAX_CHARS as ITEM_TITLE,
    AI_ACTION_ITEMS_MAX as ITEMS, AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS as AUTOFILL_TEXT,
    AI_AUTOFILL_MAX_CARDS as AUTOFILL_CARDS, AI_FLASHCARD_DRAFTS_MAX as FLASHCARDS,
    AI_MAX_API_KEY_CHARS as KEY, AI_MAX_BASE_URL_CHARS as BASE_URL,
    AI_MAX_CONTEXT_CHARS as CONTEXT, AI_MAX_CONVERSATION_ID_CHARS as CONVERSATION,
    AI_MAX_LANGUAGE_CHARS as LANGUAGE, AI_MAX_MODEL_CHARS as MODEL, AI_MAX_PROMPT_CHARS as PROMPT,
    AI_WORKSPACE_QUESTION_MAX_CHARS as QUESTION, AI_WORKSPACE_SCOPE_CONTAINERS_MAX as SCOPE,
};
use fvoci_model::fsrs::FSRS_CARD_TEXT_MAX_CHARS as CARD_TEXT;

use super::Pins;

pub(super) fn pin(p: &mut Pins) {
    let uuid = fvoci_model::new_id().len();
    let asked = "AiAssistRequest WorkspaceAiAskRequest";
    let settings = "OrgAiSettingsChange OrgAiTestRequest";
    p.max_lens(&[
        ("AiAssistRequest", "blockId containerId", uuid),
        ("AiAssistRequest", "prompt", PROMPT),
        ("AiAssistRequest", "excerpt", CONTEXT),
        (asked, "conversationId", CONVERSATION),
        (asked, "language", LANGUAGE),
        ("BoardAiAutofillRequest", "language", LANGUAGE),
        ("BoardAiAutofillRequest", "customInstruction", AUTOFILL_TEXT),
        (settings, "apiKey", KEY),
        (settings, "baseUrl", BASE_URL),
        (settings, "model", MODEL),
        ("AiActionItem", "notes", ITEM_NOTES),
        ("AiFlashcardDraft", "back", CARD_TEXT),
    ]);
    p.str1s(&[
        ("BoardAiAutofillRequest", "propertyId", 128),
        ("WorkspaceAiAskRequest", "question", QUESTION),
        ("AiActionItem", "title", ITEM_TITLE),
        ("AiFlashcardDraft", "front", CARD_TEXT),
    ]);
    p.max_items(&[
        ("WorkspaceAiAskRequest", "scopeContainerIds", SCOPE),
        ("AiDrafts/oneOf/0", "items", ITEMS),
        ("AiDrafts/oneOf/1", "items", FLASHCARDS),
    ]);
    p.items1(&[("BoardAiAutofillRequest", "cardIds", AUTOFILL_CARDS)]);
}
