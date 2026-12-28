//! Existing invitation links sent as individual messages under their original permissions.

use std::collections::BTreeSet;
use std::time::Duration;

use serde_json::Value;

use crate::common::{ORG_NAME, ROOT_WORKSPACE_ID, Setup, TestServer};
use crate::fake_smtp::{FakeSmtp, Received};
use crate::steps::Steps;

/// A server that sends its mail to the sink, its steps, and the sink. A first link into the
/// root workspace is made by the first user: `{link}`, with its `{token}`.
async fn mailing(setup: Setup) -> (TestServer, FakeSmtp, Steps) {
    let smtp = FakeSmtp::start_on(0).await;
    mailing_by(setup.smtp(smtp.settings()), smtp).await
}

async fn mailing_by(setup: Setup, smtp: FakeSmtp) -> (TestServer, FakeSmtp, Steps) {
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.name("root-workspace", ROOT_WORKSPACE_ID);
    let asked = r#"
POST {root}/invitations {"role": "member"} => 201 | link=/id | token=/token"#;
    steps.run(asked).await;
    (ts, smtp, steps)
}

/// The first user makes a guest link, `{link}` with its `{token}`, to a board of theirs,
/// `{board}`.
async fn guest_link(steps: &mut Steps) {
    let asked = r#"
POST {root}/boards {"visibility": "open", "title": "Plans"} => 201 | board=/id
POST {root}/invitations {"role": "guest", "containerId": "{board}", "containerRole": "commenter"} => 201
  | link=/id | token=/token"#;
    steps.run(asked).await;
}

/// The messages that were sent, `count` and no more.
async fn sent(ts: &TestServer, smtp: &FakeSmtp, count: usize) -> Vec<Received> {
    smtp.received(count).await;
    let finished = ts.app.finish_background(Duration::from_secs(10)).await;
    assert!(finished, "the mail is sent");
    let messages = smtp.messages().await;
    assert_eq!(messages.len(), count, "the messages sent");
    messages
}

/// The message to `recipient`: they are delivered at once and none of them waits for the
/// other, so which arrives first is not the order they were asked in.
fn sent_to<'m>(messages: &'m [Received], recipient: &str) -> &'m Received {
    let mut messages = messages.iter();
    let message = messages.find(|message| message.recipient == recipient);
    message.unwrap_or_else(|| panic!("a message to {recipient}"))
}

/// Checks what a message says and what it does not.
#[track_caller]
fn check_says(message: &Received, said: &[&str], unsaid: &[&str]) {
    let to = &message.recipient;
    for words in said {
        assert!(message.decoded.contains(words), "{to} is told {words}");
    }
    for words in unsaid {
        assert!(!message.decoded.contains(words), "{to} is told {words}");
    }
}

async fn end(ts: TestServer, smtp: FakeSmtp) {
    ts.teardown().await;
    smtp.stop().await;
}

#[tokio::test]
async fn invitation_mail_delivers_the_same_link_privately_in_recipient_or_sender_language() {
    let (ts, smtp, mut steps) = mailing(Setup::native()).await;
    let asked = r#"
member: PATCH /users/me/settings {"language": "ko"} => 200
GET {root}/invitations => 200 | links=/
POST {root}/invitations/mail {"token": "{token}", "language": "en",
  "recipients": ["user2@sample.com", "outside@example.test", " outside@example.test "]} => 204"#;
    steps.run(asked).await;
    // Duplicates receive one message.
    let messages = sent(&ts, &smtp, 2).await;
    let invite = steps.filled("/invite/{token}");
    let maker = ts.client.me().await.id;
    // Where the address came from and what is kept of it (PIPA Article 20).
    let korean = [
        "lang=\"ko\"",
        &format!("이 메일을 받은 이유: {ORG_NAME}에 속한 사람이"),
        "그 7일 뒤에 지웁니다",
        "이 서버의 운영자에게 요청해 주세요",
    ];
    let english = [
        "lang=\"en\"",
        &format!("a person in {ORG_NAME} entered this address"),
        "deleted 7 days after that",
        "Ask the operator of this server",
    ];
    for (recipient, other, notice) in [
        ("user2@sample.com", "outside@example.test", korean),
        ("outside@example.test", "user2@sample.com", english),
    ] {
        let message = sent_to(&messages, recipient);
        assert!(message.decoded.contains(&invite), "the link to {recipient}");
        let ids = [steps.named("link"), &maker, ROOT_WORKSPACE_ID];
        check_says(message, &notice, &ids);
        assert!(
            !message.message.contains(other),
            "{recipient} alone is named"
        );
    }
    let asked = r#"
# Mail leaves every invitation and its use count unchanged.
GET {root}/invitations => 200 | is {links}
nobody: POST /invitations/preview {"token": "{token}"} => 200"#;
    steps.run(asked).await;
    end(ts, smtp).await;
}

