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
        .with_invitation_notice(MARKUP, role, &CONTACT)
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
                (Language::English, _) => "is not stored",
                (Language::Korean, WorkspaceRole::Guest) => "1회용 링크와 함께 저장",
                (Language::Korean, _) => "저장하지 않습니다",
            };
            assert!(content.plain.contains(kept), "{language:?} {role:?}");
            assert!(content.html.contains(kept), "{language:?} {role:?}");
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
    .with_invitation_notice("", WorkspaceRole::Member, &contact);
    assert!(
        content
            .plain
            .contains("an administrator of an organization")
    );
    assert!(
        content
            .plain
            .contains("Ask the operator of this server:\nhttps://fvoci.test")
    );
}

fn annual(language: Option<Language>, policy: Option<&str>) -> Content {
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
        },
        language,
    )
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
    assert!(
        both.plain
            .contains("이 서버의 운영자에게 문의하세요:\nhttps://fvoci.test")
    );
    assert!(!both.plain.contains("privacy policy:"));
}
