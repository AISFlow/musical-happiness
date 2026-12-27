//! Who is a member of a board, with what role, and how a membership is added, changed and
//! taken away, also by many at once.

use super::*;
use fvoci_store::{MemberAdded as Added, MemberUpdated as Updated};

/// The membership of the user, as it is stored.
async fn member_of(store: &Store, board_id: &str, user_id: &str) -> ContainerMember {
    let member = store.get_member_for_container(board_id, user_id).await;
    member.expect("the member exists")
}

/// A test's store, a workspace, who `names` are and an open board of the first one's: none
/// of them is a member of either ([`let_in`]).
async fn board_of<const N: usize>(names: [&str; N]) -> (TestStore, String, [String; N], String) {
    let test = common::setup().await;
    let users = rows::users(&test, names).await;
    let workspace = common::workspace(&test).await;
    let board = stored_board(&test, &workspace, &users[0]).await;
    (test, workspace, users, board)
}

/// Lets the users into the workspace, as members of it.
async fn let_in(store: &Store, workspace_id: &str, users: &[String]) {
    for user in users {
        common::works_in(store, workspace_id, user).await;
    }
}

/// Saving a member stores them, or replaces the role they have; a member deleted is not
/// found, and deleting who is no member is no error.
#[tokio::test]
async fn a_member_is_saved_read_saved_again_and_deleted() {
    let (test, _, [user], board) = board_of(["user"]).await;
    let error = test.get_member_for_container(&board, &user).await;
    let error = error.expect_err("there is no such membership");
    assert!(matches!(error, StoreError::NotFound(_)), "got {error:?}");
    assert!(error.is_not_found(), "got {error:?}");
    assert_eq!(
        error.to_string(),
        format!("{{board member BoardID={board} UserID={user}}} not found"),
        "the error names the board and the user"
    );
    assert_eq!(test.get_members_for_user(&user).await.unwrap(), []);
    let absent = test.delete_member(&board, &user).await;
    absent.expect("deleting a member that does not exist succeeds");

    for member in [admin_of(&board, &user), editor_of(&board, &user)] {
        test.save_member(&member).await.unwrap();
        assert_eq!(member_of(&test, &board, &user).await, member);
        assert_eq!(members_of(&test, &board).await, [member], "one alone");
    }
    test.delete_member(&board, &user).await.unwrap();
    exact_not_found(test.get_member_for_container(&board, &user).await);
}

#[tokio::test]
async fn get_members_for_container() {
    let (test, workspace, [one, two, three], first) = board_of(["one", "two", "three"]).await;
    let second = stored_board(&test, &workspace, &one).await;
    assert_eq!(members_of(&test, &first).await, []);
    let of_first = vec![admin_of(&first, &one), editor_of(&first, &two)];
    let of_second = [admin_of(&second, &three)];
    save_members(&test, &of_first).await;
    save_members(&test, &of_second).await;
    assert_eq!(members_of(&test, &first).await, sorted_members(of_first));
    assert_eq!(members_of(&test, &second).await, of_second);
}

/// Saving a member stores its direct `role` and ignores transient `synthetic` and
/// `inherited_role` annotations.
#[tokio::test]
async fn save_member_stores_the_direct_role_only() {
    let (test, workspace, users, _) = board_of(["user", "member"]).await;
    let_in(&test, &workspace, &users).await;
    let [user, other] = users;
    let mut board = Container {
        minimum_role: MinimumRole::Editor,
        ..open_board(&workspace)
    };
    test.insert_container(&mut board, &user).await.unwrap();
    let direct = member(&board.id, &other, ContainerRole::Commenter);
    let annotated = ContainerMember {
        synthetic: true,
        inherited_role: Some(MinimumRole::Editor),
        ..direct.clone()
    };
    test.save_member(&annotated).await.unwrap();
    assert_eq!(member_of(&test, &board.id, &other).await, direct);
    assert_eq!(test.get_members_for_user(&other).await.unwrap(), [direct]);
}

// Membership changes that report what changed and enforce the last-administrator invariant
// atomically inside the store.

