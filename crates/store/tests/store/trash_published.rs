//! A board's intake form, its site and its public link go to the trash with it and come
//! back with it turned off (the form closed, the site unpublished, the link without its
//! token), so that nothing of it is public until a person turns it on again; each
//! turned on again works as before. A site whose address another site took while it was
//! in the trash, of another organization too, comes back without one. Emptying the
//! trash takes them with the board, and a site taken down while its board goes there
//! stays down. A form that comes back is again the form its cards were sent through,
//! and a body that comes to embed one of its synced blocks meanwhile embeds it.

use std::time::Duration;

use fvoci_model::{
    BlockType, BoardFormPatch, ContainerKind, ContainerKinds, ContainerVisibility, FormSubmission,
    PublicLinkChange, PublicSite, new_id,
};
use fvoci_store::{OpenForm, StoreError, Taken};
use sqlx::Connection;

use crate::board_forms::{board, form, send};
use crate::boards::new_board;
use crate::common::{self, TestStore};
use crate::synced_blocks::{
    doc_body, embedders, embedding, make_container_and_block, make_synced, write_body,
};

/// A token of an intake form: at least 32 characters (`board_forms_token_check`).
const TOKEN: &str = "a-form-token-that-is-long-enough-for-the-check";

/// An enabled site of `container_id` at `slug`.
fn site(container_id: &str, slug: &str) -> PublicSite {
    PublicSite {
        container_id: container_id.to_owned(),
        slug: slug.to_owned(),
        enabled: true,
        site_title: "Our handbook".to_owned(),
        ..PublicSite::default()
    }
}

/// A board of the test's workspace with an intake form, a public link and a site at
/// `handbook`, all of them on, by `user_id`: the form's identifier, and the board's.
async fn published_board(test: &TestStore, user_id: &str) -> (String, String) {
    let board_id = board(test, user_id).await;
    let made = test
        .create_board_form(&form(&board_id, user_id, TOKEN))
        .await
        .expect("the form is stored");
    test.set_public_link(&board_id, PublicLinkChange::On, &new_id(), user_id)
        .await
        .expect("the board is shared");
    test.put_public_site(&site(&board_id, "handbook"), user_id)
        .await
        .expect("the board is a site");
    assert!(
        on_the_web(test).await,
        "all three are open before the trash"
    );
    (made.id, board_id)
}

/// Whether the form's token or the site's address open anything.
async fn on_the_web(test: &TestStore) -> bool {
    let system = test.system();
    let form = system.open_board_form(TOKEN).await.expect("looked up");
    let site = system
        .open_public_site("handbook")
        .await
        .expect("looked up");
    form.is_some() || site.is_some()
}

#[tokio::test]
async fn a_board_comes_back_from_the_trash_with_its_form_site_and_link_turned_off() {
    let test = common::setup().await;
    let ann = common::user(&test, "ann").await;
    let (form_id, board_id) = published_board(&test, &ann).await;

    test.delete_container(&board_id, &ann)
        .await
        .expect("to the trash");
    assert!(
        !on_the_web(&test).await,
        "nothing is open while in the trash"
    );
    test.undelete_container(&board_id, &ann)
        .await
        .expect("back");

    let forms = test.board_forms(&board_id).await.expect("read");
    let [back] = forms.as_slice() else {
        panic!("the form comes back: {forms:?}");
    };
    let kept = form(&board_id, &ann, TOKEN);
    assert_eq!(
        (
            back.id.as_str(),
            back.token.as_str(),
            &back.settings.fields,
            back.settings.enabled
        ),
        (form_id.as_str(), TOKEN, &kept.settings.fields, false),
        "the form comes back with its fields and its token, closed"
    );
    let link = test.get_public_link(&board_id).await.expect("read");
    assert_eq!(
        (link.enabled, link.token.as_str()),
        (false, ""),
        "the link comes back off, without its token"
    );
    let back_site = test.public_site(&board_id).await.expect("read");
    let back_site = back_site.expect("the site comes back");
    assert_eq!(
        (
            back_site.slug.as_str(),
            back_site.site_title.as_str(),
            back_site.enabled
        ),
        ("handbook", "Our handbook", false),
        "the site comes back with its address and its words, unpublished"
    );
    assert!(!on_the_web(&test).await, "nothing is open until turned on");

    let patch = BoardFormPatch {
        enabled: Some(true),
        ..BoardFormPatch::default()
    };
    test.update_board_form(&board_id, &form_id, patch)
        .await
        .expect("the form is opened");
    let opened = test
        .system()
        .open_board_form(TOKEN)
        .await
        .expect("looked up");
    assert_eq!(
        opened.map(|open| open.form_id),
        Some(form_id),
        "the form opens at the address it had"
    );
    let token = new_id();
    let link = test
        .set_public_link(&board_id, PublicLinkChange::On, &token, &ann)
        .await
        .expect("the link is turned on");
    assert_eq!(
        (link.enabled, link.token),
        (true, token),
        "with a new token"
    );
    test.put_public_site(&site(&board_id, "handbook"), &ann)
        .await
        .expect("the site is published");
    let opened = test.system().open_public_site("handbook").await;
    assert!(opened.expect("looked up").is_some(), "the site is found");
    test.teardown().await;
}