#[tokio::test]
async fn invitation_mail_rejects_unauthorized_foreign_revoked_and_injected_requests() {
    let (ts, smtp, mut steps) = mailing(Setup::native()).await;
    let asked = r#"
nobody: POST {root}/invitations/mail {"token": "{token}", "recipients": ["outside@example.test"]} => 401
member: POST {root}/invitations/mail {"token": "{token}", "recipients": ["outside@example.test"]} => 403
POST {ws}/invitations/mail {"token": "{token}", "recipients": ["outside@example.test"]} => 404
POST {root}/invitations/mail {"token": "{token}", "recipients": []} => 400
POST {root}/invitations/mail {"token": "{token}", "recipients": ["valid@example.test", "bad..dots@example.test"]}
  => 400
POST {root}/invitations/mail {"token": "{token}",
  "recipients": ["valid@example.test", "victim@example.test\r\nBcc: other@example.test"]} => 400
DELETE {root}/invitations/{link} => 204
POST {root}/invitations/mail {"token": "{token}", "recipients": ["outside@example.test"]} => 404"#;
    steps.run(asked).await;
    sent(&ts, &smtp, 0).await;
    end(ts, smtp).await;
}

#[tokio::test]
async fn invitation_mail_sends_guest_links_and_stops_when_guests_are_disabled() {
    let (ts, smtp, mut steps) = mailing(Setup::native()).await;
    guest_link(&mut steps).await;
    let asked = r#"
GET {root}/invitations => 200 | some {"id": "{link}", "maxUses": 1}
POST {root}/invitations/mail {"token": "{token}", "recipients": ["guest@example.test"], "language": "en"} => 204"#;
    steps.run(asked).await;
    let mail = sent(&ts, &smtp, 1).await;
    let said = ["used once", "one-use link made for you"];
    check_says(&mail[0], &said, &[steps.named("board")]);
    let asked = r#"
PUT {root}/guest-invitations {"enabled": false} => 200
POST {root}/invitations/mail {"token": "{token}", "recipients": ["guest@example.test"], "language": "en"} => 404"#;
    steps.run(asked).await;
    end(ts, smtp).await;
}

#[tokio::test]
async fn invitation_mail_requires_smtp_but_plain_links_still_work() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let asked = r#"
POST {root}/invitations {"role": "member"} => 201 | token=/token
POST {root}/invitations/mail {"token": "{token}", "recipients": ["outside@example.test"]} => 404
nobody: POST /invitations/preview {"token": "{token}"} => 200"#;
    steps.run(asked).await;
    ts.teardown().await;
}

#[tokio::test]
async fn invitation_mail_cannot_use_another_organizations_token() {
    let open = Setup::native().configure(|config| "open".clone_into(&mut config.org_creation));
    let (ts, smtp, mut steps) = mailing(open).await;
    let asked = r#"
nobody: POST /register {"organizationName": "Another organization", "username": "mail-other-org",
  "email": "other-org@example.test", "password": "Other-password"} => 201"#;
    steps.run(asked).await;
    let mut other = ts.anonymous();
    let signed_in = other
        .login("other-org@example.test", "Other-password")
        .await;
    signed_in.check_no_content();
    steps.person("other", &other);
    let asked = r#"
other: GET /users/me/workspaces => 200 | own=/0/id
other: POST /w/{own}/invitations {"role": "member"} => 201 | token=/token
POST {root}/invitations/mail {"token": "{token}", "recipients": ["outside@example.test"]} => 404
POST /w/{own}/invitations/mail {"token": "{token}", "recipients": ["outside@example.test"]} => 404"#;
    steps.run(asked).await;
    sent(&ts, &smtp, 0).await;
    end(ts, smtp).await;
}

#[tokio::test]
async fn invitation_mail_preserves_distinct_case_sensitive_mailboxes() {
    let (ts, smtp, mut steps) = mailing(Setup::native()).await;
    let asked = r#"
POST {root}/invitations/mail {"token": "{token}",
  "recipients": ["Smith@example.test", "smith@example.test", " Smith@example.test ", "smith@EXAMPLE.test"]} => 204"#;
    steps.run(asked).await;
    let messages = sent(&ts, &smtp, 2).await;
    let recipients = messages.iter().map(|message| message.recipient.as_str());
    assert_eq!(
        recipients.collect::<BTreeSet<_>>(),
        BTreeSet::from(["Smith@example.test", "smith@example.test"]),
        "local-part case identifies a mailbox; a domain is the same in any case"
    );
    end(ts, smtp).await;
}