/// A user who is no member is added as they are given; one who is stays as they are,
/// whatever is offered: the same role, more rights or fewer.
#[tokio::test]
async fn add_member_stores_a_new_membership_and_leaves_an_existing_one() {
    let (test, _, [user, newcomer], board) = board_of(["user", "newcomer"]).await;
    let commenter = member(&board, &newcomer, ContainerRole::Commenter);
    let added = test.add_member(&commenter).await.unwrap();
    assert_eq!(added, Added::New(commenter.clone()), "none before");
    assert_eq!(members_of(&test, &board).await, [commenter]);

    let stored = editor_of(&board, &user);
    save_members(&test, std::slice::from_ref(&stored)).await;
    let before = members_of(&test, &board).await;
    for role in [
        ContainerRole::Editor,
        ContainerRole::Admin,
        ContainerRole::Viewer,
    ] {
        let answer = test.add_member(&member(&board, &user, role)).await.unwrap();
        assert_eq!(answer, Added::Existing(stored.clone()), "{role:?} offered");
        assert_eq!(members_of(&test, &board).await, before, "{role:?} offered");
    }
}

/// A membership needs its board and its user, and the refusal says which is missing. Text
/// that is no identifier names no board, as an identifier nothing has; for the user it is
/// refused as what it is.
#[tokio::test]
async fn add_member_to_a_board_or_of_a_user_that_does_not_exist_is_an_error() {
    let (test, _, [user], board) = board_of(["user"]).await;
    for (member, missing) in [
        (editor_of(&new_id(), &user), "board"),
        (editor_of(&board, &new_id()), "user"),
        (editor_of(NOT_AN_ID, &user), "board"),
    ] {
        let error = test.add_member(&member).await.expect_err(missing);
        assert!(
            matches!(&error, StoreError::NotFound(what) if what.contains(missing)),
            "{member:?}: no such {missing}: got {error:?}"
        );
        assert!(error.is_not_found(), "{member:?}: got {error:?}");
    }
    let error = test.add_member(&editor_of(&board, NOT_AN_ID)).await;
    let error = error.expect_err("text that is no identifier is no user");
    assert!(
        matches!(&error, StoreError::InvalidId(invalid) if invalid == NOT_AN_ID),
        "got {error:?}"
    );
    assert_eq!(members_of(&test, &board).await, []);
    assert_eq!(test.get_members_for_user(&user).await.unwrap(), []);
}

/// How many requests add the same user to the same board at once.
const RACING_ADDERS: usize = 8;

/// Two requests that add the same user at once end in one membership, the one that was
/// stored first; every other request is told of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_add_member_calls_end_in_one_membership_and_one_of_them_added_it() {
    let (test, workspace, [user], _) = board_of(["user"]).await;
    for round in 0..RACE_ROUNDS {
        let board = stored_board(&test, &workspace, &user).await;
        let mut adders = JoinSet::new();
        for number in 0..RACING_ADDERS {
            let offer = member(&board, &user, ContainerRole::ALL[number % 4]);
            let store = test.store.clone();
            adders.spawn(async move {
                let answer = store.add_member(&offer).await;
                (offer, answer.expect("adding a member succeeds"))
            });
        }
        let outcomes = adders.join_all().await;

        let members = members_of(&test, &board).await;
        let [stored] = &members[..] else {
            panic!("round {round}: one membership: {members:?}");
        };
        let mut added = Vec::new();
        for (offer, outcome) in &outcomes {
            match outcome {
                Added::New(_) => added.push(offer),
                Added::Existing(existing) => assert_eq!(
                    existing, stored,
                    "round {round}: who offered {offer:?} was told of the stored one"
                ),
            }
        }
        assert_eq!(added, [stored], "round {round}: one request added it");
    }
}

