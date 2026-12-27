//! A person's stars in a workspace (`favorites`): their order, the most a workspace
//! keeps, and what takes them away, also when it runs at the same time as a star is
//! put.

use std::ops::Deref;

use fvoci_model::{
    BlockType, Container, ContainerMember, ContainerRole, ContainerVisibility, FavoriteKind,
    MAX_FAVORITES, WorkspaceRole, new_id,
};
use fvoci_store::{
    Departure, Erasing, ErasureStart, FavoriteAdded, Joining, MembershipChange, Store,
    StoredFavorite,
};

use crate::account_erasure::{T0, board_of, erase_from_organizations, founder};
use crate::calls::{read, run};
use crate::common::{self, TestStore};
use crate::lock_gate::{Gate, ended};
use crate::rows::new_block;

/// The kinds of a board and of its card.
const BOTH: [FavoriteKind; 2] = [FavoriteKind::Container, FavoriteKind::Card];

/// A workspace whose members star what is in it, and its administrator.
struct Stars {
    test: TestStore,
    ws: String,
    admin: String,
}

impl Deref for Stars {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

impl Stars {
    async fn start() -> Self {
        let test = common::setup().await;
        let admin = common::user(&test, "admin").await;
        Self::under(test, admin).await
    }

    async fn under(test: TestStore, admin: String) -> Self {
        let ws = test.workspace_id.clone();
        common::works_in(&test, &ws, &admin).await;
        Self { test, ws, admin }
    }

    /// A new member of the workspace.
    async fn member(&self, name: &str) -> String {
        let user = common::user(self, name).await;
        common::works_in(self, &self.ws, &user).await;
        user
    }

    async fn star(&self, user_id: &str, star: &StoredFavorite, at: i64) -> FavoriteAdded {
        let added = self.add_favorite(&self.ws, user_id, star, at).await;
        added.expect("asked")
    }

    /// Puts a star of the user on the target, and what came of it.
    async fn put(&self, user_id: &str, target_id: &str, kind: FavoriteKind) -> FavoriteAdded {
        put(self, (&self.ws, user_id), target_id, kind).await
    }

    /// Puts the stars of the user on the board and its card.
    async fn put_both(&self, user_id: &str, board: &[String; 2]) {
        for (target, kind) in board.iter().zip(BOTH) {
            let added = self.put(user_id, target, kind).await;
            assert_eq!(added, FavoriteAdded::Added, "{kind:?}");
        }
    }

    /// The targets of the stars of the user, as they read them.
    async fn read_by(&self, user_id: &str) -> Vec<String> {
        let stars = self.favorites_of(user_id, &self.ws).await;
        let stars = stars.expect("the stars are read").into_iter();
        stars.map(|star| star.target_id).collect()
    }

    /// The targets of the stars of the user as the table holds them, whatever they read.
    async fn stored(&self, user_id: &str) -> Vec<String> {
        stored(self, user_id).await
    }

    /// A board of the administrator, open to the workspace or for its members alone, and
    /// a card on it.
    async fn board(&self, visibility: ContainerVisibility) -> [String; 2] {
        let mut board = Container {
            id: new_id(),
            workspace_id: self.ws.clone(),
            visibility,
            title: "a board".to_owned(),
            ..Container::default()
        };
        let stored = self.insert_container_with_admin(&mut board, &self.admin);
        stored.await.expect("the board is stored");
        let card = self.card_on(&board.id).await;
        [board.id, card]
    }

    async fn open_board(&self) -> [String; 2] {
        self.board(ContainerVisibility::Open).await
    }

    async fn private_board(&self) -> [String; 2] {
        self.board(ContainerVisibility::Private).await
    }

    async fn card_on(&self, board_id: &str) -> String {
        let mut card = new_block(board_id, "", BlockType::Card);
        let stored = self.insert_block(&mut card, &self.admin).await;
        stored.expect("the card is stored");
        card.id
    }

    /// Lets the user onto the board as an editor, as a guest may be.
    async fn invite(&self, board_id: &str, user_id: &str) {
        let member = ContainerMember::new(board_id, user_id, ContainerRole::Editor);
        let added = self.add_member(&member).await;
        added.expect("the user is let onto the board");
    }

