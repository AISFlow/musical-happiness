//! What the drafting actions of the assistant answer with: the action items a document
//! names, and flashcards of what it teaches. A member looks at the drafts, changes them,
//! and makes cards of those they keep.
//!
//! A model writes them as JSON, which is not trusted: each is read on its own into a
//! type that holds it within its limits ([`AiDraftKind::read`]), and what does not fit
//! is left out.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::AiAction;
use crate::date_value::is_calendar_date;
use crate::fsrs::cloze::cloze_indices;
use crate::fsrs::{CreateFsrsCard, FsrsCardKind};
use crate::refusal::Refusals;
use crate::text_cut::ellipsized;

/// The most action items one answer drafts.
pub const AI_ACTION_ITEMS_MAX: usize = 25;

/// The longest title of an action item, in characters.
pub const AI_ACTION_ITEM_TITLE_MAX_CHARS: usize = 200;

/// The longest notes of an action item, in characters.
pub const AI_ACTION_ITEM_NOTES_MAX_CHARS: usize = 2_000;

/// The most flashcards one answer drafts.
pub const AI_FLASHCARD_DRAFTS_MAX: usize = 20;

/// Something a document says is to be done, drafted as a card of a board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiActionItem {
    /// What is to be done, on one line.
    #[schema(min_length = 1, max_length = 200)]
    pub title: String,
    /// What else the document says of it, if anything.
    #[schema(max_length = 2000)]
    pub notes: Option<String>,
    /// The day it is due (`YYYY-MM-DD`), if the document says one.
    pub due_date: Option<String>,
}

/// A flashcard drafted from a document, within the limits of a card that is made
/// ([`CreateFsrsCard`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AiFlashcardDraft {
    /// A question and its answer, or a text with deletions.
    pub kind: FsrsCardKind,
    /// The question, or the text with its `{{c1::…}}` deletions.
    #[schema(min_length = 1, max_length = 10_000)]
    pub front: String,
    /// The answer; of a text with deletions, a note that may be empty.
    #[schema(max_length = 10_000)]
    pub back: String,
}

/// What a drafting action drafted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AiDrafts {
    /// The action items (`extract_actions`); empty where the document names none.
    ActionItems {
        /// In the order the document names them.
        #[schema(max_items = 25)]
        items: Vec<AiActionItem>,
    },
    /// The flashcards (`draft_flashcards`); empty where the document teaches nothing.
    Flashcards {
        /// In the order of the document.
        #[schema(max_items = 20)]
        items: Vec<AiFlashcardDraft>,
    },
}

/// Whether an answer was read to the end of its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftsRead {
    /// Every item it holds was read.
    Whole,
    /// The list breaks off, or holds more than may be drafted: these are its first items.
    Beginning,
}

/// The kind of drafts an action asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiDraftKind {
    /// [`AiDrafts::ActionItems`].
    ActionItems,
    /// [`AiDrafts::Flashcards`].
    Flashcards,
}

impl AiAction {
    /// What the action drafts; `None` for one that answers with a text to read.
    #[must_use]
    pub const fn draft_kind(self) -> Option<AiDraftKind> {
        match self {
            Self::ExtractActions => Some(AiDraftKind::ActionItems),
            Self::DraftFlashcards => Some(AiDraftKind::Flashcards),
            Self::Summarize | Self::Improve | Self::Checklist | Self::Quiz => None,
        }
    }
}

impl AiDraftKind {
    /// The drafts `answer` holds: the JSON list a model was asked for, whatever it wrote
    /// around it. An item that is not as asked is left out; `None` for an answer that
    /// holds no such list, which is no answer of nothing.
    #[must_use]
    pub fn read(self, answer: &str) -> Option<(AiDrafts, DraftsRead)> {
        Some(match self {
            Self::ActionItems => {
                let (items, read) =
                    read_list::<WrittenActionItem, AiActionItem>(answer, AI_ACTION_ITEMS_MAX)?;
                (AiDrafts::ActionItems { items }, read)
            }
            Self::Flashcards => {
                let (items, read) = read_list::<WrittenFlashcard, AiFlashcardDraft>(
                    answer,
                    AI_FLASHCARD_DRAFTS_MAX,
                )?;
                (AiDrafts::Flashcards { items }, read)
            }
        })
    }
}

