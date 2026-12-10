//! A board's intake form, its site and its public link go to the trash with it and come
//! back with it turned off (the form closed, the site unpublished, the link without its
//! token), so that nothing of it is public until a person turns it on again; each
//! turned on again works as before. A site whose address another site took while it was
//! in the trash, of another organization too, comes back without one. Emptying the
//! trash takes them with the board.

use fvoci_model::{
    BoardFormPatch, ContainerKinds, ContainerVisibility, PublicLinkChange, PublicSite, new_id,
};
use fvoci_store::{StoreError, Taken};

use crate::board_forms::{board, form};
use crate::boards::new_board;
use crate::common::{self, TestStore};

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