    async fn make_guest(&self, user_id: &str) {
        make_guest(self, &self.ws, user_id, &self.admin).await;
    }
}

async fn put(
    store: &Store,
    (workspace_id, user_id): (&str, &str),
    target_id: &str,
    kind: FavoriteKind,
) -> FavoriteAdded {
    let star = StoredFavorite {
        target_id: target_id.to_owned(),
        kind,
    };
    let added = store.add_favorite(workspace_id, user_id, &star, 1).await;
    added.expect("asked")
}

async fn stored(store: &Store, user_id: &str) -> Vec<String> {
    let stars = format!(
        "SELECT CAST(target_id AS TEXT) FROM favorites WHERE user_id = '{user_id}' ORDER BY 1"
    );
    read(store, stars).await
}

async fn make_guest(store: &Store, workspace_id: &str, user_id: &str, by: &str) {
    let to_guest = (WorkspaceRole::Member, WorkspaceRole::Guest);
    let change = store.change_workspace_role(workspace_id, user_id, to_guest, by);
    let change = change.await.expect("made a guest");
    let is_done = matches!(change, MembershipChange::Done { .. });
    assert!(is_done, "made a guest: {change:?}");
}

/// A star on a target that is not there.
fn on(kind: FavoriteKind) -> StoredFavorite {
    StoredFavorite {
        target_id: new_id(),
        kind,
    }
}

#[tokio::test]
async fn stars_keep_their_order_and_a_workspace_holds_a_hundred() {
    let test = Stars::start().await;
    let user = &test.member("starrer").await;
    let (first, second) = (on(FavoriteKind::Container), on(FavoriteKind::Card));
    assert_eq!(test.star(user, &first, 1).await, FavoriteAdded::Added);
    assert_eq!(test.star(user, &second, 1).await, FavoriteAdded::Added);
    let again = test.star(user, &first, 2).await;
    assert_eq!(again, FavoriteAdded::AlreadyThere);
    let (first, second) = (first.target_id, second.target_id);
    assert_eq!(test.read_by(user).await, [&*first, &*second]);
    let order = [second.clone(), new_id()];
    let ordered = test.reorder_favorites(&test.ws, user, &order).await;
    ordered.expect("put in order");
    assert_eq!(test.read_by(user).await, [&*second, &*first]);

    for _ in 2..MAX_FAVORITES {
        let added = test.star(user, &on(FavoriteKind::Page), 3).await;
        assert_eq!(added, FavoriteAdded::Added);
    }
    let past = test.star(user, &on(FavoriteKind::Unit), 4).await;
    assert_eq!(past, FavoriteAdded::Full);
    assert_eq!(test.read_by(user).await.len(), MAX_FAVORITES);
    for was_there in [true, false] {
        let removed = test.remove_favorite(&test.ws, user, &first).await;
        assert_eq!(removed.expect("asked"), was_there);
    }
}

/// Two stars put at once are put one after the other: the same one once, and none past
/// the most a workspace keeps. Without that, both would find no star
/// there, and the second would fail on the first's key.
#[tokio::test]
async fn stars_put_at_once_are_put_once_and_never_past_the_most() {
    let test = Stars::start().await;
    let user = &test.member("hurried").await;
    let one_of = |both: (FavoriteAdded, FavoriteAdded), other: FavoriteAdded| {
        let added = FavoriteAdded::Added;
        let is_one = both == (added, other) || both == (other, added);
        assert!(is_one, "one is added: {both:?}");
    };
    let one = on(FavoriteKind::Card);
    let both = tokio::join!(test.star(user, &one, 1), test.star(user, &one, 1));
    one_of(both, FavoriteAdded::AlreadyThere);
    for at in (1..).take(MAX_FAVORITES - 2) {
        test.star(user, &on(FavoriteKind::Page), at).await;
    }
    let (last, past) = (on(FavoriteKind::Unit), on(FavoriteKind::Unit));
    let both = tokio::join!(test.star(user, &last, 200), test.star(user, &past, 200));
    one_of(both, FavoriteAdded::Full);
    assert_eq!(test.read_by(user).await.len(), MAX_FAVORITES);
}

#[tokio::test]
async fn the_stars_go_with_the_users_leaving_the_workspace() {
    let test = Stars::start().await;
    let user = &test.member("leaver").await;
    let added = test.star(user, &on(FavoriteKind::Card), 1).await;
    assert_eq!(added, FavoriteAdded::Added);
    let removed = test.remove_workspace_member(&test.ws, user, &test.admin);
    removed.await.expect("taken out");
    assert_eq!(test.read_by(user).await, [""; 0]);
}

/// A star is put for a member of the workspace alone, asked under the hold of their
/// membership: who never was one, and who was taken out after what they star was read,
/// get none, for no leaving would take it away.
#[tokio::test]
async fn no_star_is_put_for_who_is_no_member_of_the_workspace() {
    let test = Stars::start().await;
    let ws = &test.ws;
    // A new account may be let into the test workspace: the stranger is in none of it.
    let stranger = common::user(&test, "stranger").await;
    let out = format!(
        "DELETE FROM workspace_members WHERE user_id = '{stranger}' AND workspace_id = '{ws}'"
    );
    run(&test, out).await;
    let removed = test.member("removed").await;
    let taken_out = test.remove_workspace_member(ws, &removed, &test.admin);
    taken_out.await.expect("taken out");
    for (user, who) in [(&stranger, "a stranger"), (&removed, "who was removed")] {
        let added = test.star(user, &on(FavoriteKind::Container), 1).await;
        assert_eq!(added, FavoriteAdded::NotAMember, "{who}");
        assert_eq!(test.read_by(user).await, [""; 0], "{who}");
    }
    let count = test.count_rows("favorites").await;
    assert_eq!(count.expect("counted"), 0, "nothing is in the table");
}

/// The stars of an account erased from the organization go with what else it has in
/// it, at once: not only once the erasing ends (`finish_account_erasure`).
#[tokio::test]
async fn the_stars_go_with_the_account_erased_from_the_organization() {
    let test = common::setup().await;
    let founder = founder(&test).await;
    let test = Stars::under(test, founder).await;
    let user = &test.member("erased").await;
    // On a board and a card that are there: a star on nothing goes with the sweep of
    // what is gone (`forget_gone_targets`), whoever leaves.
    let (board, card) = board_of(&test, &test.ws, &test.admin).await;
    test.put_both(user, &[board, card]).await;
    assert_eq!(test.read_by(user).await.len(), 2);
    let begun = test.begin_account_erasure(user, T0, Erasing::AtOnce).await;
    let is_begun = matches!(begun.expect("asked"), ErasureStart::Begun(_));
    assert!(is_begun, "the erasing begins");
    erase_from_organizations(&test, user, Erasing::AtOnce).await;
    assert_eq!(test.stored(user).await, [""; 0], "none is left");
}

/// Who becomes a guest of the workspace keeps the stars on what they are invited to: a
/// board and its card, and such a board in the trash with its card. They lose at once
/// those on what a guest is not let into: an open board they never joined, its card,
/// its card in the trash, and such a board in the trash with its card. A star on a
/// board for its members alone that they are none of stays, live or in the trash, as
/// it does for whoever is not on it now (left out of the list until they are), and so
/// does one on nothing of the workspace, for the sweep of what is gone. As a guest, a
/// star on the open board is refused, and one on what they are invited to is put.
#[tokio::test]
async fn becoming_a_guest_takes_the_stars_on_what_a_guest_is_not_invited_to() {
    let test = Stars::start().await;
    let user = &test.member("starrer").await;
    let (open, open_trashed) = (test.open_board().await, test.open_board().await);
    let invited = test.private_board().await;
    let invited_trashed = test.private_board().await;
    let closed = test.private_board().await;
    let closed_trashed = test.private_board().await;
    test.invite(&invited[0], user).await;
    test.invite(&invited_trashed[0], user).await;
    let mut kept = Vec::new();
    for (board, is_kept) in [
        (&open, false),
        (&open_trashed, false),
        (&invited, true),
        (&invited_trashed, true),
        (&closed, true),
        (&closed_trashed, true),
    ] {
        test.put_both(user, board).await;
        if is_kept {
            kept.extend(board.clone());
        }
    }
    let trashed_card = test.card_on(&open[0]).await;
    let nothing = new_id();
    let on_card = test.put(user, &trashed_card, FavoriteKind::Card).await;
    let on_nothing = test.put(user, &nothing, FavoriteKind::Page).await;
    assert_eq!([on_card, on_nothing], [FavoriteAdded::Added; 2]);
    kept.push(nothing);
    let trashed = test.delete_block(&trashed_card, &test.admin).await;
    trashed.expect("the card goes to the trash");
    for board in [&open_trashed, &invited_trashed, &closed_trashed] {
        let trashed = test.delete_container(&board[0], &test.admin).await;
        trashed.expect("the board goes to the trash");
    }

    test.make_guest(user).await;
    assert_eq!(test.read_by(user).await, kept);
    for (target, kind) in open.iter().zip(BOTH) {
        let refused = test.put(user, target, kind).await;
        assert_eq!(refused, FavoriteAdded::NotInvited, "{kind:?}");
    }
    let more = test.card_on(&invited[0]).await;
    let added = test.put(user, &more, FavoriteKind::Card).await;
    assert_eq!(added, FavoriteAdded::Added, "a card they are invited to");
}

/// A guest let off an open board loses at once their stars on it and on its card,
/// which they read no more; those on a board for its members alone that they are let
/// off stay, as they do for anybody (left out of the list until they are on it again),
/// and so do those on the boards they are still on. A member let off an open board
/// still reads it, and keeps them.
#[tokio::test]
async fn a_guest_let_off_an_open_board_loses_the_stars_on_it() {
    let test = Stars::start().await;
    let guest = &test.member("guest").await;
    let member = &test.member("member").await;
    let open = test.open_board().await;
    let private = test.private_board().await;
    let still_on = test.open_board().await;
    for user in [guest, member] {
        for board in [&open, &private, &still_on] {
            test.invite(&board[0], user).await;
            test.put_both(user, board).await;
        }
    }
    let sorted = |boards: &[&[String; 2]]| {
        let mut ids: Vec<String> = boards.iter().copied().flatten().cloned().collect();
        ids.sort_unstable();
        ids
    };
    let every = sorted(&[&open, &private, &still_on]);
    test.make_guest(guest).await;
    let mut read = test.read_by(guest).await;
    read.sort_unstable();
    assert_eq!(read, every, "invited to all three");
    for user in [guest, member] {
        for board in [&open, &private] {
            let removed = test.remove_member(&board[0], user).await;
            removed.expect("let off");
        }
    }
    let kept = sorted(&[&private, &still_on]);
    assert_eq!(test.stored(guest).await, kept, "not the open board's");
    assert_eq!(test.stored(member).await, every, "a member keeps them");
    let again = test.put(guest, &open[0], FavoriteKind::Container).await;
    assert_eq!(again, FavoriteAdded::NotInvited);
}

/// An administrator of the organization who is a guest of a workspace joins it as its
/// administrator and stars an open board there, and its card: once the joining ends and
/// they are a guest again, those stars go, as becoming a guest takes them. One who was a
/// member before keeps theirs, for a member reads the open boards.
#[tokio::test]
async fn the_end_of_a_joining_takes_the_stars_of_who_is_a_guest_again() {
    let test = Stars::start().await;
    let (ws, open) = (&test.ws, test.open_board().await);
    for (prior, kept) in [("guest", &[][..]), ("member", &open[..])] {
        // A user of the organization works in its workspace from the start.
        let joiner = &common::user(&test, prior).await;
        for role in [
            format!("workspace_members SET role = '{prior}' WHERE workspace_id = '{ws}' AND"),
            "organization_members SET role = 'admin' WHERE".to_owned(),
        ] {
            let role = format!("UPDATE {role} user_id = '{joiner}'");
            assert_eq!(run(&test, role).await, 1, "{prior}");
        }
        let joining = test.join_workspace_as_org_admin(ws, joiner).await;
        assert_eq!(joining.expect("asked"), Joining::Joined, "{prior}");
        test.put_both(joiner, &open).await;
        let left = test.leave_workspace_as_org_admin(ws, joiner).await;
        assert!(left.expect("asked"), "{prior} had joined");
        assert_eq!(test.read_by(joiner).await, kept, "{prior}");
    }
}

/// Who leaves the organization takes their stars along at once, as the erasing of an
/// account does (`the_stars_go_with_the_account_erased_from_the_organization`): both go
/// through the leaving of the organization that the eviction runs too.
#[tokio::test]
async fn the_stars_go_with_the_users_leaving_the_organization() {
    let test = common::setup().await;
    let founder = founder(&test).await;
    let test = Stars::under(test, founder).await;
    let leaver = &test.member("leaver").await;
    // Who leaves signs in with a password: one made through a provider does not leave.
    let signs_in = "UPDATE users SET password_hash = '$argon2id$stub'";
    let signs_in = format!("{signs_in} WHERE id = '{leaver}'");
    assert_eq!(run(&test, signs_in).await, 1);
    test.put_both(leaver, &test.open_board().await).await;
    let departure = test.leave_organization(leaver).await.expect("asked");
    assert!(matches!(departure, Departure::Left(_)), "{departure:?}");
    assert_eq!(test.stored(leaver).await, [""; 0], "none is left");
}

/// One of two writes of a race.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Write {
    /// The star is put on the open board.
    Star,
    /// The member is taken out of the workspace.
    Removal,
    /// The member becomes a guest of the workspace.
    Demotion,
    /// The open board goes to the trash.
    Trashing,
}