/// An action item as a model wrote it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WrittenActionItem {
    title: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    due_date: Option<String>,
}

/// An action item that says nothing to do.
struct UntitledActionItem;

impl TryFrom<WrittenActionItem> for AiActionItem {
    type Error = UntitledActionItem;

    /// The item within its limits: a long title or note is cut, and a due date that is no
    /// day is none.
    fn try_from(written: WrittenActionItem) -> Result<Self, Self::Error> {
        let title = cut(&on_one_line(&written.title), AI_ACTION_ITEM_TITLE_MAX_CHARS);
        if title.is_empty() {
            return Err(UntitledActionItem);
        }
        Ok(Self {
            title,
            notes: written
                .notes
                .map(|notes| cut(printable(&notes).trim(), AI_ACTION_ITEM_NOTES_MAX_CHARS))
                .filter(|notes| !notes.is_empty()),
            due_date: written
                .due_date
                .map(|day| day.trim().to_owned())
                .filter(|day| is_calendar_date(day)),
        })
    }
}

/// A flashcard as a model wrote it.
#[derive(Deserialize)]
struct WrittenFlashcard {
    kind: FsrsCardKind,
    front: String,
    #[serde(default)]
    back: String,
}

impl TryFrom<WrittenFlashcard> for AiFlashcardDraft {
    type Error = Refusals;

    /// The card, if one like it could be made: a card cut to fit would teach half of what
    /// it says, so one past the limits is refused.
    fn try_from(written: WrittenFlashcard) -> Result<Self, Self::Error> {
        let card = CreateFsrsCard {
            deck_container_id: None,
            card_kind: written.kind,
            cloze_index: cloze_indices(&written.front).first().copied(),
            front: written.front,
            back: written.back,
            tags: Vec::new(),
            source: None,
        }
        .check_request()?;
        Ok(Self {
            kind: card.card_kind,
            front: card.front,
            back: card.back,
        })
    }
}

/// Reads the list of `answer` item by item, at most `max` of them, so that one item that
/// is not as asked, or a list that breaks off, takes nothing from those before it. `None`
/// for a list whose items are not set apart by one comma each: it is no list of JSON, and
/// what it was to hold is not known.
fn read_list<Written, Item>(answer: &str, max: usize) -> Option<(Vec<Item>, DraftsRead)>
where
    Written: DeserializeOwned,
    Item: TryFrom<Written>,
{
    let mut rest = list_of(answer)?;
    let mut items = Vec::new();
    if rest.trim_start().starts_with(']') {
        return Some((items, DraftsRead::Whole));
    }
    loop {
        if items.len() == max {
            return Some((items, DraftsRead::Beginning));
        }
        let mut elements = serde_json::Deserializer::from_str(rest).into_iter::<&RawValue>();
        let element = match elements.next() {
            Some(Ok(element)) => element,
            Some(Err(error)) if !error.is_eof() => return None,
            // It breaks off within an item, or where one was to come.
            Some(Err(_)) | None => return Some((items, DraftsRead::Beginning)),
        };
        if let Ok(written) = serde_json::from_str::<Written>(element.get())
            && let Ok(item) = Item::try_from(written)
        {
            items.push(item);
        }
        rest = rest[elements.byte_offset()..].trim_start();
        match rest.strip_prefix(',') {
            Some(after) => rest = after,
            None if rest.starts_with(']') => return Some((items, DraftsRead::Whole)),
            None if rest.is_empty() => return Some((items, DraftsRead::Beginning)),
            None => return None,
        }
    }
}

/// What follows the `[` of the list of objects in `answer`, or of the empty list that
/// ends it. A bracket of the prose around the list opens neither.
fn list_of(answer: &str) -> Option<&str> {
    let opened = |inside: fn(&str) -> bool| {
        answer
            .match_indices('[')
            .map(|(at, _)| &answer[at + 1..])
            .find(|after| inside(after.trim_start()))
    };
    opened(|after| after.starts_with('{')).or_else(|| {
        opened(|after| {
            after.strip_prefix(']').is_some_and(|end| {
                end.chars()
                    .all(|c| c.is_whitespace() || matches!(c, '}' | '`'))
            })
        })
    })
}