#[tokio::test]
async fn change_member_replaces_the_flags_of_a_membership_and_of_no_one_else() {
    let (test, workspace, users, board) = board_of(["admin", "member", "stranger"]).await;
    let_in(&test, &workspace, &users).await;
    let [admin, user, stranger] = &users;
    save_members(&test, &[admin_of(&board, admin), editor_of(&board, user)]).await;

    // Up to administrator and down again: there is another one.
    for role in [ContainerRole::Admin, ContainerRole::Viewer] {
        let change = member(&board, user, role);
        let outcome = test.change_member(&change).await.unwrap();
        assert_eq!(outcome, Updated::Done(change.clone()), "{role:?}");
        assert_eq!(member_of(&test, &board, user).await, change);
    }

    // Who is no member is not made one: on this board, on a board that does not exist
    // and on text that is no identifier.
    for change in [
        admin_of(&board, stranger),
        admin_of(&new_id(), user),
        admin_of(NOT_AN_ID, user),
    ] {
        let outcome = test.change_member(&change).await.unwrap();
        assert_eq!(outcome, Updated::NotAMember, "the change to {change:?}");
    }
    let members = members_of(&test, &board).await;
    assert_eq!(sorted_user_ids(&members), sorted([admin, user]));
    assert_eq!(test.get_members_for_user(stranger).await.unwrap(), []);
}

/// The only administrator keeps the role and stays, whatever other members there are.
#[tokio::test]
async fn the_only_administrator_neither_steps_down_nor_leaves() {
    let (test, _, [admin, editor], board) = board_of(["admin", "editor"]).await;
    let the_admin = admin_of(&board, &admin);
    save_members(&test, &[the_admin.clone(), editor_of(&board, &editor)]).await;
    let members = members_of(&test, &board).await;

    let stepping_down = test.change_member(&editor_of(&board, &admin)).await;
    assert_eq!(stepping_down.unwrap().as_change(), MemberChange::LastAdmin);
    let leaving = test.remove_member(&board, &admin).await.unwrap();
    assert_eq!(leaving, MemberChange::LastAdmin);
    assert_eq!(members_of(&test, &board).await, members, "nothing changed");
    // A change that leaves the admin role alone is made.
    let same = test.change_member(&the_admin).await.unwrap();
    assert_eq!(same, Updated::Done(the_admin.clone()), "stays admin");
    assert_eq!(members_of(&test, &board).await, members);

    let leaving = test.remove_member(&board, &editor).await.unwrap();
    assert_eq!(leaving, MemberChange::Done, "an editor may leave");
    assert_eq!(members_of(&test, &board).await, [the_admin]);
    // Who is no member (any more) is not removed: from this board, from a board that
    // does not exist and from text that is no identifier.
    let [unknown, no_id] = of_nothing();
    for board in [board, unknown, no_id] {
        let outcome = test.remove_member(&board, &editor).await.unwrap();
        assert_eq!(outcome, MemberChange::NotAMember, "board {board}");
    }
}

#[tokio::test]
async fn an_administrator_may_step_down_or_leave_while_another_one_exists() {
    let (test, workspace, users, board) = board_of(["first", "second", "third"]).await;
    let_in(&test, &workspace, &users).await;
    let [first, second, third] = &users;
    save_members(&test, &users.each_ref().map(|user| admin_of(&board, user))).await;

    let stepped = test.change_member(&editor_of(&board, first)).await.unwrap();
    assert_eq!(stepped.as_change(), MemberChange::Done, "two admins left");
    let left = test.remove_member(&board, second).await.unwrap();
    assert_eq!(left, MemberChange::Done, "one administrator is left");
    let stayed = sorted_members(vec![editor_of(&board, first), admin_of(&board, third)]);
    assert_eq!(members_of(&test, &board).await, stayed);

    // The one who stayed is the last, and is held to it either way.
    let refused = test.change_member(&editor_of(&board, third)).await.unwrap();
    assert_eq!(refused.as_change(), MemberChange::LastAdmin);
    let refused = test.remove_member(&board, third).await.unwrap();
    assert_eq!(refused, MemberChange::LastAdmin);
}