#[tokio::test]
async fn a_site_whose_address_was_taken_while_in_the_trash_comes_back_without_one() {
    let test = common::setup().await;
    let ann = common::user(&test, "ann").await;
    let (_, board_id) = published_board(&test, &ann).await;
    test.delete_container(&board_id, &ann)
        .await
        .expect("to the trash");

    // Another organization's site takes the address meanwhile: the wall hides it.
    let system = test.system();
    let (other_org, other_workspace) = common::organization(&system, "other").await;
    let other = system.for_org(&other_org).expect("an identifier");
    let bob = common::user(&other, "bob").await;
    common::works_in(&other, &other_workspace, &bob).await;
    let mut theirs = new_board(&new_id(), &other_workspace, ContainerVisibility::Open);
    other
        .insert_container_with_admin(&mut theirs, &bob)
        .await
        .expect("their board");
    other
        .put_public_site(&site(&theirs.id, "handbook"), &bob)
        .await
        .expect("the address is free while ours is in the trash");

    test.undelete_container(&board_id, &ann)
        .await
        .expect("back, though its address is taken");
    let back = test.public_site(&board_id).await.expect("read");
    let back = back.expect("the site comes back");
    assert_eq!(
        (back.slug.as_str(), back.site_title.as_str(), back.enabled),
        ("", "Our handbook", false),
        "without an address, which its settings show"
    );
    assert!(back.updated_at > 0, "a site kept, not one never published");
    let opened = system
        .open_public_site("handbook")
        .await
        .expect("looked up");
    assert_eq!(
        opened.map(|open| open.site.container_id),
        Some(theirs.id),
        "the address is the other site's"
    );

    let taken = test
        .put_public_site(&site(&board_id, "handbook"), &ann)
        .await;
    assert!(
        matches!(taken, Err(StoreError::Conflict(Taken::SiteSlug))),
        "{taken:?}"
    );
    // Nor does the database let a site without an address be turned on.
    let refused = test
        .execute_unchecked(&format!(
            "UPDATE public_sites SET enabled = true WHERE container_id = '{board_id}'"
        ))
        .await;
    let broken = match &refused {
        Err(StoreError::Database(error)) => error
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::constraint)
            .map(str::to_owned),
        _ => None,
    };
    assert_eq!(
        broken.as_deref(),
        Some("public_sites_enabled_slug_check"),
        "{refused:?}"
    );
    test.put_public_site(&site(&board_id, "our-handbook"), &ann)
        .await
        .expect("published at an address of its own");
    let opened = system.open_public_site("our-handbook").await;
    assert!(opened.expect("looked up").is_some());
    test.teardown().await;
}

#[tokio::test]
async fn emptying_the_trash_takes_a_boards_form_site_and_link_with_it() {
    let test = common::setup().await;
    let ann = common::user(&test, "ann").await;
    let (_, board_id) = published_board(&test, &ann).await;
    test.delete_container(&board_id, &ann)
        .await
        .expect("to the trash");
    let kept = "deleted_containers WHERE jsonb_array_length(board_forms) = 1 \
         AND public_site IS NOT NULL AND public_link IS NOT NULL";
    assert_eq!(
        test.system().count_rows(kept).await.expect("counted"),
        1,
        "kept with the board in the trash"
    );

    test.empty_workspace_trash(&test.workspace_id, None, ContainerKinds::EVERY, None)
        .await
        .expect("the trash is emptied");
    for table in [
        "deleted_containers",
        "board_forms",
        "public_sites",
        "public_links",
    ] {
        assert_eq!(
            test.system().count_rows(table).await.expect("counted"),
            0,
            "{table} keeps nothing of the board"
        );
    }
    let restored = test.undelete_container(&board_id, &ann).await;
    assert!(restored.is_err(), "nothing to bring back: {restored:?}");
    test.teardown().await;
}

/// A form back from the trash with its board is the form again of the cards sent through
/// it agreeing to its words, which the trash took off it with the form.
#[tokio::test]
async fn a_form_back_from_the_trash_is_again_the_form_its_cards_were_sent_through() {
    let test = common::setup().await;
    let ann = common::user(&test, "ann").await;
    let board_id = board(&test, &ann).await;
    let mut asking = form(&board_id, &ann, TOKEN);
    asking.settings.fields.clear();
    asking.settings.random_assignment = None;
    asking.settings.consent_required = true;
    "I agree".clone_into(&mut asking.settings.consent_text);
    test.create_board_form(&asking)
        .await
        .expect("the form is stored");
    let opened = OpenForm {
        org_id: String::new(),
        form_id: asking.id.clone(),
        container_id: board_id.clone(),
    };
    let agreeing = FormSubmission {
        title: "Sent agreeing".to_owned(),
        consent_accepted: true,
        consent_digest: Some(fvoci_model::consent_digest("I agree")),
        ..FormSubmission::default()
    };
    let card = send(&test, &opened, TOKEN, &agreeing, 0)
        .await
        .expect("a card is sent agreeing");

    test.delete_container(&board_id, &ann)
        .await
        .expect("to the trash");
    test.undelete_container(&board_id, &ann)
        .await
        .expect("back");
    let consent = test
        .board_form_consent(&board_id, &card.id)
        .await
        .expect("read")
        .expect("the card keeps what it was sent agreeing to");
    assert_eq!(
        (consent.form_id.as_deref(), consent.consent_text.as_str()),
        (Some(asking.id.as_str()), "I agree"),
        "sent through the form that came back"
    );
    test.teardown().await;
}