/// `text` with its spaces and line breaks each made one space, and no control character: one
/// of those alone is no word.
fn on_one_line(text: &str) -> String {
    let written: String = text
        .chars()
        .filter(|c| !c.is_control() || c.is_whitespace())
        .collect();
    let words: Vec<&str> = written.split_whitespace().collect();
    words.join(" ")
}

/// `text` without control characters but line breaks and tabs.
fn printable(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

/// The first `max` characters of `text`, the last an ellipsis where it goes on.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    ellipsized(text, max.saturating_sub(1))
}

/// The lines of `excerpt`, if `body` holds each of them in their order: what a member
/// picked of a document is sent only as what the document says. `None` for an excerpt of
/// anything else, or of no words.
#[must_use]
pub fn excerpt_of(body: &str, excerpt: &str) -> Option<String> {
    let mut rest = body;
    let mut lines = Vec::new();
    for line in excerpt.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let at = rest.find(line)?;
        rest = &rest[at + line.len()..];
        lines.push(line);
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::super::{AI_MAX_CONTEXT_CHARS, AiAction, AiAssistRequest};
    use super::*;

    fn item(title: &str, notes: Option<&str>, due: Option<&str>) -> AiActionItem {
        AiActionItem {
            title: title.to_owned(),
            notes: notes.map(str::to_owned),
            due_date: due.map(str::to_owned),
        }
    }

    fn card(kind: FsrsCardKind, front: &str, back: &str) -> AiFlashcardDraft {
        AiFlashcardDraft {
            kind,
            front: front.to_owned(),
            back: back.to_owned(),
        }
    }

    #[test]
    fn action_items_are_read_from_whatever_a_model_wrote_around_them() {
        use DraftsRead::{Beginning, Whole};
        let ship = || item("배포", None, None);
        let cases = [
            (r#"[{"title":"배포"}]"#, Some((vec![ship()], Whole))),
            // Fenced, in an object, after prose with brackets of its own.
            (
                "[1]에서 찾았습니다.\n```json\n{\"items\": [ {\"title\":\" 배포\\n\"} ]}\n```",
                Some((vec![ship()], Whole)),
            ),
            // None named is an answer; prose, a checklist and nothing at all are not.
            ("[]", Some((vec![], Whole))),
            ("```json\n{\"items\": []}\n```", Some((vec![], Whole))),
            ("할 일이 없습니다.", None),
            ("- [ ] 배포", None),
            ("", None),
            // An item that is not as asked is left out, alone.
            (
                r#"[{"title":7},{"notes":"x"},"배포",{"title":" "},{"title":"배포"}]"#,
                Some((vec![ship()], Whole)),
            ),
            // A list that breaks off keeps what came whole.
            (
                r#"[{"title":"배포"},{"title":"문서 정"#,
                Some((vec![ship()], Beginning)),
            ),
            (r#"[{"title":"배포"}, "#, Some((vec![ship()], Beginning))),
            // One comma sets two items apart: what is written otherwise is no list.
            (r#"[{"title":"배포"} oops"#, None),
            (r#"[{"title":"배포"},,{"title":"배포"}]"#, None),
            (r#"[{"title":"배포"} {"title":"배포"}]"#, None),
            (r#"[{"title":"배포"},]"#, None),
            // Control characters are no words, however they are set apart.
            (
                r#"[{"title":"\u0001 \u0002"},{"title":"배\u0007포"}]"#,
                Some((vec![ship()], Whole)),
            ),
            (
                r#"[{"title":"회의","notes":" 3층\u0007 ","dueDate":"2027-02-28"},
                    {"title":"검토","notes":"","dueDate":"2027-02-30"},
                    {"title":"공유","notes":null,"dueDate":"내일"}]"#,
                Some((
                    vec![
                        item("회의", Some("3층"), Some("2027-02-28")),
                        item("검토", None, None),
                        item("공유", None, None),
                    ],
                    Whole,
                )),
            ),
        ];
        for (answer, expected) in cases {
            let expected = expected.map(|(items, read)| (AiDrafts::ActionItems { items }, read));
            assert_eq!(AiDraftKind::ActionItems.read(answer), expected, "{answer}");
        }
    }

    #[test]
    fn drafts_are_held_to_their_counts_and_lengths() {
        let long = "가".repeat(AI_ACTION_ITEM_NOTES_MAX_CHARS + 1);
        let written = format!(r#"{{"title":"{long}","notes":"{long}"}},"#).repeat(30);
        let Some((AiDrafts::ActionItems { items }, read)) =
            AiDraftKind::ActionItems.read(&format!("[{written}]"))
        else {
            panic!("action items");
        };
        assert_eq!(
            (items.len(), read),
            (AI_ACTION_ITEMS_MAX, DraftsRead::Beginning)
        );
        for item in items {
            assert_eq!(item.title.chars().count(), AI_ACTION_ITEM_TITLE_MAX_CHARS);
            assert!(item.title.ends_with('…'), "a cut title says so");
            let notes = item.notes.expect("notes");
            assert_eq!(notes.chars().count(), AI_ACTION_ITEM_NOTES_MAX_CHARS);
        }
        let cards = r#"{"kind":"qa","front":"질문","back":"답"},"#.repeat(30);
        let Some((AiDrafts::Flashcards { items }, read)) =
            AiDraftKind::Flashcards.read(&format!("[{cards}]"))
        else {
            panic!("flashcards");
        };
        let expected = (AI_FLASHCARD_DRAFTS_MAX, DraftsRead::Beginning);
        assert_eq!((items.len(), read), expected);
        // Nesting no parser follows ends the list; it does not end the server.
        let nested = format!(r#"[{{"title":"배포"}},{}"#, "[".repeat(100_000));
        let read = AiDraftKind::ActionItems.read(&nested).expect("a list");
        assert_eq!(read.1, DraftsRead::Beginning);
    }

    #[test]
    fn a_flashcard_is_drafted_only_if_one_like_it_could_be_made() {
        let too_long = "x".repeat(crate::fsrs::FSRS_CARD_TEXT_MAX_CHARS + 1);
        let answer = format!(
            r#"[{{"kind":"qa","front":" 소유권이란? ","back":"값의 주인"}},
                {{"kind":"qa","front":"답이 없는 질문","back":" "}},
                {{"kind":"cloze","front":"{{{{c2::빌림}}}}은 참조다"}},
                {{"kind":"cloze","front":"빈칸이 없다","back":"x"}},
                {{"kind":"essay","front":"a","back":"b"}},
                {{"kind":"qa","front":"\u0000","back":"b"}},
                {{"kind":"qa","front":"{too_long}","back":"b"}}]"#
        );
        let items = vec![
            card(FsrsCardKind::Qa, "소유권이란?", "값의 주인"),
            card(FsrsCardKind::Cloze, "{{c2::빌림}}은 참조다", ""),
        ];
        assert_eq!(
            AiDraftKind::Flashcards.read(&answer),
            Some((AiDrafts::Flashcards { items }, DraftsRead::Whole))
        );
    }

    #[test]
    fn an_excerpt_is_of_the_body_in_its_order_or_none() {
        let body = "소유권\n값에는 주인이 하나 있다.\n빌림\n참조로 빌린다.";
        for (excerpt, expected) in [
            ("소유권\n\n  주인이 하나 ", Some("소유권\n주인이 하나")),
            ("값에는\n빌린다.", Some("값에는\n빌린다.")),
            ("빌림\n소유권", None),
            ("소유권\n오늘의 일기", None),
            (" \n ", None),
        ] {
            assert_eq!(excerpt_of(body, excerpt).as_deref(), expected, "{excerpt}");
        }
    }

    #[test]
    fn drafts_are_made_of_an_excerpt_no_longer_than_a_document_and_a_rewrite_of_none() {
        for (action, chars, taken) in [
            (AiAction::ExtractActions, AI_MAX_CONTEXT_CHARS, true),
            (AiAction::DraftFlashcards, AI_MAX_CONTEXT_CHARS + 1, false),
            (AiAction::Improve, 1, false),
        ] {
            let request = AiAssistRequest {
                container_id: crate::new_id(),
                block_id: crate::new_id(),
                action,
                prompt: None,
                language: None,
                include_attachments: false,
                conversation_id: None,
                excerpt: Some("가".repeat(chars)),
            };
            assert_eq!(request.validate().is_ok(), taken, "{action:?} of {chars}");
        }
    }
}