#[tokio::test]
async fn remove_member_ends_the_subscriptions_of_the_user_to_the_blocks_of_the_board() {
    let (test, workspace, [admin, user], _) = board_of(["admin", "member"]).await;
    let (left, left_card, _) = board_with_card_and_text(&test, &workspace, &admin).await;
    let (other, other_card, _) = board_with_card_and_text(&test, &workspace, &admin).await;
    for (board, card) in [(&left, &left_card), (&other, &other_card)] {
        save_members(&test, &[admin_of(board, &admin), editor_of(board, &user)]).await;
        subscribe(&test, card, &user).await;
        subscribe(&test, card, &admin).await;
    }

    let outcome = test.remove_member(&left, &user).await.unwrap();
    assert_eq!(outcome, MemberChange::Done, "the member left the board");
    assert_eq!(
        subscribed_block_ids(&test, &user).await,
        [other_card.as_str()],
        "the subscription to the card of the board the user is still on"
    );
    assert_eq!(
        subscribed_block_ids(&test, &admin).await,
        sorted([&left_card, &other_card]),
        "the subscriptions of who stayed are untouched"
    );
}

/// How an administrator gives up the role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GiveUp {
    /// Stays a member, as an editor.
    StepDown,
    /// Leaves the board.
    Leave,
}

impl GiveUp {
    async fn run(self, store: &Store, board_id: &str, user_id: &str) -> MemberChange {
        let board = editor_of(board_id, user_id);
        match self {
            Self::StepDown => store.change_member(&board).await.expect("ok").as_change(),
            Self::Leave => store.remove_member(board_id, user_id).await.expect("ok"),
        }
    }
}

/// The check for another administrator and the write are one step: of the two
/// administrators of a board who give up the role at once, however each does it, one is
/// refused and stays the administrator.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_two_administrators_who_give_up_the_role_at_once_one_is_refused() {
    let (test, workspace, users, _) = board_of(["first", "second", "editor"]).await;
    let_in(&test, &workspace, &users).await;
    let [first, second, editor] = &users;
    let pairs = [
        (GiveUp::StepDown, GiveUp::StepDown),
        (GiveUp::Leave, GiveUp::Leave),
        (GiveUp::StepDown, GiveUp::Leave),
    ];
    for (round, ways) in pairs.into_iter().cycle().take(3 * RACE_ROUNDS).enumerate() {
        let board = stored_board(&test, &workspace, first).await;
        let admins = [admin_of(&board, first), admin_of(&board, second)];
        save_members(&test, &admins).await;
        save_members(&test, &[editor_of(&board, editor)]).await;

        let mut racers = JoinSet::new();
        for (way, user) in [(ways.0, first), (ways.1, second)] {
            let (store, board, user) = (test.store.clone(), board.clone(), user.clone());
            racers.spawn(async move {
                let outcome = way.run(&store, &board, &user).await;
                (user, outcome)
            });
        }
        let outcomes = racers.join_all().await;

        let with = |wanted| {
            let some = outcomes
                .iter()
                .filter(move |(_, outcome)| *outcome == wanted);
            some.map(|(user, _)| user.as_str()).collect::<Vec<_>>()
        };
        let refused = with(MemberChange::LastAdmin);
        assert_eq!(
            (with(MemberChange::Done).len(), refused.len()),
            (1, 1),
            "round {round}, {ways:?}: one gave up the role and one was refused: {outcomes:?}"
        );
        let mut members = members_of(&test, &board).await;
        members.retain(|member| member.role == ContainerRole::Admin);
        assert_eq!(
            sorted_user_ids(&members),
            refused,
            "round {round}, {ways:?}: the one who was refused is the administrator"
        );
    }
}

// -- joining with the minimum role ------------------------------------------------------

