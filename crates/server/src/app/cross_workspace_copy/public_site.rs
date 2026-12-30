//! Copying a published site into a workspace of the reader's own (`clonePublicSite`):
//! a template that anybody signed in takes, holding nothing of the people it came from.
//!
//! The site is read as anybody reads it, through its address and never through the
//! reader's session: a wiki's pages and their tree, or a board's properties, views and
//! cards, with the files their bodies show ([`OpenedSite::shows_file`]). Attachments,
//! comments, versions, reactions and members stay behind: the site shows none of them.
//! Before the copy is made, every block is emptied of people as the site shows it
//! ([`fvoci_model::Block::hide_people`], [`OpenedSite::people_since`]): its writers,
//! the users of its mentions, the values of its person properties and the people of
//! its views' filters. The copy then goes through the pipeline of a copy to another
//! workspace, which names its maker as the writer of everything, makes a reference to
//! anything outside the copy plain text, and holds the files to the target's storage.
//! No record of the copy is written in the site's organization: who copied a public
//! template is the reader's own.

use std::collections::HashMap;

use fvoci_model::{
    BlockType, ContainerKind, ContainerKinds, CopiedContainerResult, Session, WorkspaceRole, is_id,
};

use super::SourceSnapshot;
use crate::app::App;
use crate::app::accept_language::Device;
use crate::app::public_sites::{OpenedSite, SiteClone, accept_suggestions};
use crate::error::AppError;

impl App {
    /// Copies the site `clone.slug` into the workspace `clone.workspace_id` for the user
    /// of `session`, who becomes the copy's admin, as the module says.
    ///
    /// # Errors
    ///
    /// Returns 400 for no workspace, before any site is looked up; 429 for a client
    /// address with many answers of late that opened nothing; 404 for an address that
    /// opens no site, or a site that is not to be copied (its own setting, or its
    /// organization's `allowCopyOut`), which counts against the client's address as a
    /// read of it does (`App::shared_reads`); 404 for a workspace the user does not work
    /// in, as a guest too; the limits of the target (pages, storage); and the store's
    /// error.
    pub async fn clone_public_site(
        &self,
        session: &Session,
        clone: SiteClone<'_>,
        device: &Device,
    ) -> Result<CopiedContainerResult, AppError> {
        let workspace_id = clone.workspace_id.trim();
        if workspace_id.is_empty() {
            return Err(AppError::bad_request("workspaceId is required").with_field("workspaceId"));
        }
        self.shared_reads().admit(clone.address)?;
        let opened = match self.enter_public_site(clone.slug).await? {
            Some(opened) if opened.clone_allowed().await? => opened,
            _ => {
                self.shared_reads().failed(clone.address);
                return Err(AppError::not_found("site"));
            }
        };
        let missing = || AppError::not_found("workspace");
        if !is_id(workspace_id) {
            return Err(missing());
        }
        let entered = self
            .enter_workspace(session, workspace_id)
            .await?
            .ok_or_else(missing)?;
        // A guest makes nothing in the workspace, a copy neither.
        if entered.role == WorkspaceRole::Guest {
            return Err(missing());
        }
        let target_org_id = entered.app.store().tenant().org_id().ok_or_else(missing)?;
        let target_app = entered
            .app
            .in_workspace(workspace_id)
            .reaching(ContainerKinds::PUBLISHED);
        let snapshot = snapshot_without_people(&opened).await?;
        self.stage_and_commit_workspace_copy(
            &opened.app,
            &target_app,
            &target_org_id,
            workspace_id,
            &session.user_id,
            clone.title,
            device,
            snapshot,
            crate::auth::now_millis(),
        )
        .await
    }
}

/// The site's container and its blocks as the copy takes them: a wiki's pages, or a
/// board's cards and views, emptied of people. The files the copy takes are those their
/// bodies show, which are the files the site shows.
async fn snapshot_without_people(opened: &OpenedSite) -> Result<SourceSnapshot, AppError> {
    let app = &opened.app;
    let id = opened.container_id();
    app.write_container_bodies(id).await?;
    let mut container = app.container(id).await?;
    container.hide_people();
    // The site shows neither the container's own description nor its free-form
    // properties (it has a description of its own): the copy hands out neither. The
    // other settings of the container that the site does not show, as which property is
    // the due date, go with the copy: they name no one and say nothing of the source.
    container.description.clear();
    container.show_description = false;
    container.properties.clear();
    let taken: &[BlockType] = match opened.kind {
        ContainerKind::Wiki => &[BlockType::Page],
        _ => &[BlockType::Card, BlockType::View],
    };
    let mut blocks = app.blocks_for_container(id).await?;
    // What the site shows: no card template, no comment, no attachment.
    blocks.retain(|block| {
        taken.contains(&block.block_type) && block.deleted_at.is_none() && !block.is_template()
    });
    blocks.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
    for people in opened.people_since(container.person_properties()).await? {
        for block in &mut blocks {
            block.hide_people(&people);
        }
    }
    blocks.iter_mut().for_each(accept_suggestions);
    Ok(SourceSnapshot {
        container,
        blocks,
        schedule: None,
        external_titles: HashMap::new(),
        member_names: HashMap::new(),
    })
}