/// How many statements of the test's database wait for a lock another holds.
async fn lock_waits(test: &TestStore) -> i64 {
    let mut watcher = common::connect_past_the_store(&test.database_connection()).await;
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity \
         WHERE datname = current_database() AND wait_event_type = 'Lock'",
    )
    .fetch_one(&mut watcher)
    .await
    .expect("the activity is read")
}

/// Waits until `count` statements wait for a lock, or `done` says that what might not
/// wait is done.
async fn until_waiting(test: &TestStore, count: i64, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() || lock_waits(test).await >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("no statement came to wait");
}

/// A site taken down while its board goes to the trash is not kept there to come back
/// with the board: the take-down waits for the trash and then finds no site, or the
/// trash finds none to keep.
#[tokio::test]
async fn a_site_taken_down_while_its_board_goes_to_the_trash_does_not_come_back() {
    let test = common::setup().await;
    let ann = common::user(&test, "ann").await;
    let (_, board_id) = published_board(&test, &ann).await;
    // The trash is held after it kept the site, where the board's row takes its public
    // link along, which the take-down does not touch.
    let mut holder = common::connect_past_the_store(&test.database_connection()).await;
    let mut held = holder.begin().await.expect("a transaction");
    sqlx::query("SELECT 1 FROM public_links WHERE container_id = $1::uuid FOR KEY SHARE")
        .bind(&board_id)
        .execute(&mut *held)
        .await
        .expect("the link is held");
    let trashing = tokio::spawn({
        let (store, board, user) = (test.store.clone(), board_id.clone(), ann.clone());
        async move { store.delete_container(&board, &user).await }
    });
    until_waiting(&test, 1, || false).await;
    let taking_down = tokio::spawn({
        let (store, board) = (test.store.clone(), board_id.clone());
        async move { store.delete_public_site(&board).await }
    });
    until_waiting(&test, 2, || taking_down.is_finished()).await;
    held.commit().await.expect("the link is let go");
    trashing
        .await
        .expect("the trash ends")
        .expect("to the trash");
    let took_down = taking_down
        .await
        .expect("the take-down ends")
        .expect("answered");

    test.undelete_container(&board_id, &ann)
        .await
        .expect("back");
    let back = test.public_site(&board_id).await.expect("read");
    assert_eq!(
        back.is_some(),
        !took_down,
        "a site the take-down says is down stays down: {back:?}"
    );
    test.teardown().await;
}

/// A body that comes to embed a synced block of a board while the board comes back from
/// the trash embeds it, whichever of the two is first: the write of the body, held past
/// where it puts down what it embeds, commits after the restore reads the bodies.
#[tokio::test]
async fn a_body_that_embeds_a_synced_block_while_its_board_comes_back_keeps_it() {
    let test = common::setup().await;
    let ann = common::user(&test, "ann").await;
    let ws = test.workspace_id.clone();
    let (source, _) =
        make_container_and_block(&test, &ws, ContainerKind::Board, BlockType::Card, &ann).await;
    let (_, page) =
        make_container_and_block(&test, &ws, ContainerKind::Wiki, BlockType::Page, &ann).await;
    let synced = make_synced(&test, &source, Some(&doc_body("Racing")), &ann)
        .await
        .id;
    test.delete_container(&source.id, &ann)
        .await
        .expect("the source to the trash");
    // The write of the page is held at its row of the search, after its usages.
    let mut holder = common::connect_past_the_store(&test.database_connection()).await;
    let mut held = holder.begin().await.expect("a transaction");
    sqlx::query("SELECT 1 FROM search_blocks WHERE block_id = $1::uuid FOR UPDATE")
        .bind(&page.id)
        .execute(&mut *held)
        .await
        .expect("the page's row of the search is held");
    let writing = tokio::spawn({
        let (store, page, user) = (test.store.clone(), page.id.clone(), ann.clone());
        let body = embedding(&synced);
        async move { write_body(&store, &page, body, &user).await }
    });
    until_waiting(&test, 1, || false).await;
    let restoring = tokio::spawn({
        let (store, board, user) = (test.store.clone(), source.id.clone(), ann.clone());
        async move { store.undelete_container(&board, &user).await }
    });
    until_waiting(&test, 2, || restoring.is_finished()).await;
    held.commit().await.expect("the page is let go");
    writing.await.expect("the write ends");
    restoring
        .await
        .expect("the restore ends")
        .expect("the source back");

    assert_eq!(
        embedders(&test, &ws, &synced).await,
        std::slice::from_ref(&page.id),
        "the page embeds the synced block that came back"
    );
    test.teardown().await;
}
