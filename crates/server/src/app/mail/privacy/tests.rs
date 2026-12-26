//! The notices' texts, in both languages and both parts of a message.

use super::*;
use crate::app::mail::{Invited, Place};

const CONTACT: PrivacyContact<'static> = PrivacyContact {
    policy: Some("https://fvoci.test/privacy?a=1&b=2"),
    server: "https://fvoci.test",
};
const MARKUP: &str = "<b>R&D</b> \"co\"\n'op'";

fn invitation(language: Language, role: WorkspaceRole) -> Content {
    let invited = Invited {
        inviter: "Ada",
        organization: MARKUP,
        place: matches!(role, WorkspaceRole::Guest).then_some(Place {
            kind: fvoci_model::ContainerKind::Board,
            title: "Plans",
        }),
    };
    Content::invitation("https://fvoci.test/invite/t", language, role, &invited)
        .with_invitation_notice(MARKUP, role, 7, &CONTACT)
}

/// The notice names the organization as the message does, in one line, escaped in
/// the HTML and not in the text, and the two parts say the same: why, what is kept
/// of the address for the link's kind, and where to ask; never a "workspace".
#[test]
fn an_invitation_says_where_its_address_came_from_in_both_parts() {
    for language in Language::ALL {
        for role in [WorkspaceRole::Member, WorkspaceRole::Guest] {
            let content = invitation(language, role);
            let line = "<b>R&D</b> \"co\" 'op'";
            assert!(content.plain.contains(line), "{}", content.plain);
            assert!(
                content
                    .html
                    .contains("&lt;b&gt;R&amp;D&lt;/b&gt; &quot;co&quot; &#39;op&#39;"),
                "{}",
                content.html
            );
            assert!(!content.html.contains("<b>R&D"), "{}", content.html);
            assert!(content.html.ends_with("</body></html>"));
            assert!(content.html.contains("<hr>"));
            assert!(content.plain.contains("https://fvoci.test/privacy?a=1&b=2"));
            assert!(
                content
                    .html
                    .contains("href=\"https://fvoci.test/privacy?a=1&amp;b=2\"")
            );
            for unsaid in ["workspace", "워크스페이스"] {
                assert!(!content.plain.to_lowercase().contains(unsaid));
            }
            let kept = match (language, role) {
                (Language::English, WorkspaceRole::Guest) => "one-use link made for you",
                (Language::English, _) => "deleted 7 days after that",
                (Language::Korean, WorkspaceRole::Guest) => "1회용 링크와 함께 저장",
                (Language::Korean, _) => "그 7일 뒤에 지웁니다",
            };
            assert!(content.plain.contains(kept), "{language:?} {role:?}");
            assert!(content.html.contains(kept), "{language:?} {role:?}");
            // The address itself is what is kept to count its invitations.
            let hour = match language {
                Language::English => {
                    "This address is also kept temporarily, for about an hour, to limit how many invitations it is sent."
                }
                Language::Korean => {
                    "한 주소로 보내는 초대 수를 제한하려고 이 주소를 약 1시간 임시로 보관합니다."
                }
            };
            assert!(content.plain.contains(hour), "{}", content.plain);
            assert!(content.html.contains(hour), "{}", content.html);
            // "Only" names both uses, and a guest's address has more of them.
            let only = match language {
                Language::English => {
                    "This address is used only to deliver this invitation and to limit how many invitations it is sent:"
                }
                Language::Korean => {
                    "이 주소는 이 초대를 전하고 한 주소로 보내는 초대 수를 제한하는 데에만 씁니다."
                }
            };
            for part in [&content.plain, &content.html] {
                assert_eq!(part.contains(only), role != WorkspaceRole::Guest, "{part}");
            }
            if role == WorkspaceRole::Guest {
                // What the kept address is for, and not what it is not: accepting the
                // link does not look at the address.
                let (shown, told, outbox, unsaid) = match language {
                    Language::English => (
                        "see it among their invitations",
                        "is told which organization gave the address",
                        "deleted 7 days after that",
                        "lets in only",
                    ),
                    Language::Korean => (
                        "초대 목록에서 보고",
                        "어느 조직이 이 주소를 주었는지 그 계정에 알리기",
                        "그 7일 뒤에 지우며",
                        "받는 분만 들어오도록",
                    ),
                };
                for said in [shown, told, outbox] {
                    assert!(content.plain.contains(said), "{language:?}: {said}");
                    assert!(content.html.contains(said), "{language:?}: {said}");
                }
                assert!(!content.plain.contains(unsaid), "{language:?}: {unsaid}");
                assert!(!content.plain.contains("used only"));
                assert!(!content.plain.contains("데에만"));
            }
            let law = match language {
                Language::English => "Articles 20 and 37",
                Language::Korean => "제20조·제37조",
            };
            assert!(content.plain.contains(law) && content.html.contains(law));
        }
    }
}

