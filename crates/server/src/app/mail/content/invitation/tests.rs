use fvoci_model::{ContainerKind, WorkspaceRole};

use super::super::UNSAID;
use super::*;

/// Who invites and to what, with names as plain as a test can make them.
const ADA: Invited<'static> = Invited {
    inviter: "Ada",
    organization: "Acme",
    place: None,
};

/// Every invitation a test makes: both languages, every role, a link to the
/// organization and one to each kind of place in it.
fn invitations_of(invited: &Invited<'_>) -> Vec<(Language, WorkspaceRole, Content)> {
    let mut made = Vec::new();
    for language in [Language::English, Language::Korean] {
        for role in [
            WorkspaceRole::Admin,
            WorkspaceRole::Member,
            WorkspaceRole::Guest,
        ] {
            let places = [None, Some(ContainerKind::Board), Some(ContainerKind::Wiki)]
                .into_iter()
                .chain([Some(ContainerKind::Course)]);
            for kind in places {
                let invited = Invited {
                    place: kind.map(|kind| Place {
                        kind,
                        title: "Roadmap",
                    }),
                    ..*invited
                };
                let content =
                    Content::invitation("https://example.test/invite/t", language, role, &invited);
                made.push((language, role, content));
            }
        }
    }
    made
}

#[test]
fn invitations_name_no_workspace_in_either_language() {
    for (language, role, content) in invitations_of(&ADA) {
        for text in [content.subject.as_str(), &content.plain, &content.html] {
            let text = text.to_lowercase();
            for word in UNSAID {
                assert!(
                    !text.contains(word),
                    "{language:?} {role:?}: {word} in {text}"
                );
            }
        }
    }
    // Nor does a link to an organization that was given no name.
    let unnamed = Invited {
        inviter: "",
        organization: "",
        place: None,
    };
    for (language, role, content) in invitations_of(&unnamed) {
        let text = format!("{} {} {}", content.subject, content.plain, content.html);
        for word in UNSAID {
            assert!(
                !text.to_lowercase().contains(word),
                "{language:?} {role:?}: {word} in {text}"
            );
        }
    }
}

#[test]
fn an_invitation_says_who_invites_and_to_what_in_its_subject_and_its_text() {
    let board = Invited {
        place: Some(Place {
            kind: ContainerKind::Board,
            title: "Roadmap",
        }),
        ..ADA
    };
    let wiki = Invited {
        place: Some(Place {
            kind: ContainerKind::Wiki,
            title: "Handbook",
        }),
        ..ADA
    };
    let course = Invited {
        place: Some(Place {
            kind: ContainerKind::Course,
            title: "Rust 101",
        }),
        ..ADA
    };
    for (language, invited, said) in [
        (Language::English, ADA, "Ada invited you to Acme"),
        (
            Language::English,
            board,
            "Ada invited you to the board “Roadmap” of Acme",
        ),
        (
            Language::English,
            wiki,
            "Ada invited you to the wiki “Handbook” of Acme",
        ),
        (
            Language::English,
            course,
            "Ada invited you to the course “Rust 101” of Acme",
        ),
        (Language::Korean, ADA, "Ada 님이 Acme에 초대했습니다"),
        (
            Language::Korean,
            board,
            "Ada 님이 Acme의 보드 “Roadmap”에 초대했습니다",
        ),
        (
            Language::Korean,
            wiki,
            "Ada 님이 Acme의 위키 “Handbook”에 초대했습니다",
        ),
        (
            Language::Korean,
            course,
            "Ada 님이 Acme의 학습 과정 “Rust 101”에 초대했습니다",
        ),
    ] {
        let content = Content::invitation(
            "https://example.test/invite/t",
            language,
            WorkspaceRole::Member,
            &invited,
        );
        assert_eq!(content.subject, said, "the subject");
        assert!(
            content.plain.starts_with(&format!("{said}\n\n")),
            "the text leads with it: {}",
            content.plain
        );
        assert!(content.plain.contains("https://example.test/invite/t"));
        assert!(content.html.contains(said), "{}", content.html);
        assert!(
            content
                .html
                .contains(&format!("aria-hidden=\"true\">{said}</div>")),
            "the preview says it too: {}",
            content.html
        );
        assert!(
            content
                .html
                .contains(&format!("lang=\"{}\"", language.tag())),
            "{}",
            content.html
        );
    }
}

