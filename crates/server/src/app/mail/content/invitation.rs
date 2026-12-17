//! Invitation mail template and invitee summary formatting.

use fvoci_model::ContainerKind;

use super::{Content, PLACE_LONGEST, one_line};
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
        let summary = invited.summary(language);
        let intro = match language {
            Language::English => "Use this invitation link to join:",
            Language::Korean => "다음 초대 링크로 참여하세요:",
        };
        let ending = match (language, role) {
            (Language::English, fvoci_model::WorkspaceRole::Guest) => {
                "This link is yours alone: it brings you to one board or wiki and can be used once. It ends when the invitation does. If you were not expecting this invitation, ignore this message."
            }
            (Language::Korean, fvoci_model::WorkspaceRole::Guest) => {
                "이 링크는 받는 분만을 위한 것으로, 보드나 위키 하나에 한 번 들어올 수 있습니다. 초대가 끝나면 함께 끝납니다. 초대를 기다리지 않았다면 이 메일을 무시하세요."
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
                "구성원으로 참여하는 링크입니다. 원래 만료일을 유지합니다. 초대를 기다리지 않았다면 이 메일을 무시하세요."
            }
        };
        Self::letter(
            summary.clone(),
            Some(&summary),
            intro,
            ending,
            link,
            language,
        )
    }
}

impl Invited<'_> {
    /// The sentence that says who invites and to what: the subject of the message and
    /// its first line. It names no "workspace": to who is invited it is the organization.
    pub(super) fn summary(&self, language: Language) -> String {
        let inviter = match (one_line(self.inviter, INVITER_LONGEST), language) {
            (name, _) if !name.is_empty() => name,
            (_, Language::Korean) => "누군가".to_owned(),
            (_, Language::English) => "Someone".to_owned(),
        };
        let organization = match (one_line(self.organization, PLACE_LONGEST), language) {
            (name, _) if !name.is_empty() => name,
            (_, Language::Korean) => "조직".to_owned(),
            (_, Language::English) => "their organization".to_owned(),
        };
        let Some(place) = self.place else {
            return match language {
                Language::Korean => format!("{inviter} 님이 {organization}에 초대했습니다"),
                Language::English => format!("{inviter} invited you to {organization}"),
            };
        };
        let title = match (one_line(place.title, PLACE_LONGEST), language) {
            (title, _) if !title.is_empty() => title,
            (_, Language::Korean) => "제목 없음".to_owned(),
            (_, Language::English) => "Untitled".to_owned(),
        };
        match language {
            Language::Korean => {
                let kind = match place.kind {
                    ContainerKind::Board => "보드",
                    ContainerKind::Wiki => "위키",
                    ContainerKind::Course => "학습 과정",
                    ContainerKind::Diary => "다이어리",
                    ContainerKind::Trip => "여행 일정",
                    ContainerKind::Journal => "저널",
                };
                format!("{inviter} 님이 {organization}의 {kind} “{title}”에 초대했습니다")
            }
            Language::English => {
                let kind = match place.kind {
                    ContainerKind::Board => "board",
                    ContainerKind::Wiki => "wiki",
                    ContainerKind::Course => "course",
                    ContainerKind::Diary => "diary",
                    ContainerKind::Trip => "trip",
                    ContainerKind::Journal => "journal",
                };
                format!("{inviter} invited you to the {kind} “{title}” of {organization}")
            }
        }
    }
}

#[cfg(test)]
mod tests;