/// Without a privacy policy the operator of the server is who is asked.
#[test]
fn without_a_policy_the_operator_is_asked() {
    let contact = PrivacyContact {
        policy: None,
        server: "https://fvoci.test",
    };
    let content = Content::invitation(
        "https://fvoci.test/invite/t",
        Language::English,
        WorkspaceRole::Member,
        &Invited {
            inviter: "Ada",
            organization: "",
            place: None,
        },
    )
    .with_invitation_notice("", WorkspaceRole::Member, 7, &contact);
    assert!(
        content
            .plain
            .contains("a person in an organization entered")
    );
    assert!(
        content
            .plain
            .contains("Ask the operator of this server:\nhttps://fvoci.test")
    );
}

fn annual(language: Option<Language>, policy: Option<&str>) -> Content {
    annual_providing(language, policy, &Provision::None)
}

fn annual_providing(
    language: Option<Language>,
    policy: Option<&str>,
    provision: &Provision,
) -> Content {
    let sources = [
        CollectionSource::direct(1_700_000_000_000),
        CollectionSource::invitation(Some(MARKUP.to_owned()), 1_710_000_000_000),
        CollectionSource::oidc(
            Some("https://login.acme.example/tenant".to_owned()),
            None,
            1_720_000_000_000,
        ),
    ];
    Content::annual_privacy_notice(
        &AnnualNotice {
            year: 2026,
            sources: &sources,
            settings: "https://fvoci.test/?settings=privacy",
            contact: PrivacyContact {
                policy,
                server: "https://fvoci.test",
            },
            provision,
        },
        language,
    )
    .expect("every source has a day")
}

/// The yearly notice names the year, every source with its day, the settings and
/// the policy, in the person's language, or both for one who chose none.
#[test]
fn the_yearly_notice_tells_each_source_and_the_ways_to_stop_it() {
    let english = annual(Some(Language::English), Some("https://fvoci.test/privacy"));
    assert_eq!(english.language, Language::English);
    assert!(english.subject.contains("2026"), "{}", english.subject);
    for said in [
        "2023-11-14",
        "invited you (2024-03-09)",
        "(login.acme.example)",
        "An organization",
        "https://fvoci.test/?settings=privacy",
        "https://fvoci.test/privacy",
        "Article 37",
    ] {
        assert!(english.plain.contains(said), "{said}: {}", english.plain);
    }
    assert!(english.html.contains("&lt;b&gt;R&amp;D&lt;/b&gt;"));
    assert!(!english.plain.contains("개인정보"));

    let both = annual(None, None);
    assert_eq!(both.language, Language::Korean);
    assert!(both.subject.contains("2026년") && both.subject.contains("Your 2026"));
    assert!(both.plain.contains("제37조") && both.plain.contains("Article 37"));
    assert!(both.html.starts_with("<!doctype html><html lang=\"ko\">"));
    // Each part is read aloud in its own language, whatever the document's.
    let (korean, english) = both
        .html
        .split_once("</div><hr><div lang=\"en\"><h2 ")
        .expect("the English part after the Korean one");
    assert!(korean.contains("<div lang=\"ko\"><h1 "), "{korean}");
    assert!(korean.contains("제37조") && !korean.contains("Article 37"));
    assert!(english.contains("Article 37") && !english.contains("제37조"));
    assert!(
        both.plain
            .contains("이 서버의 운영자에게 문의해 주세요:\nhttps://fvoci.test")
    );
    assert!(!both.plain.contains("privacy policy:"));
}

/// The yearly notice says what was given to third parties, in both languages and both
/// parts: nothing, or what the operator's record lists, linked.
#[test]
fn the_yearly_notice_says_what_was_given_to_third_parties() {
    let none = annual_providing(None, None, &Provision::None);
    for said in [
        "we provided your personal data to no third party",
        "제3자에게 제공한 개인정보가 없습니다",
    ] {
        assert!(none.plain.contains(said), "{said}: {}", none.plain);
        assert!(none.html.contains(said), "{said}: {}", none.html);
    }
    let record = "https://fvoci.test/provision?y=2026&k=1";
    let listed = annual_providing(None, None, &Provision::Record(record.to_owned()));
    for said in [
        "is in this record:\nhttps://fvoci.test/provision?y=2026&k=1",
        "다음 기록에 있습니다:\nhttps://fvoci.test/provision?y=2026&k=1",
    ] {
        assert!(listed.plain.contains(said), "{said}: {}", listed.plain);
    }
    assert_eq!(
        listed
            .html
            .matches("href=\"https://fvoci.test/provision?y=2026&amp;k=1\"")
            .count(),
        2,
        "{}",
        listed.html
    );
    assert!(!listed.plain.contains("no third party"));
    assert!(!listed.plain.contains("제공한 개인정보가 없습니다"));
}
