//! Store integration tests for `5d` (`Store::create_container_with_initial_members`):
//! - Verifies atomic creation of container + optional `first_view` + creator admin +
//!   initial direct users + workspace teams in one transaction (including descending
//!   caller user-ID order and bounded team `inherited_role` propagation onto the returned
//!   direct memberships).
//! - Verifies full transaction rollback (zero leaked containers, blocks, `container_members`,
//!   or `container_teams`) on cross-org user, cross-workspace user, soft-deleted user,
//!   cross-org team, cross-workspace team, and workspace guest assigned `Admin`.

use fvoci_model::{
    Block, BlockType, Container, ContainerKind, ContainerRole, ContainerVisibility,
    InitialContainerMember, InitialContainerMembers, InitialContainerTeam, MinimumRole, Workspace,
    WorkspaceRole, new_id,
};
use fvoci_store::{InitialMembersError, StoreError};

use crate::common::{self, TestStore};

#[derive(Debug, PartialEq, Eq)]
struct Counts {
    containers: i64,
    blocks: i64,
    container_members: i64,
    container_teams: i64,
}

async fn count_rows(test: &TestStore) -> Counts {
    let scalar = async |table: &str| -> i64 {
        let query = format!("SELECT COUNT(*)::text FROM {table}");
        test.system()
            .texts_unchecked(&query)
            .await
            .expect("count query")
            .into_iter()
            .next()
            .expect("count row")
            .parse()
            .expect("integer count")
    };
    Counts {
        containers: scalar("containers").await,
        blocks: scalar("blocks").await,
        container_members: scalar("container_members").await,
        container_teams: scalar("container_teams").await,
    }
}

