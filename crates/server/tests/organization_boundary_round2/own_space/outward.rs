//! Nothing of a space goes out of the server: no mail names anything of it, and no
//! webhook is posted what changes in it.

use axum::Router;
use fvoci_model::{BlockPatch, UserWorkspace};
use fvoci_server::app::ChangeNotification;
use fvoci_store::Tenant;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use super::super::common::{ROOT_WORKSPACE_ID, Setup};
use super::super::fake_smtp::FakeSmtp;
use super::{MOMENT, OWNERS_ADDRESS, PRIVATE, QUIET, SOON, Space, a_card, insert, made, secret};

/// No mail names anything of a space. The mail the server sends is of invitations, of
/// passwords, of addresses and of the operator's, and none of it carries what a
/// workspace holds: with a space filled, the invitation an administrator of the
/// organization mails and the mail that recovers the owner's password arrive and name
/// nothing of the space, and the space itself mails nobody an invitation.
#[tokio::test]
async fn no_mail_names_anything_of_a_space() {
    let smtp = FakeSmtp::start_on(0).await;
    let setup = Setup::native().smtp(smtp.settings());
    let ts = setup.start().await.init_basic().await;
    let space = Space::of_a_new_member(&ts).await;
    let member = json!({"role": "member"});
    let invitations = format!("/w/{ROOT_WORKSPACE_ID}/invitations");
    let link = ts.client.post(&invitations, &member).await.value();
    let mailed = json!({"token": link["token"], "recipients": ["newcomer@sample.com"]});
    let mail = format!("{invitations}/mail");
    ts.client.post(&mail, &mailed).await.check_no_content();
    let (forgotten, anonymous) = (json!({"email": OWNERS_ADDRESS}), ts.anonymous());
    let asked = anonymous.post("/password-reset/request", &forgotten).await;
    asked.check_no_content();

    // From the space nobody is invited, by a link of its own or by another's.
    let own = space.at("/invitations");
    space.owner.post(&own, &member).await.check_not_found();
    let sent = space.owner.post(&format!("{own}/mail"), &mailed).await;
    sent.check_not_found();

    // Both have arrived, and whatever else was sent by the time nothing is under way.
    smtp.received(2).await;
    assert!(ts.app.finish_background(SOON).await);
    let letters = smtp.messages().await;
    let mut recipients: Vec<&str> = letters.iter().map(|letter| &*letter.recipient).collect();
    recipients.sort_unstable();
    assert_eq!(recipients, ["newcomer@sample.com", OWNERS_ADDRESS]);
    for letter in &letters {
        let (decoded, to) = (&letter.decoded, &letter.recipient);
        let names_it = space.named_in(decoded) || space.named_in(&letter.message);
        assert!(!names_it, "the mail to {to} names the space");
    }
    smtp.stop().await;
}

/// Makes a card of `space` titled with the secret, changes it, and deletes it; writes the
/// entry of another day and gives the first a mood; adds a unit and changes it.
async fn change_everything_in(space: &Space) {
    let titled = |title: &str| BlockPatch {
        title: Some(secret(title)),
        ..BlockPatch::default()
    };
    let (app, owner) = (&space.app, &space.owner_id);
    let reach = async |id: &str| app.reach(owner, id).await.expect("one of the space");
    let card = space.insert_card("posted").await;
    space.patch(&card.id, &titled("changed"), QUIET).await;
    let deleted = app.delete_block_unchecked(&card.id, owner, QUIET).await;
    deleted.expect("the card is deleted");

    let day = "2024-03-01";
    let written = fvoci_model::NewDiaryEntry {
        date: day.to_owned(),
        mood: None,
        weather: secret("posted"),
        place: String::new(),
    };
    let (diary, day) = (reach(&space.diary.id).await, day.parse().expect("a day"));
    let made = app.create_diary_entry(&diary, day, written).await;
    made.expect("an entry of the space");
    space.set_a_mood().await;

    let new_unit = fvoci_model::NewUnit {
        title: secret("webhook unit"),
        ..fvoci_model::NewUnit::default()
    };
    let course = reach(&space.course.id).await;
    let unit = app.create_unit(&course, &new_unit).await.expect("a unit");
    let (changed, telling) = (titled("unit changed"), ChangeNotification::Send);
    space.patch(&unit.id, &changed, telling).await;
}

