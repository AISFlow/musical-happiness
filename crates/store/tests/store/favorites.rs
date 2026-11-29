//! A person's stars in a workspace (`favorites`): their order, the most a workspace
//! keeps, and what takes them away.

use fvoci_model::{FavoriteKind, MAX_FAVORITES, new_id};
use fvoci_store::{Erasing, ErasureStart, FavoriteAdded, Store, StoredFavorite};

use crate::common;

fn on(kind: FavoriteKind) -> StoredFavorite {
    StoredFavorite {
        target_id: new_id(),
        kind,
    }
}

async fn starred(store: &Store, user_id: &str, workspace_id: &str) -> Vec<String> {
    store
        .favorites_of(user_id, workspace_id)
        .await
        .expect("the stars are read")
        .into_iter()
        .map(|favorite| favorite.target_id)
        .collect()
}

#[tokio::test]
async fn stars_keep_their_order_and_a_workspace_holds_a_hundred() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "starrer").await;
    let workspace_id = test.workspace_id.clone();
    common::works_in(store, &workspace_id, &user_id).await;

    let first = on(FavoriteKind::Container);
    let second = on(FavoriteKind::Card);
    for favorite in [&first, &second] {
        assert_eq!(
            store
                .add_favorite(&workspace_id, &user_id, favorite, 1)
                .await
                .expect("put on"),
            FavoriteAdded::Added
        );
    }
    assert_eq!(
        store
            .add_favorite(&workspace_id, &user_id, &first, 2)
            .await
            .expect("asked again"),
        FavoriteAdded::AlreadyThere
    );
    assert_eq!(
        starred(store, &user_id, &workspace_id).await,
        [first.target_id.clone(), second.target_id.clone()]
    );
    store
        .reorder_favorites(
            &workspace_id,
            &user_id,
            &[second.target_id.clone(), new_id()],
        )
        .await
        .expect("put in order");
    assert_eq!(
        starred(store, &user_id, &workspace_id).await,
        [second.target_id.clone(), first.target_id.clone()]
    );

    for _ in 2..MAX_FAVORITES {
        let added = store
            .add_favorite(&workspace_id, &user_id, &on(FavoriteKind::Page), 3)
            .await
            .expect("put on");
        assert_eq!(added, FavoriteAdded::Added);
    }
    assert_eq!(
        store
            .add_favorite(&workspace_id, &user_id, &on(FavoriteKind::Unit), 4)
            .await
            .expect("asked"),
        FavoriteAdded::Full
    );
    assert_eq!(
        starred(store, &user_id, &workspace_id).await.len(),
        MAX_FAVORITES
    );

    assert!(
        store
            .remove_favorite(&workspace_id, &user_id, &first.target_id)
            .await
            .expect("taken off")
    );
    assert!(
        !store
            .remove_favorite(&workspace_id, &user_id, &first.target_id)
            .await
            .expect("asked again")
    );
    test.teardown().await;
}

/// Two stars put at once are put one after the other: the same one once, and none past
/// the most a workspace keeps. Without that, on PostgreSQL, both would find no star
/// there, and the second would fail on the first's key.
#[tokio::test]
async fn stars_put_at_once_are_put_once_and_never_past_the_most() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "hurried").await;
    let workspace_id = test.workspace_id.clone();
    common::works_in(store, &workspace_id, &user_id).await;

    let one = on(FavoriteKind::Card);
    let both = tokio::join!(
        store.add_favorite(&workspace_id, &user_id, &one, 1),
        store.add_favorite(&workspace_id, &user_id, &one, 1),
    );
    let both = (both.0.expect("put on"), both.1.expect("put on"));
    assert!(
        matches!(
            both,
            (FavoriteAdded::Added, FavoriteAdded::AlreadyThere)
                | (FavoriteAdded::AlreadyThere, FavoriteAdded::Added)
        ),
        "{both:?}"
    );
    for at in 1..MAX_FAVORITES - 1 {
        let at = i64::try_from(at).expect("a small number");
        store
            .add_favorite(&workspace_id, &user_id, &on(FavoriteKind::Page), at)
            .await
            .expect("put on");
    }
    let (last, past) = (on(FavoriteKind::Unit), on(FavoriteKind::Unit));
    let both = tokio::join!(
        store.add_favorite(&workspace_id, &user_id, &last, 200),
        store.add_favorite(&workspace_id, &user_id, &past, 200),
    );
    let both = (both.0.expect("put on"), both.1.expect("asked"));
    assert!(
        matches!(
            both,
            (FavoriteAdded::Added, FavoriteAdded::Full)
                | (FavoriteAdded::Full, FavoriteAdded::Added)
        ),
        "{both:?}"
    );
    assert_eq!(
        starred(store, &user_id, &workspace_id).await.len(),
        MAX_FAVORITES
    );
}

