//! What the route inventory is asked about: a page, a unit, an automation, a comment and a
//! group, each made in a workspace.

use fvoci_model::{Block, BlockType, Container, ContainerVisibility, new_id};

/// A page of a new open wiki of the workspace, made by `owner`.
pub(crate) async fn a_page_in(
    store: &fvoci_store::Store,
    workspace_id: &str,
    owner: &str,
) -> Block {
    let mut wiki = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Open,
        kind: fvoci_model::ContainerKind::Wiki,
        title: "Hidden wiki".to_owned(),
        ..Container::default()
    };
    store
        .insert_container_with_admin(&mut wiki, owner)
        .await
        .expect("a wiki of the workspace");
    let new = fvoci_model::NewPage {
        title: "Hidden page".to_owned(),
        ..fvoci_model::NewPage::default()
    };
    store
        .create_page(&wiki.id, &new, fvoci_model::PageLimits::default(), owner)
        .await
        .expect("its page")
        .first
}

/// A unit of a new open course of the workspace, made by `owner`.
pub(crate) async fn a_unit_in(
    store: &fvoci_store::Store,
    workspace_id: &str,
    owner: &str,
) -> Block {
    let mut course = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Open,
        kind: fvoci_model::ContainerKind::Course,
        title: "Hidden course".to_owned(),
        ..Container::default()
    };
    store
        .insert_container_with_admin(&mut course, owner)
        .await
        .expect("a course of the workspace");
    let new = fvoci_model::NewUnit {
        title: "Hidden unit".to_owned(),
        ..fvoci_model::NewUnit::default()
    };
    store
        .create_unit(&course.id, &new, fvoci_model::CourseLimits::DEFAULT, owner)
        .await
        .expect("its unit")
        .first
}

/// A rule on the board, made by `owner`: its identifier.
pub(super) async fn an_automation_on(
    store: &fvoci_store::Store,
    board: &Container,
    owner: &str,
) -> String {
    let settings = fvoci_model::AutomationSettings {
        name: "Hidden rule".to_owned(),
        enabled: true,
        trigger: fvoci_model::AutomationTrigger::CardCreated {
            from: fvoci_model::CreatedFrom::Anywhere,
        },
        conditions: Vec::new(),
        actions: vec![fvoci_model::AutomationAction::AddComment {
            text: "Hidden note".to_owned(),
        }],
        time_zone: fvoci_model::TimeZone::default(),
    };
    store
        .create_board_automation(&board.id, &new_id(), &settings, owner)
        .await
        .expect("an automation of the board")
        .id
}

/// A comment on the page, by its maker.
pub(crate) async fn a_comment_on(store: &fvoci_store::Store, page: &Block) -> Block {
    let mut comment = Block {
        id: new_id(),
        container_id: page.container_id.clone(),
        parent_id: page.id.clone(),
        block_type: BlockType::Comment,
        ..Block::default()
    };
    store
        .insert_block(&mut comment, &page.created_by)
        .await
        .expect("a comment on the page");
    comment
}

/// A real group for every resource guard, including bodies that do not decode.
pub(super) async fn a_team_in(
    ts: &crate::common::TestServer,
    workspace_id: &str,
    owner: &str,
) -> String {
    ts.app.store().execute_unchecked(&format!(
        "UPDATE workspace_members SET role = 'admin' WHERE workspace_id = '{workspace_id}' AND user_id = '{owner}'"
    )).await.expect("the fixture owner administers its workspace");
    ts.app
        .store()
        .create_team(workspace_id, "Resource guard group", owner)
        .await
        .expect("a team in the resource's workspace")
}