#[tokio::test]
async fn invitation_mail_without_the_recipients_language_is_written_in_the_senders() {
    let (ts, smtp, mut steps) = mailing(Setup::native()).await;
    let asked = r#"
PATCH /users/me/settings {"language": "ko"} => 200
member: PATCH /users/me/settings {"language": "ja"} => 200
POST {root}/invitations/mail {"token": "{token}", "language": "en",
  "recipients": ["user2@sample.com", "outside@example.test"]} => 204"#;
    steps.run(asked).await;
    // The sender's setting before the screen's language.
    for message in sent(&ts, &smtp, 2).await {
        check_says(&message, &["lang=\"ko\""], &[]);
    }
    // With no setting of either, the screen's language.
    let asked = r#"
PATCH /users/me/settings {"language": "auto"} => 200
POST {root}/invitations/mail {"token": "{token}", "recipients": ["user2@sample.com"], "language": "ko-KR"} => 204"#;
    steps.run(asked).await;
    let messages = sent(&ts, &smtp, 3).await;
    check_says(&messages[2], &["lang=\"ko\""], &[]);
    end(ts, smtp).await;
}

/// The tokens of the invitation links in `message`, in the order they appear.
pub(crate) fn invite_tokens(message: &Received) -> Vec<String> {
    let of_token = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    let links = message.decoded.split("/invite/").skip(1);
    let mut tokens: Vec<String> = links
        .map(|rest| rest.chars().take_while(of_token).collect())
        .collect();
    tokens.dedup();
    tokens
}

/// The token of the one link in `message`.
#[track_caller]
fn its_token(message: &Received) -> String {
    let mut tokens = invite_tokens(message);
    assert_eq!(tokens.len(), 1, "one link in each message");
    tokens.remove(0)
}

#[tokio::test]
async fn guest_invitation_mail_gives_each_recipient_a_one_use_link_of_their_own() {
    let (ts, smtp, mut steps) = mailing(Setup::native()).await;
    guest_link(&mut steps).await;
    let asked = r#"
POST {root}/invitations/mail {"token": "{token}",
  "recipients": ["g1@example.test", "g2@example.test", "g3@example.test"]} => 204
nobody: POST /invitations/preview {"token": "{token}"} => 200"#;
    steps.run(asked).await;
    let messages = sent(&ts, &smtp, 3).await;
    let tokens: BTreeSet<String> = messages.iter().map(its_token).collect();
    assert_eq!(tokens.len(), 3, "every recipient has a link of their own");
    assert!(
        !tokens.contains(steps.named("token")),
        "the link that was made stays its maker's"
    );
    for token in tokens {
        steps.name_redacted("mailed", token);
        let asked = r#"
nobody: POST /invitations/preview {"token": "{mailed}"} => 200"#;
        steps.run(asked).await;
    }
    let links = steps.run("GET {root}/invitations => 200").await;
    let links: Vec<Value> = links.ok_json();
    let (made, others): (Vec<&Value>, Vec<&Value>) = links
        .iter()
        .filter(|link| link["role"] == "guest")
        .partition(|link| link["id"] != steps.named("link"));
    assert_eq!((made.len(), others.len()), (3, 1), "three and the first");
    for link in made {
        assert_eq!(link["containerId"], steps.named("board"));
        assert_eq!(link["containerRole"], "commenter");
        assert_eq!(link["maxUses"], 1);
        assert_eq!(link["uses"], 0);
        assert!(!link["expiresAt"].is_null(), "it ends");
        for member in ["containerRole", "expiresAt"] {
            assert_eq!(link[member], others[0][member], "the invitation's own");
        }
    }
    end(ts, smtp).await;
}