/// A key to seal the secrets of webhooks with, and leave to post to a loopback
/// receiver.
fn with_webhooks(config: &mut fvoci_server::config::Configuration) {
    use base64::Engine as _;
    let key = base64::engine::general_purpose::STANDARD.encode([9_u8; 32]);
    let key = fvoci_server::auth::sealed::SecretKey::from_base64(&key);
    config.secret_key = Some(key.expect("a key"));
    config.webhooks.webhook_allow_private_addresses = true;
}

async fn receive(
    axum::extract::State(sender): axum::extract::State<mpsc::Sender<Value>>,
    axum::Json(block): axum::Json<Value>,
) -> axum::http::StatusCode {
    sender.send(block).await.expect("the test receiver is open");
    axum::http::StatusCode::NO_CONTENT
}

/// The server operator's webhooks are posted the changes of the organizations people
/// work in, and nothing of a space: a card made there, changed and deleted is posted
/// nowhere, and the card made in the organization after it is the first the receiver
/// gets.
#[tokio::test]
async fn nothing_of_a_space_is_posted_to_a_webhook() {
    let setup = Setup::native().configure(with_webhooks);
    let ts = setup.start().await.init_basic().await;
    let space = Space::of_a_new_member(&ts).await;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await;
    let listener = listener.expect("a receiver");
    let address = listener.local_addr().expect("its address");
    let (sender, mut received) = mpsc::channel(16);
    let router = Router::new().route("/hook", axum::routing::post(receive));
    let router = router.with_state(sender);
    let (stop, stopped) = oneshot::channel();
    let serving = tokio::spawn(async move {
        let served = axum::serve(listener, router).with_graceful_shutdown(async {
            let _ = stopped.await;
        });
        served.await.expect("the receiver serves");
    });
    let events = "card.created card.updated card.deleted comment.added form.submitted \
member.joined member.left";
    let events: Vec<&str> = events.split(' ').collect();
    let endpoint = json!({"url": format!("http://{address}/hook"), "events": events});
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let root = workspaces.iter().find(|w| w.id == ROOT_WORKSPACE_ID);
    let org_id = &root.expect("the organization").org_id;
    made(&ts.client, &format!("/org/{org_id}/webhooks"), &endpoint).await;
    // Nobody administers a space: its owner registers no endpoint of it.
    let space_org = space.app.store().tenant().org_id().expect("the space");
    let own = format!("/org/{space_org}/webhooks");
    space.owner.post(&own, &endpoint).await.check_not_found();
    change_everything_in(&space).await;

    let board = ts.create_board(ROOT_WORKSPACE_ID, PRIVATE).await;
    let mut open = a_card(&board.id, "posted".to_owned());
    let in_org = ts.app.scoped(Tenant::org(org_id).expect("an organization"));
    insert(&in_org, &mut open, &ts.client.me().await.id).await;
    assert!(ts.app.finish_background(SOON).await);
    fvoci_server::app::tend_webhooks(&ts.app).await;
    let mut heard = Vec::new();
    while let Ok(Some(body)) = tokio::time::timeout(MOMENT, received.recv()).await {
        heard.push(body);
    }
    // The new member joined the organization before the endpoint was registered:
    // what is heard is the organization's card, and nothing of the space.
    let mut cards = heard.iter().filter(|body| body["type"] != "member.joined");
    let card = cards.next().map(|card| &card["data"]["cardId"]);
    assert_eq!(card, Some(&json!(open.id)), "{heard:?}");
    assert_eq!(cards.next(), None, "{heard:?}");
    let text = serde_json::to_string(&heard).expect("JSON");
    assert!(!space.named_in(&text), "{text}");
    let _ = stop.send(());
    serving.await.expect("the receiver stops");
    ts.teardown().await;
}