/// A workspace member, who is to star an open board they never joined, and an admin.
#[derive(Debug, Clone)]
struct Race {
    admin: String,
    starrer: String,
    ws: String,
    open: String,
}

impl Race {
    /// Runs the write on `store`: what came of the star, if it is the star.
    async fn write(self, write: Write, store: Store) -> Option<FavoriteAdded> {
        let (ws, starrer, admin) = (&*self.ws, &*self.starrer, &*self.admin);
        match write {
            Write::Star => {
                let kind = FavoriteKind::Container;
                return Some(put(&store, (ws, starrer), &self.open, kind).await);
            }
            Write::Removal => {
                let removed = store.remove_workspace_member(ws, starrer, admin).await;
                let removed = removed.expect("asked");
                let is_done = matches!(removed, MembershipChange::Done { .. });
                assert!(is_done, "taken out: {removed:?}");
            }
            Write::Demotion => make_guest(&store, ws, starrer, admin).await,
            Write::Trashing => {
                let trashed = store.delete_container(&self.open, admin).await;
                trashed.expect("the board goes to the trash");
            }
        }
        None
    }
}

/// Runs the two writes at once, one of which puts the star, and what came of it. The
/// first stops at a gate before what it stores or takes away (a trigger, with all it held
/// until then held still); the second starts on a store of its own. It is seen waiting for
/// the first before the gate opens, and reads what the first committed; or, of the
/// trashing and the star, which hold nothing the other does, it runs whole while the first
/// is stopped, which then writes by what it read before.
async fn race([first, second]: [Write; 2]) -> (Stars, Race, FavoriteAdded) {
    let test = Stars::start().await;
    let [open, _] = test.open_board().await;
    let race = Race {
        admin: test.admin.clone(),
        starrer: test.member("starrer").await,
        ws: test.ws.clone(),
        open,
    };
    let (event, table) = match first {
        Write::Star => ("INSERT", "favorites"),
        Write::Removal => ("DELETE", "workspace_members"),
        Write::Demotion => ("UPDATE", "workspace_members"),
        Write::Trashing => ("INSERT", "deleted_containers"),
    };
    let mut gate = Gate::before(&test, event, table, "true").await;
    let store = gate.second_store(&test).await;
    let is_apart = [first, second].contains(&Write::Trashing);
    let first = tokio::spawn(race.clone().write(first, test.store.clone()));
    let holder = gate.stopped(&first).await;
    let second = tokio::spawn(race.clone().write(second, store));
    let of_second = if is_apart {
        // It waits for nothing the first holds: were it to, it would not end in time.
        let of_second = ended(second).await;
        gate.open().await;
        of_second
    } else {
        gate.waits_for(holder, &second).await;
        gate.open().await;
        ended(second).await
    };
    let added = ended(first).await.or(of_second);
    (test, race, added.expect("one of them puts the star"))
}

