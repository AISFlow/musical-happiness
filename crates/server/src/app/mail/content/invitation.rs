//! Invitation mail template and invitee summary formatting.

use fvoci_model::ContainerKind;

use super::{Action, Card, Content, DetailRow, PLACE_LONGEST, one_line};
use crate::app::language::Language;

/// The longest a name may be in a message, in characters: the name of a person.
const INVITER_LONGEST: usize = 40;

/// What an invitation's message says of who invites and to what, as the page the link
/// opens does (`InvitationPreview`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Invited<'a> {
    /// The name of whoever made the link the message carries.
    pub(crate) inviter: &'a str,
    /// The name of the workspace the link leads into: the organization, to who reads
    /// it. Empty if it was given none.
    pub(crate) organization: &'a str,
    /// For a guest: the board, wiki or course the link leads to.
    pub(crate) place: Option<Place<'a>>,
}

/// The board, wiki or course a guest's link leads to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place<'a> {
    pub(crate) kind: fvoci_model::ContainerKind,
    /// Its title. Empty if it has none.
    pub(crate) title: &'a str,
}

/// Sanitized single-line invitation fields shared by subject, heading, and metadata box.
struct SanitizedInvited {
    /// `None` for an inviter without a name: the summary says "Someone", and no row does.
    inviter: Option<String>,
    /// `None` for an organization that was given no name.
    organization: Option<String>,
    place: Option<SanitizedPlace>,
}

/// The place of a [`SanitizedInvited`], in the message's language.
struct SanitizedPlace {
    /// What it is, within a sentence ("board").
    kind: &'static str,
    /// What it is, as the label of its row ("Board").
    label: &'static str,
    title: String,
}

impl Content {
    /// The message of an invitation: it says who invites, to what, and the link.
    ///
    /// The names in `invited` are written by people (a display name, the title of a
    /// workspace or a board): each is made one plain line first ([`one_line`]), so that
    /// none of them breaks the subject into another header, hides behind a control
    /// character, or reads as markup.
    pub(crate) fn invitation(
        link: &str,
        language: Language,
        role: fvoci_model::WorkspaceRole,
        invited: &Invited<'_>,
    ) -> Self {
        let parts = invited.sanitized(language);
        let summary = parts.summary(language);
        let (intro, button, inviter_label, org_label) = match language {
            Language::English => (
                "Open the link below to join.",
                "Accept invitation",
                "Invited by",
                "Organization",
            ),
            Language::Korean => (
                "아래 링크를 열어 초대에 참여해 주세요.",
                "초대 수락하기",
                "초대한 사람",
                "조직",
            ),
        };
        let ending = match (language, role) {
            (Language::English, fvoci_model::WorkspaceRole::Guest) => {
                "This link is yours alone: it brings you to one board or wiki and can be used once. It ends when the invitation does. If you were not expecting this invitation, ignore this message."
            }
            (Language::Korean, fvoci_model::WorkspaceRole::Guest) => {
                "이 링크는 받는 분만을 위한 1회용 링크로, 보드나 위키 하나에 한 번 들어올 수 있으며 초대가 끝나면 함께 끝납니다. 초대를 기다리지 않으셨다면 이 메일을 무시하셔도 됩니다."
            }
            (
                Language::English,
                fvoci_model::WorkspaceRole::Admin | fvoci_model::WorkspaceRole::Member,
            ) => {
                "You join as a member. The link keeps the expiry it was made with. If you were not expecting this invitation, ignore this message."
            }
            (
                Language::Korean,
                fvoci_model::WorkspaceRole::Admin | fvoci_model::WorkspaceRole::Member,
            ) => {
                "구성원으로 참여하는 링크이며 원래 설정된 만료일을 유지합니다. 초대를 기다리지 않으셨다면 이 메일을 무시하셔도 됩니다."
            }
        };
        let details: Vec<DetailRow<'_>> = [
            (inviter_label, parts.inviter.as_deref()),
            (org_label, parts.organization.as_deref()),
        ]
        .into_iter()
        .chain(
            parts
                .place
                .iter()
                .map(|place| (place.label, Some(place.title.as_str()))),
        )
        .filter_map(|(label, value)| value.map(|value| DetailRow { label, value }))
        .collect();
        Self::card(Card {
            language,
            subject: summary.clone(),
            heading: &summary,
            preheader: &summary,
            paragraphs: &[intro],
            details: &details,
            action: Some(Action {
                label: button,
                url: link,
            }),
            ending: Some(ending),
            plain_lead: Some(&summary),
        })
    }
}