#[test]
fn an_invitation_without_names_says_so_without_naming_a_workspace() {
    let unnamed = Invited {
        inviter: " \r\n\t",
        organization: "\u{200B}\u{202E}",
        place: Some(Place {
            kind: ContainerKind::Board,
            title: "",
        }),
    };
    let member = Invited {
        place: None,
        ..unnamed
    };
    for (language, invited, said) in [
        (
            Language::English,
            member,
            "Someone invited you to their organization",
        ),
        (Language::Korean, member, "누군가 님이 조직에 초대했습니다"),
        (
            Language::English,
            unnamed,
            "Someone invited you to the board “Untitled” of their organization",
        ),
        (
            Language::Korean,
            unnamed,
            "누군가 님이 조직의 보드 “제목 없음”에 초대했습니다",
        ),
    ] {
        let content = Content::invitation(
            "https://example.test/invite/t",
            language,
            WorkspaceRole::Member,
            &invited,
        );
        assert_eq!(content.subject, said);
        // Who and which organization are not known, so no row says them; the board has one.
        let (inviter, organization, board) = match language {
            Language::English => ("Invited by", "Organization", "Board: Untitled"),
            Language::Korean => ("초대한 사람", "조직", "보드: 제목 없음"),
        };
        for label in [inviter, organization] {
            assert!(
                !content.plain.contains(&format!("{label}: ")),
                "{}",
                content.plain
            );
            assert!(
                !content.html.contains(&format!(">{label}</td>")),
                "{}",
                content.html
            );
        }
        assert_eq!(content.plain.contains(board), invited.place.is_some());
    }
}

#[test]
fn a_title_of_marks_that_show_nothing_is_no_title_and_the_kind_is_named_in_each_language() {
    for (kind, english, korean) in [
        (ContainerKind::Board, "board", "보드"),
        (ContainerKind::Wiki, "wiki", "위키"),
        (ContainerKind::Course, "course", "학습 과정"),
    ] {
        for (title, kept) in [
            // The Hangul filler is a letter that shows nothing: the title is none.
            ("\u{3164}", None),
            ("\u{FFA0}\u{2800}\u{00AD}", None),
            // The Arabic letter mark goes, what is beside it stays.
            ("Plan\u{061C}ning", Some("Planning")),
        ] {
            let invited = Invited {
                inviter: "Ada",
                organization: "The Firm",
                place: Some(Place { kind, title }),
            };
            let subject = |language| {
                Content::invitation(
                    "https://example.test/invite/t",
                    language,
                    WorkspaceRole::Guest,
                    &invited,
                )
                .subject
            };
            assert_eq!(
                subject(Language::English),
                format!(
                    "Ada invited you to the {english} “{}” of The Firm",
                    kept.unwrap_or("Untitled")
                )
            );
            assert_eq!(
                subject(Language::Korean),
                format!(
                    "Ada 님이 The Firm의 {korean} “{}”에 초대했습니다",
                    kept.unwrap_or("제목 없음")
                )
            );
        }
    }
}

/// What a person can write as a name, to make a message say what they like.
const MALLORY: &str =
    "Mallory\r\nBcc: victim@example.test\u{202E}\0 <script>alert(1)</script> & \"co\" 'op'";

#[test]
fn the_names_in_an_invitation_are_one_clean_line_and_are_escaped_in_the_html() {
    let hostile = Invited {
        inviter: MALLORY,
        organization: MALLORY,
        place: Some(Place {
            kind: ContainerKind::Board,
            title: MALLORY,
        }),
    };
    for language in [Language::English, Language::Korean] {
        let content = Content::invitation(
            "https://example.test/invite/t",
            language,
            WorkspaceRole::Guest,
            &hostile,
        );
        // A subject is one header: nothing of a name starts another.
        assert!(
            !content.subject.contains(['\r', '\n', '\0', '\u{202E}']),
            "{:?}",
            content.subject
        );
        let lead = content.plain.lines().next().expect("a first line");
        assert_eq!(lead, content.subject, "the lead is the subject, whole");
        assert!(
            !content.plain.contains(['\0', '\u{202E}'])
                && !content.html.contains(['\0', '\u{202E}']),
            "no control or direction mark reaches the text"
        );
        assert!(
            content
                .subject
                .contains("Mallory Bcc: victim@example.test <script>"),
            "the line breaks are spaces, and the words are kept: {:?}",
            content.subject
        );
        // The mail starts no other header from the text either.
        assert!(
            !content.plain.contains('\r'),
            "no carriage return: {:?}",
            content.plain
        );
    }
}

#[test]
fn the_names_in_an_invitation_are_escaped_for_markup_in_the_html_and_not_in_the_text() {
    const MARKUP: &str = "<b>R&D</b> \"co\" 'op'";
    // An apostrophe is `&#39;`, which HTML 4 readers know, and never `&apos;`.
    const IRISH: &str = "O'Brien &apos; Co";
    let invited = Invited {
        inviter: MARKUP,
        organization: IRISH,
        place: Some(Place {
            kind: ContainerKind::Wiki,
            title: MARKUP,
        }),
    };
    for language in [Language::English, Language::Korean] {
        let content = Content::invitation(
            "https://example.test/invite/t",
            language,
            WorkspaceRole::Guest,
            &invited,
        );
        assert!(!content.html.contains("<b>"), "{}", content.html);
        for escaped in [
            "&lt;b&gt;R&amp;D&lt;/b&gt; &quot;co&quot; &#39;op&#39;",
            "O&#39;Brien &amp;apos; Co",
        ] {
            assert!(
                content.html.contains(escaped),
                "{escaped}: {}",
                content.html
            );
        }
        assert!(!content.html.contains("&apos;"), "{}", content.html);
        assert!(content.plain.contains(MARKUP), "{}", content.plain);
        assert!(content.plain.contains(IRISH), "{}", content.plain);
    }
}