#[tokio::test]
async fn a_guest_link_mailed_by_another_inviter_is_made_by_the_sender_and_gone_when_refused() {
    let (ts, smtp, mut steps) = mailing(Setup::native()).await;
    steps.name("sender", ts.client.me().await.id);
    let asked = r#"
member: POST {root}/boards {"workspaceId": "{root-workspace}", "visibility": "private", "title": "Plans"} => 201
  | board=/id
member: POST {root}/containers/{board}/members {"userId": "{sender}", "role": "admin"} => 200
member: POST {root}/invitations {"role": "guest", "containerId": "{board}"} => 201 | link=/id | token=/token
  | /createdBy not "{sender}""#;
    steps.run(asked).await;
    smtp.reject_next(1);
    let asked = r#"
POST {root}/invitations/mail {"token": "{token}", "recipients": ["refused@example.test", "taken@example.test"]}
  => 204"#;
    steps.run(asked).await;
    // One was refused for good, and the link of its message went with it.
    let messages = sent(&ts, &smtp, 1).await;
    let links = steps.run("GET {root}/invitations => 200").await;
    let mut links: Vec<Value> = links.ok_json();
    links.retain(|link| link["containerId"] == steps.named("board"));
    links.retain(|link| link["id"] != steps.named("link"));
    let makers: Vec<&Value> = links.iter().map(|link| &link["createdBy"]).collect();
    assert_eq!(makers, [steps.named("sender")], "who sent it made it");
    steps.name_redacted("mailed", its_token(&messages[0]));
    let asked = r#"
nobody: POST /invitations/preview {"token": "{mailed}"} => 200"#;
    steps.run(asked).await;
    end(ts, smtp).await;
}

/// A guest link to a wiki is mailed as one to a board is: each recipient gets a
/// one-use link of their own to the wiki, and comes in by it onto the wiki.
#[tokio::test]
async fn a_guest_link_to_a_wiki_is_mailed_and_lets_its_recipient_onto_the_wiki() {
    let (ts, smtp, mut steps) = mailing(Setup::native()).await;
    let asked = r#"
POST {root}/wikis {"visibility": "private", "title": "Handbook"} => 201 | wiki=/id
POST {root}/invitations {"role": "guest", "containerId": "{wiki}"} => 201 | token=/token
POST {root}/invitations/mail {"token": "{token}", "recipients": ["reader@example.test"]} => 204"#;
    steps.run(asked).await;
    let messages = sent(&ts, &smtp, 1).await;
    steps.name_redacted("mailed", its_token(&messages[0]));
    let asked = r#"
nobody: POST /invitations/accept {"token": "{mailed}", "account": {"username": "mailed.reader",
  "email": "reader@example.test", "password": "{password}"}} => 200 | /containerId is "{wiki}""#;
    steps.run(asked).await;
    let reader = ts.login("mailed.reader", crate::common::PASSWORD).await;
    steps.person("reader", &reader);
    steps
        .run("reader: GET {root}/wikis/{wiki}/pages => 200")
        .await;
    end(ts, smtp).await;
}

/// `deferred P2-1 & H-4`: recipient deduplication folds the entire address to lowercase
/// (`Outside@Example.Test` and `outside@example.test` send once), and exceeding
/// `invitation_mail_per_address_hour` silently skips the rate-limited address (still
/// returning `204` with no extra guest child link created in the store).
#[tokio::test]
async fn invitation_mail_dedups_full_address_case_insensitively_and_enforces_per_address_quota_silently()
 {
    let smtp = FakeSmtp::start_on(0).await;
    let mut settings = smtp.settings();
    settings.invitation_mail_per_address_hour = 2;
    let (ts, smtp, mut steps) = mailing_by(Setup::native().smtp(settings), smtp).await;
    let asked = r#"
POST {root}/boards {"visibility": "private", "title": "Plans"} => 201 | board=/id
POST {root}/invitations {"role": "guest", "containerId": "{board}"} => 201 | token=/token
POST {root}/invitations/mail {"token": "{token}", "recipients": ["Target@Example.Test", "Target@example.test"]} => 204"#;
    steps.run(asked).await;
    // Domain case-variant duplicates collapse to 1 message.
    sent(&ts, &smtp, 1).await;
    let asked = r#"
# The hourly limit (2) of `target@example.test` is reached.
POST {root}/invitations/mail {"token": "{token}", "recipients": ["TARGET@example.test"]} => 204"#;
    steps.run(asked).await;
    sent(&ts, &smtp, 2).await;
    let asked = r"
GET {root}/invitations => 200";
    let before = steps.run(asked).await.ok_json::<Vec<Value>>();

    // `target@example.test` is over quota and silently skipped (`Queued::pass`, creating NO
    // child guest invitation row), while `peer@example.test` still receives mail!
    let asked = r#"
POST {root}/invitations/mail {"token": "{token}", "recipients": ["target@example.test", "peer@example.test"]} => 204"#;
    steps.run(asked).await;
    let messages = sent(&ts, &smtp, 3).await;
    assert_eq!(messages[2].recipient, "peer@example.test", "the peer alone");
    let after = steps.run("GET {root}/invitations => 200").await;
    assert_eq!(
        after.ok_json::<Vec<Value>>().len(),
        before.len() + 1,
        "only delivered peer got a one-time guest invitation row, none created for skipped target"
    );
    end(ts, smtp).await;
}