impl Invited<'_> {
    /// Normalizes every user-authored field to one bounded line.
    fn sanitized(&self, language: Language) -> SanitizedInvited {
        let named = |name: &str, longest| {
            Some(one_line(name, longest)).filter(|name: &String| !name.is_empty())
        };
        let place = self.place.map(|place| {
            let title = match (one_line(place.title, PLACE_LONGEST), language) {
                (title, _) if !title.is_empty() => title,
                (_, Language::Korean) => "제목 없음".to_owned(),
                (_, Language::English) => "Untitled".to_owned(),
            };
            let (kind, label) = place_labels(place.kind, language);
            SanitizedPlace { kind, label, title }
        });
        SanitizedInvited {
            inviter: named(self.inviter, INVITER_LONGEST),
            organization: named(self.organization, PLACE_LONGEST),
            place,
        }
    }

    /// The sentence that says who invites and to what: the subject of the message and
    /// its first line. It names no "workspace": to who is invited it is the organization.
    #[cfg(test)]
    pub(super) fn summary(&self, language: Language) -> String {
        self.sanitized(language).summary(language)
    }
}

impl SanitizedInvited {
    fn summary(&self, language: Language) -> String {
        let (someone, somewhere) = match language {
            Language::Korean => ("누군가", "조직"),
            Language::English => ("Someone", "their organization"),
        };
        let inviter = self.inviter.as_deref().unwrap_or(someone);
        let organization = self.organization.as_deref().unwrap_or(somewhere);
        match (&self.place, language) {
            (None, Language::Korean) => format!("{inviter} 님이 {organization}에 초대했습니다"),
            (None, Language::English) => format!("{inviter} invited you to {organization}"),
            (Some(SanitizedPlace { kind, title, .. }), Language::Korean) => {
                format!("{inviter} 님이 {organization}의 {kind} “{title}”에 초대했습니다")
            }
            (Some(SanitizedPlace { kind, title, .. }), Language::English) => {
                format!("{inviter} invited you to the {kind} “{title}” of {organization}")
            }
        }
    }
}

/// What `kind` is called in `language`: within a sentence, and as the label of a row.
const fn place_labels(kind: ContainerKind, language: Language) -> (&'static str, &'static str) {
    match (language, kind) {
        (Language::Korean, ContainerKind::Board) => ("보드", "보드"),
        (Language::Korean, ContainerKind::Wiki) => ("위키", "위키"),
        (Language::Korean, ContainerKind::Course) => ("학습 과정", "학습 과정"),
        (Language::Korean, ContainerKind::Diary) => ("다이어리", "다이어리"),
        (Language::Korean, ContainerKind::Trip) => ("여행 일정", "여행 일정"),
        (Language::Korean, ContainerKind::Journal) => ("저널", "저널"),
        (Language::English, ContainerKind::Board) => ("board", "Board"),
        (Language::English, ContainerKind::Wiki) => ("wiki", "Wiki"),
        (Language::English, ContainerKind::Course) => ("course", "Course"),
        (Language::English, ContainerKind::Diary) => ("diary", "Diary"),
        (Language::English, ContainerKind::Trip) => ("trip", "Trip"),
        (Language::English, ContainerKind::Journal) => ("journal", "Journal"),
    }
}

#[cfg(test)]
mod tests;