/// A star put on an open board while its person is taken out of the workspace, or becomes
/// a guest, after that held their membership, waits, finds them out or not invited, and
/// puts nothing: without the asking under the hold it would be put after the change took
/// such stars, and stay. One put before, the change waiting for it, the change finds and
/// takes. (MF-2)
#[tokio::test]
async fn a_star_put_as_its_person_is_taken_out_or_becomes_a_guest_does_not_stay() {
    for (writes, expected) in [
        ([Write::Removal, Write::Star], FavoriteAdded::NotAMember),
        ([Write::Star, Write::Removal], FavoriteAdded::Added),
        ([Write::Demotion, Write::Star], FavoriteAdded::NotInvited),
        ([Write::Star, Write::Demotion], FavoriteAdded::Added),
    ] {
        let (test, race, added) = race(writes).await;
        assert_eq!(added, expected, "{writes:?}");
        let left = test.stored(&race.starrer).await;
        assert_eq!(left, [""; 0], "{writes:?}");
    }
}

/// A star put on an open board as the board goes to the trash, whichever of the two is
/// stopped before it stores what it is to while the other runs whole: neither holds what
/// the other does. The star stays on the board in the trash, as every star on what is
/// there does (the server leaves it out of the list until the board is back), and goes
/// once the board goes for good. (MF-2)
#[tokio::test]
async fn a_star_put_as_its_board_goes_to_the_trash_goes_with_the_board_for_good() {
    for writes in [
        [Write::Star, Write::Trashing],
        [Write::Trashing, Write::Star],
    ] {
        let (test, race, added) = race(writes).await;
        assert_eq!(added, FavoriteAdded::Added, "{writes:?}");
        let kept = test.stored(&race.starrer).await;
        assert_eq!(kept, [&*race.open], "{writes:?}: in the trash");
        test.purge_trash(i64::MAX).await.expect("purged");
        let left = test.stored(&race.starrer).await;
        assert_eq!(left, [""; 0], "{writes:?}: gone with the board");
    }
}