#[tokio::test]
async fn create_container_with_initial_members_persists_atomically_with_unsorted_user_ids() {
    let test = common::setup().await;
    let admin = common::user(&test, "init_admin").await;
    let user_a = common::user(&test, "init_a").await;
    let user_b = common::user(&test, "init_b").await;
    let team_user = common::user(&test, "init_team_u").await;

    test.execute_unchecked(&format!(
        "UPDATE workspace_members SET role = 'admin' WHERE workspace_id = '{}' AND user_id = '{admin}'",
        test.workspace_id
    ))
    .await
    .expect("promote admin");
    let team_id = test
        .create_team(&test.workspace_id, "Alpha Team", &admin)
        .await
        .expect("create team");
    let higher_team_id = test
        .create_team(&test.workspace_id, "Beta Team", &admin)
        .await
        .expect("create second team");
    test.add_team_member(&test.workspace_id, &team_id, &team_user, &admin)
        .await
        .expect("add team member");

    // Supply user IDs in descending order; lock key sorting is unit-tested in
    // `container_membership::initial_members::tests`, while this verifies full round-trip
    // persistence and bounded multi-team inherited-role aggregation in PostgreSQL.
    let mut pair = [user_a.clone(), user_b.clone()];
    pair.sort_unstable();
    pair.reverse();
    // Put the viewer (`pair[1]`) in both teams (`Commenter` and `Editor`) so the returned
    // direct memberships prove `attach_inherited_for_members` aggregates `MAX` per user.
    test.add_team_member(&test.workspace_id, &team_id, &pair[1], &admin)
        .await
        .expect("add viewer to alpha team");
    test.add_team_member(&test.workspace_id, &higher_team_id, &pair[1], &admin)
        .await
        .expect("add viewer to beta team");
    let req = InitialContainerMembers {
        users: vec![
            InitialContainerMember {
                user_id: pair[0].clone(),
                role: ContainerRole::Editor,
            },
            InitialContainerMember {
                user_id: pair[1].clone(),
                role: ContainerRole::Viewer,
            },
        ],
        teams: vec![
            InitialContainerTeam {
                team_id: team_id.clone(),
                role: MinimumRole::Commenter,
            },
            InitialContainerTeam {
                team_id: higher_team_id.clone(),
                role: MinimumRole::Editor,
            },
        ],
    };
    let checked = req.check_request(&admin).expect("valid request");

    let mut container = Container {
        id: new_id(),
        workspace_id: test.workspace_id.clone(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title: "Atomic Board".to_owned(),
        ..Container::default()
    };
    let mut first_view = Block {
        id: new_id(),
        container_id: container.id.clone(),
        block_type: BlockType::View,
        title: "Main View".to_owned(),
        ..Block::default()
    };

    let created = test
        .create_container_with_initial_members(
            &mut container,
            Some(&mut first_view),
            &admin,
            &checked,
        )
        .await
        .expect("atomic create succeeds");
    assert_created_board_and_members(&test, &container.id, &created, &admin, &pair, &team_user)
        .await;
    test.teardown().await;
}

async fn assert_created_board_and_members(
    test: &TestStore,
    container_id: &str,
    members: &[fvoci_model::ContainerMember],
    admin: &str,
    pair: &[String; 2],
    team_user: &str,
) {
    assert_eq!(members.len(), 3, "creator + 2 initial direct users");
    assert!(
        members.iter().all(|m| m.user_id != team_user),
        "team-only users are not materialized as direct members"
    );
    let created_editor = members
        .iter()
        .find(|m| m.user_id == pair[0])
        .expect("editor direct member returned");
    assert_eq!(
        created_editor.inherited_role, None,
        "direct user outside granted teams gets no inherited role"
    );
    let created_viewer = members
        .iter()
        .find(|m| m.user_id == pair[1])
        .expect("viewer direct member returned");
    assert_eq!(created_viewer.role, ContainerRole::Viewer, "direct role");
    assert_eq!(
        created_viewer.inherited_role,
        Some(MinimumRole::Editor),
        "highest inherited role across multiple teams populated in 5d transaction"
    );
    assert_eq!(
        created_viewer.effective_role(),
        ContainerRole::Editor,
        "effective role takes highest team role"
    );

    let stored_board = test
        .get_container(container_id)
        .await
        .expect("stored board");
    assert_eq!(stored_board.title, "Atomic Board", "stored board title");
    let stored_blocks = test
        .get_blocks(&fvoci_store::BlockFilter {
            container_id: Some(container_id.to_owned()),
            ..Default::default()
        })
        .await
        .expect("stored blocks");
    assert_eq!(stored_blocks.len(), 1, "first view persisted");

    let effective = test
        .effective_container_members(container_id)
        .await
        .expect("effective members");
    assert_eq!(effective.len(), 4, "3 direct + 1 synthetic team member");
    let find_role = |uid: &str| {
        effective
            .iter()
            .find(|m| m.user_id == uid)
            .map(fvoci_model::ContainerMember::effective_role)
    };
    assert_eq!(find_role(admin), Some(ContainerRole::Admin), "admin role");
    assert_eq!(
        find_role(&pair[0]),
        Some(ContainerRole::Editor),
        "editor role"
    );
    assert_eq!(
        find_role(&pair[1]),
        Some(ContainerRole::Editor),
        "viewer boosted by highest team role"
    );
    assert_eq!(
        find_role(team_user),
        Some(ContainerRole::Commenter),
        "synthetic team member role"
    );
}

async fn assert_refused_rollback(
    test: &TestStore,
    admin: &str,
    label: &str,
    req: InitialContainerMembers,
    expected_pointer: &str,
    before: &Counts,
) {
    let checked = req.check_request(admin).expect("structurally valid");
    let mut container = Container {
        id: new_id(),
        workspace_id: test.workspace_id.clone(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Board,
        title: format!("Rollback {label}"),
        ..Container::default()
    };
    let mut view = Block {
        id: new_id(),
        container_id: container.id.clone(),
        block_type: BlockType::View,
        title: "View".to_owned(),
        ..Block::default()
    };
    let err = test
        .create_container_with_initial_members(&mut container, Some(&mut view), admin, &checked)
        .await
        .expect_err(label);
    match err {
        InitialMembersError::Store(StoreError::Refused(refusals)) => {
            assert_eq!(
                refusals.iter().next().expect("refusal").pointer.as_str(),
                expected_pointer,
                "{label}: {refusals:?}"
            );
        }
        other => panic!("{label}: expected StoreError::Refused, got {other:?}"),
    }
    assert_eq!(
        &count_rows(test).await,
        before,
        "{label}: rolled back cleanly"
    );
}

struct RollbackFixture {
    admin: String,
    valid_user: String,
    guest_user: String,
    other_ws_user: String,
    deleted_user: String,
    other_ws_team: String,
    foreign_user: String,
    foreign_team: String,
}

async fn seed_rollback_fixture(test: &TestStore) -> RollbackFixture {
    let admin = common::user(test, "rb_admin").await;
    let valid_user = common::user(test, "rb_valid").await;
    let guest_user = common::user(test, "rb_guest").await;
    let other_ws_user = common::user(test, "rb_other_ws").await;
    let deleted_user = common::user(test, "rb_deleted").await;

    test.execute_unchecked(&format!(
        "UPDATE workspace_members SET role = 'admin' WHERE workspace_id = '{}' AND user_id = '{admin}'",
        test.workspace_id
    ))
    .await
    .expect("admin ws");
    test.execute_unchecked(&format!(
        "UPDATE workspace_members SET role = 'guest' WHERE workspace_id = '{}' AND user_id = '{guest_user}'",
        test.workspace_id
    ))
    .await
    .expect("guest ws");
    test.execute_unchecked(&format!(
        "DELETE FROM workspace_members WHERE workspace_id = '{}' AND user_id = '{other_ws_user}'",
        test.workspace_id
    ))
    .await
    .expect("remove other_ws_user from default ws");
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET deleted_at = NOW() WHERE id = '{deleted_user}'"
        ))
        .await
        .expect("soft-delete user");

    let ws2 = Workspace {
        id: new_id(),
        ..Workspace::default()
    };
    test.create_workspace(&ws2).await.expect("create ws2");
    test.add_workspace_member(&ws2.id, &admin, WorkspaceRole::Admin)
        .await
        .expect("admin in ws2");
    test.add_workspace_member(&ws2.id, &other_ws_user, WorkspaceRole::Member)
        .await
        .expect("other_ws_user in ws2");
    let other_ws_team = test
        .create_team(&ws2.id, "WS2 Team", &admin)
        .await
        .expect("ws2 team");

    let (org2_id, org2_ws) = common::organization(&test.system(), "Other Org").await;
    let org2 = test.system().for_org(&org2_id).expect("org2 store");
    let foreign_user = common::user(&org2, "rb_foreign").await;
    org2.execute_unchecked(&format!(
        "UPDATE workspace_members SET role = 'admin' WHERE workspace_id = '{org2_ws}' AND user_id = '{foreign_user}'"
    ))
    .await
    .expect("foreign ws admin");
    let foreign_team = org2
        .create_team(&org2_ws, "Org2 Team", &foreign_user)
        .await
        .expect("foreign team");

    RollbackFixture {
        admin,
        valid_user,
        guest_user,
        other_ws_user,
        deleted_user,
        other_ws_team,
        foreign_user,
        foreign_team,
    }
}

