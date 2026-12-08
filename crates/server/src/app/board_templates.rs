//! Database card templates (`board_card_templates`) application operations.

use fvoci_model::Card;
use fvoci_model::board_template::{
    BoardCardTemplate, BoardCardTemplatePatch, InstantiateCardTemplateRequest, NewBoardCardTemplate,
};

use super::changes::Changes;
use super::{App, Reached, body_of_markdown};
use crate::auth::now_millis;
use crate::error::{AppError, OrMissing};
use crate::permissions::ContainerPermission;

/// Refusal when the caller cannot manage board card templates.
pub const MANAGE_CARD_TEMPLATES_DENIED: &str = "access denied to manage board card templates";
/// Refusal when the caller cannot read board card templates.
pub const VIEW_CARD_TEMPLATES_DENIED: &str = "access denied to board card templates";
/// Refusal when the caller cannot instantiate a card from a template.
pub const INSTANTIATE_CARD_TEMPLATE_DENIED: &str = "access denied to create card";

impl App {
    /// Lists all card templates on `board_id`, default first then oldest first.
    ///
    /// # Errors
    ///
    /// Returns 404 `"board"` if the board is absent or a template, or the store's error.
    pub async fn list_board_card_templates(
        &self,
        on: &Reached,
    ) -> Result<Vec<BoardCardTemplate>, AppError> {
        let board = on.require(ContainerPermission::View, VIEW_CARD_TEMPLATES_DENIED)?;
        if board.is_template {
            return Err(AppError::not_found("board"));
        }
        Ok(self.store().list_board_card_templates(&board.id).await?)
    }

    /// Reads one card template on `board_id`.
    ///
    /// # Errors
    ///
    /// Returns 404 if the board or template does not exist, or the store's error.
    pub async fn get_board_card_template(
        &self,
        on: &Reached,
        template_id: &str,
    ) -> Result<BoardCardTemplate, AppError> {
        let board = on.require(ContainerPermission::View, VIEW_CARD_TEMPLATES_DENIED)?;
        if board.is_template {
            return Err(AppError::not_found("board"));
        }
        self.store()
            .get_board_card_template(&board.id, template_id)
            .await?
            .ok_or_else(|| AppError::not_found("card template"))
    }

    /// Creates a new card template on `board_id`.
    ///
    /// # Errors
    ///
    /// Returns 403 without `ManageProperties`, 404 if the board is absent or a template,
    /// 400 on validation or board cap failure, or the store's error.
    pub async fn create_board_card_template(
        &self,
        on: &Reached,
        input: &NewBoardCardTemplate,
    ) -> Result<BoardCardTemplate, AppError> {
        let board = on.require(
            ContainerPermission::ManageProperties,
            MANAGE_CARD_TEMPLATES_DENIED,
        )?;
        if board.is_template {
            return Err(AppError::not_found("board"));
        }
        self.check_card_relation_permissions(on.user_id(), board, &input.default_properties, &[])
            .await?;
        let created = self
            .store()
            .create_board_card_template(&board.id, input, on.user_id(), now_millis())
            .await?;
        Ok(created)
    }

    /// Updates an existing card template on `board_id`.
    ///
    /// # Errors
    ///
    /// Returns 403 without `ManageProperties`, 404 if the board or template does not exist,
    /// 400 on validation failure, or the store's error.
    pub async fn update_board_card_template(
        &self,
        on: &Reached,
        template_id: &str,
        patch: &BoardCardTemplatePatch,
    ) -> Result<BoardCardTemplate, AppError> {
        let board = on.require(
            ContainerPermission::ManageProperties,
            MANAGE_CARD_TEMPLATES_DENIED,
        )?;
        if board.is_template {
            return Err(AppError::not_found("board"));
        }
        if let Some(props) = &patch.default_properties {
            self.check_card_relation_permissions(on.user_id(), board, props, &[])
                .await?;
        }
        self.store()
            .update_board_card_template(&board.id, template_id, patch, now_millis())
            .await
            .or_missing("card template")
    }

    /// Deletes a card template from `board_id`.
    ///
    /// # Errors
    ///
    /// Returns 403 without `ManageProperties`, 404 if the board or template does not exist,
    /// or the store's error.
    pub async fn delete_board_card_template(
        &self,
        on: &Reached,
        template_id: &str,
    ) -> Result<(), AppError> {
        let board = on.require(
            ContainerPermission::ManageProperties,
            MANAGE_CARD_TEMPLATES_DENIED,
        )?;
        if board.is_template {
            return Err(AppError::not_found("board"));
        }
        self.store()
            .delete_board_card_template(&board.id, template_id)
            .await
            .or_missing("card template")
    }

    /// Atomically instantiates a new card from `template_id` on `board_id`, merging
    /// overrides, parsing `bodyMarkdown`, enforcing paired-board permissions, allocating
    /// the next card number, and broadcasting created/updated blocks.
    ///
    /// # Errors
    ///
    /// Returns 403 without `ManageCards`, 404 if the board or template does not exist,
    /// 400 on validation/relation/limit errors, or the store's error.
    pub async fn instantiate_board_card_template(
        &self,
        on: &Reached,
        template_id: &str,
        request: &InstantiateCardTemplateRequest,
    ) -> Result<Card, AppError> {
        let board = on.require(
            ContainerPermission::ManageCards,
            INSTANTIATE_CARD_TEMPLATE_DENIED,
        )?;
        if board.is_template {
            return Err(AppError::not_found("board"));
        }
        request.check_request()?;
        let template = self
            .store()
            .get_board_card_template(&board.id, template_id)
            .await?
            .ok_or_else(|| AppError::not_found("card template"))?;
        let mut merged_props = template.default_properties.clone();
        if let Some(overrides) = &request.properties {
            for (k, v) in overrides {
                merged_props.insert(k.clone(), v.clone());
            }
        }
        self.check_card_relation_permissions(on.user_id(), board, &merged_props, &[])
            .await?;
        let body = if template.body_markdown.trim().is_empty() {
            None
        } else {
            body_of_markdown(None, &template.body_markdown)?.into_body()
        };
        self.check_body_files(&board.id, body.as_ref()).await?;

        let now = now_millis();
        let (card_block, extra_changed) = self
            .store()
            .instantiate_board_card_template(
                &board.id,
                template_id,
                request,
                body,
                on.user_id(),
                now,
            )
            .await
            .or_missing("card template")?;

        self.tell(
            Changes::in_workspace(&board.workspace_id)
                .changed([card_block.clone()])
                .changed(extra_changed),
        );
        self.card_of_block(&card_block).await
    }
}