#[tokio::test]
async fn the_stars_go_with_the_users_leaving_the_workspace() {
    let test = common::setup().await;
    let store = &test.store;
    let admin = common::user(store, "admin").await;
    let user_id = common::user(store, "leaver").await;
    let workspace_id = test.workspace_id.clone();
    common::works_in(store, &workspace_id, &admin).await;
    common::works_in(store, &workspace_id, &user_id).await;
    store
        .add_favorite(&workspace_id, &user_id, &on(FavoriteKind::Card), 1)
        .await
        .expect("put on");
    store
        .remove_workspace_member(&workspace_id, &user_id, &admin)
        .await
        .expect("taken out");
    assert_eq!(
        starred(store, &user_id, &workspace_id).await,
        Vec::<String>::new()
    );
    test.teardown().await;
}

/// A star is put for a member of the workspace alone, asked under the hold of their
/// membership: who never was one, and who was taken out after what they star was read,
/// get none, for no leaving would take it away.
#[tokio::test]
async fn no_star_is_put_for_who_is_no_member_of_the_workspace() {
    let test = common::setup().await;
    let store = &test.store;
    let admin = common::user(store, "admin").await;
    let stranger = common::user(store, "stranger").await;
    let removed = common::user(store, "removed").await;
    let workspace_id = test.workspace_id.clone();
    common::works_in(store, &workspace_id, &admin).await;
    common::works_in(store, &workspace_id, &removed).await;
    // A new account may be let into the test workspace: the stranger is in none of it.
    store
        .execute_unchecked(&format!(
            "DELETE FROM workspace_members WHERE user_id = '{stranger}' \
             AND workspace_id = '{workspace_id}'"
        ))
        .await
        .expect("the stranger is out of the workspace");
    store
        .remove_workspace_member(&workspace_id, &removed, &admin)
        .await
        .expect("taken out");

    for user_id in [&stranger, &removed] {
        assert_eq!(
            store
                .add_favorite(&workspace_id, user_id, &on(FavoriteKind::Container), 1)
                .await
                .expect("asked"),
            FavoriteAdded::NotAMember,
            "{user_id}"
        );
        assert_eq!(
            starred(store, user_id, &workspace_id).await,
            Vec::<String>::new(),
            "no star of {user_id} is stored"
        );
    }
    let count = store
        .texts_unchecked(&format!(
            "SELECT CAST(COUNT(*) AS TEXT) FROM favorites WHERE workspace_id = '{workspace_id}'"
        ))
        .await
        .expect("counted");
    assert_eq!(count, ["0"], "nothing is in the table");
    test.teardown().await;
}

/// The stars of an account erased from the organization go with what else it has in
/// it, at once: not only once the erasing ends (`finish_account_erasure`).
#[tokio::test]
async fn the_stars_go_with_the_account_erased_from_the_organization() {
    let test = common::setup().await;
    let founder = crate::account_erasure::founder(&test).await;
    let user_id = common::user(&test, "erased").await;
    let workspace_id = test.workspace_id.clone();
    common::works_in(&test, &workspace_id, &founder).await;
    common::works_in(&test, &workspace_id, &user_id).await;
    // On a board and a card that are there: a star on nothing goes with the sweep of
    // what is gone (`forget_gone_targets`), whoever leaves.
    let (board_id, card_id) =
        crate::account_erasure::board_of(&test, &workspace_id, &founder).await;
    for (target_id, kind) in [
        (board_id, FavoriteKind::Container),
        (card_id, FavoriteKind::Card),
    ] {
        let star = StoredFavorite { target_id, kind };
        test.add_favorite(&workspace_id, &user_id, &star, 1)
            .await
            .expect("put on");
    }
    assert_eq!(starred(&test, &user_id, &workspace_id).await.len(), 2);

    assert!(
        matches!(
            test.begin_account_erasure(&user_id, crate::account_erasure::T0, Erasing::AtOnce)
                .await
                .expect("begun"),
            ErasureStart::Begun(_)
        ),
        "the erasing begins"
    );
    crate::account_erasure::erase_from_organizations(&test, &user_id, Erasing::AtOnce).await;

    let left = test
        .texts_unchecked(&format!(
            "SELECT CAST(target_id AS TEXT) FROM favorites WHERE user_id = '{user_id}'"
        ))
        .await
        .expect("read");
    assert_eq!(left, Vec::<String>::new(), "no star of theirs is left");
    test.teardown().await;
}