#[tokio::test]
async fn create_container_with_initial_members_rolls_back_on_invalid_cross_org_and_guest_admin() {
    let test = common::setup().await;
    let fx = seed_rollback_fixture(&test).await;
    let before = count_rows(&test).await;
    let u = |id: &str, role| InitialContainerMember {
        user_id: id.to_owned(),
        role,
    };
    let t = |id: &str, role| InitialContainerTeam {
        team_id: id.to_owned(),
        role,
    };

    for (label, req, ptr) in [
        (
            "cross-org user",
            InitialContainerMembers {
                users: vec![
                    u(&fx.valid_user, ContainerRole::Viewer),
                    u(&fx.foreign_user, ContainerRole::Editor),
                ],
                teams: vec![],
            },
            "/members/users/1/userId",
        ),
        (
            "cross-workspace user",
            InitialContainerMembers {
                users: vec![
                    u(&fx.valid_user, ContainerRole::Viewer),
                    u(&fx.other_ws_user, ContainerRole::Editor),
                ],
                teams: vec![],
            },
            "/members/users/1/userId",
        ),
        (
            "soft-deleted user",
            InitialContainerMembers {
                users: vec![
                    u(&fx.valid_user, ContainerRole::Viewer),
                    u(&fx.deleted_user, ContainerRole::Editor),
                ],
                teams: vec![],
            },
            "/members/users/1/userId",
        ),
        (
            "cross-workspace team",
            InitialContainerMembers {
                users: vec![u(&fx.valid_user, ContainerRole::Viewer)],
                teams: vec![t(&fx.other_ws_team, MinimumRole::Editor)],
            },
            "/members/teams/0/teamId",
        ),
        (
            "cross-org team",
            InitialContainerMembers {
                users: vec![u(&fx.valid_user, ContainerRole::Viewer)],
                teams: vec![t(&fx.foreign_team, MinimumRole::Editor)],
            },
            "/members/teams/0/teamId",
        ),
    ] {
        assert_refused_rollback(&test, &fx.admin, label, req, ptr, &before).await;
    }

    let guest_req = InitialContainerMembers {
        users: vec![
            u(&fx.valid_user, ContainerRole::Editor),
            u(&fx.guest_user, ContainerRole::Admin),
        ],
        teams: vec![],
    }
    .check_request(&fx.admin)
    .expect("structurally valid");
    let mut container = Container {
        id: new_id(),
        workspace_id: test.workspace_id.clone(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Wiki,
        title: "Guest Admin Rollback".to_owned(),
        ..Container::default()
    };
    let err = test
        .create_container_with_initial_members(&mut container, None, &fx.admin, &guest_req)
        .await
        .expect_err("guest admin must fail");
    assert!(
        matches!(err, InitialMembersError::GuestRoleLimit { index: 1 }),
        "expected GuestRoleLimit at index 1, got {err:?}"
    );
    assert_eq!(
        count_rows(&test).await,
        before,
        "guest admin rolled back cleanly"
    );

    test.teardown().await;
}