/// The subject of a message as a mail reader sees it, from the message as it was sent.
fn subject_of(message: &Received) -> String {
    let parsed = mail_parser::MessageParser::default().parse(message.message.as_bytes());
    let parsed = parsed.expect("valid MIME");
    parsed.subject().expect("a subject").to_owned()
}

/// A message of an invitation says who invites and to what, in its subject and its
/// text, in the language it is written in, as the page of the link does: a person
/// who is sent it is told whose it is, and the organization's name, not "an invitation".
#[tokio::test]
async fn invitation_mail_names_who_invites_and_to_what_in_the_subject_and_the_text() {
    let (ts, smtp, mut steps) = mailing(Setup::native()).await;
    let asked = r#"
PATCH /users/me {"customName": "Ada Lovelace"} => 200
POST {root}/invitations/mail {"token": "{token}", "recipients": ["english@example.test"], "language": "en"} => 204
POST {root}/invitations/mail {"token": "{token}", "recipients": ["korean@example.test"], "language": "ko"} => 204"#;
    steps.run(asked).await;
    let messages = sent(&ts, &smtp, 2).await;
    let english = format!("Ada Lovelace invited you to {ORG_NAME}");
    let korean = format!("Ada Lovelace 님이 {ORG_NAME}에 초대했습니다");
    for (recipient, said) in [
        ("english@example.test", english),
        ("korean@example.test", korean),
    ] {
        let message = sent_to(&messages, recipient);
        assert_eq!(subject_of(message), said, "the subject to {recipient}");
        check_says(message, &[&said], &["워크스페이스"]);
        let any_case = message.decoded.to_lowercase();
        assert!(
            !any_case.contains("workspace"),
            "{recipient} is told of one"
        );
    }
    end(ts, smtp).await;
}

/// The notice of PIPA Article 20 names the organization whose person entered the
/// address by the organization's name, while the message names the workspace it invites
/// to as the page of its link does: a workspace named apart from its organization keeps
/// the two names apart, in both languages.
#[tokio::test]
async fn the_notice_names_the_organization_and_the_message_its_workspace() {
    let (ts, smtp, mut steps) = mailing(Setup::native()).await;
    let rename = format!("UPDATE workspaces SET name = 'Plans' WHERE id = '{ROOT_WORKSPACE_ID}'");
    let renamed = ts.app.store().execute_unchecked(&rename).await;
    renamed.expect("the workspace is renamed");
    let asked = r#"
POST {root}/invitations/mail {"token": "{token}", "recipients": ["english@example.test"], "language": "en"} => 204
POST {root}/invitations/mail {"token": "{token}", "recipients": ["korean@example.test"], "language": "ko"} => 204"#;
    steps.run(asked).await;
    let messages = sent(&ts, &smtp, 2).await;
    let entered = format!("a person in {ORG_NAME} entered this address");
    check_says(
        sent_to(&messages, "english@example.test"),
        &["invited you to Plans", &entered],
        &["a person in Plans"],
    );
    check_says(
        sent_to(&messages, "korean@example.test"),
        &["Plans에 초대했습니다", &format!("{ORG_NAME}에 속한 사람이")],
        &["Plans에 속한 사람이"],
    );
    end(ts, smtp).await;
}

/// A guest's message names the board it leads to, and who made the link the guest gets:
/// whoever mailed it, as the page of that link says.
#[tokio::test]
async fn guest_invitation_mail_names_the_board_and_who_sent_it() {
    let (ts, smtp, mut steps) = mailing(Setup::native()).await;
    guest_link(&mut steps).await;
    let asked = r#"
PATCH /users/me {"customName": "Ada Lovelace"} => 200
PATCH {root}/containers/{board} {"title": "Road\r\nmap <b>"} => 200
POST {root}/invitations/mail {"token": "{token}", "recipients": ["guest@example.test"], "language": "en"} => 204"#;
    steps.run(asked).await;
    let mail = sent(&ts, &smtp, 1).await;
    assert_eq!(
        subject_of(&mail[0]),
        format!("Ada Lovelace invited you to the board “Road map <b>” of {ORG_NAME}")
    );
    // Escaped in the HTML.
    check_says(&mail[0], &["Road map &lt;b&gt;"], &[]);
    end(ts, smtp).await;
}