/// Joining gives the board's minimum role to a user who is no member, raises a member
/// who is below it, and leaves alone a member who has it or more. It says which.
#[tokio::test]
async fn join_container_gives_the_minimum_role_raises_to_it_and_never_lowers() {
    use ContainerRole::{Admin, Commenter, Editor, Viewer};
    let test = common::setup().await;
    let [owner, user] = rows::users(&test, ["owner", "joiner"]).await;
    let workspace = common::workspace_of(&test, &[&owner]).await;
    let join = async |board: &str, user: &str| {
        let joined = test.join_container(board, user).await.expect("joined");
        let how = match &joined {
            Joined::New(_) => "new",
            Joined::Raised(_) => "raised",
            Joined::Already(_) => "already",
        };
        (how, joined.into_member().role)
    };

    let mut boards = Vec::new();
    for (minimum_role, role) in [
        (MinimumRole::Viewer, Viewer),
        (MinimumRole::Commenter, Commenter),
        (MinimumRole::Editor, Editor),
    ] {
        let mut board = Container {
            minimum_role,
            ..open_board(&workspace)
        };
        let made = test.insert_container_with_admin(&mut board, &owner).await;
        made.expect("the board is stored");
        assert_eq!(join(&board.id, &user).await, ("new", role));
        assert_eq!(join(&board.id, &user).await, ("already", role));
        let stored = member_of(&test, &board.id, &user).await;
        assert_eq!(stored.role, role, "as stored");
        if role > Viewer {
            save_members(&test, &[member(&board.id, &user, Viewer)]).await;
            assert_eq!(join(&board.id, &user).await, ("raised", role));
        }
        // The owner is the administrator and stays it.
        assert_eq!(join(&board.id, &owner).await, ("already", Admin));
        boards.push(board.id);
    }

    // A board whose minimum role is commenter: a viewer is raised, an editor is not.
    let board = &boards[1];
    for (before, how, after) in [
        (Viewer, "raised", Commenter),
        (Commenter, "already", Commenter),
        (Editor, "already", Editor),
    ] {
        save_members(&test, &[member(board, &user, before)]).await;
        assert_eq!(join(board, &user).await, (how, after), "{before:?}");
    }

    // What does not exist is not joined.
    not_found(test.join_container(&new_id(), &user).await);
    let error = test.join_container(board, &new_id()).await.unwrap_err();
    assert!(
        matches!(&error, StoreError::NotFound(what) if what == "user"),
        "{error:?}"
    );
}

/// The schema keeps what the model promises: a board's minimum role is one of the three,
/// never empty and never admin, whoever writes the row.
#[tokio::test]
async fn the_schema_refuses_a_minimum_role_that_is_none() {
    let (test, _, _, board) = board_of(["owner"]).await;
    let set =
        |role: &str| format!("UPDATE containers SET minimum_role = '{role}' WHERE id = '{board}'");
    let connection = test.database_connection();
    for role in ["", "admin", "owner"] {
        let refused = common::try_execute_raw(&connection, &set(role)).await;
        assert!(refused.is_err(), "{role:?} is stored: {refused:?}");
    }
    for role in ["viewer", "commenter", "editor"] {
        common::execute_raw(&connection, &set(role)).await;
        let stored = test.get_container(&board).await.unwrap();
        assert_eq!(stored.minimum_role.as_str(), role, "as written");
    }
}

/// Reading the membership and writing it are one step: of users who join a board at
/// once, each ends with one membership with the minimum role, and one call made it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn joining_at_once_makes_one_membership() {
    let (test, workspace, [owner, user], _) = board_of(["owner", "joiner"]).await;
    for round in 0..RACE_ROUNDS {
        let board = stored_board(&test, &workspace, &owner).await;
        let mut racers = JoinSet::new();
        for _ in 0..6 {
            let (store, board, user) = (test.store.clone(), board.clone(), user.clone());
            racers.spawn(async move { store.join_container(&board, &user).await });
        }
        let mut new = 0;
        for outcome in racers.join_all().await {
            match outcome.expect("joining succeeds") {
                Joined::New(_) => new += 1,
                Joined::Already(_) => {}
                Joined::Raised(member) => panic!("round {round}: raised: {member:?}"),
            }
        }
        assert_eq!(new, 1, "round {round}: one call made the membership");
        let members = members_of(&test, &board).await;
        let users = sorted_user_ids(&members);
        assert_eq!(users, [user.as_str()], "round {round}: one membership");
    }
}
