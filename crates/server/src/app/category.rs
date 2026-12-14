//! A user's sidebar categories.

use std::collections::HashSet;

use fvoci_model::{
    Category, CategoryPatch, CategoryType, MAX_TIME_MILLIS, RefusalReason, Refusals,
};
use fvoci_store::categories::{CategoryPatchOutcome, DeletedCategoryMoves};

use super::App;
use crate::auth::now_millis;
use crate::error::{AppError, OrMissing};

/// What a request misses that names a category the user does not have.
pub(super) const CATEGORY: &str = "category";

/// The highest place a new category may ask for (`i32::MAX`). Making one moves every
/// category of the user in the workspace down by 10 (`Store::create_category`), so a place
/// near `i64::MAX` would overflow that move, then and at every category made after it.
const MOST_SORT_ORDER: i64 = 2_147_483_647;

impl App {
    /// Returns the category with the given identifier, deleted or not, whoever owns it.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if there is no such category, or the store's error if
    /// it cannot be read.
    pub async fn category(&self, category_id: &str) -> Result<Category, AppError> {
        Ok(self.store().get_category(category_id).await?)
    }

    /// Creates a category, giving it an identifier and timestamps if it has none, and
    /// tells the owner's connection about it.
    ///
    /// # Errors
    ///
    /// Returns a bad request if the category is not valid, has a time before the epoch or
    /// after [`MAX_TIME_MILLIS`], or asks for a place past `i32::MAX`; or the store's
    /// error if it cannot be written or read back.
    pub async fn create_category(&self, mut category: Category) -> Result<Category, AppError> {
        category.hydrate(now_millis());
        category.validate()?;
        refuse_out_of_range(&category)?;
        self.store().create_category(&category).await?;
        let created = self.store().get_category(&category.id).await?;
        self.ws().broadcast_category_change(&created).await;
        Ok(created)
    }

    /// Patches the display name of a user's category in a single transaction and
    /// broadcasts when the category actually changed. System categories and no-op
    /// patches return the existing category without updating or broadcasting.
    ///
    /// # Errors
    ///
    /// Returns not-found if `category_id` does not belong to `user_id` in `workspace_id`,
    /// bad-request if the patched name is invalid, and the store's error on database failure.
    pub async fn patch_category(
        &self,
        workspace_id: &str,
        user_id: &str,
        category_id: &str,
        patch: &CategoryPatch,
    ) -> Result<Category, AppError> {
        let outcome = self
            .store()
            .patch_category(workspace_id, category_id, user_id, patch)
            .await
            .map_err(|error| {
                if error.is_not_found() {
                    AppError::not_found(CATEGORY)
                } else {
                    error.into()
                }
            })?;
        match outcome {
            CategoryPatchOutcome::Updated(updated) => {
                self.ws().broadcast_category_change(&updated).await;
                Ok(updated)
            }
            CategoryPatchOutcome::Unchanged(existing) => Ok(existing),
        }
    }

    /// Deletes one of a user's categories in a workspace, after moving its boards to the
    /// user's default category, and tells the owner's connection about it.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if the user has no such category in the workspace (also if
    /// it is deleted already), a permission error if it is a system category, or the
    /// store's error if a read or write fails.
    pub async fn delete_category(
        &self,
        category_id: &str,
        user_id: &str,
        workspace_id: &str,
    ) -> Result<Category, AppError> {
        let existing = self
            .user_category(workspace_id, user_id, category_id)
            .await?;
        if existing.category_type == CategoryType::System {
            return Err(AppError::forbidden("a system category cannot be deleted"));
        }

        let category_containers = self.user_category_containers(user_id, workspace_id).await?;
        let Some(default_category_id) = category_containers
            .iter()
            .find(|entry| entry.category.category_type == CategoryType::System)
            .map(|entry| entry.category.id.clone())
        else {
            return Err(AppError::internal(
                "deleteCategory: no default category found",
            ));
        };
        let outcome = self
            .store()
            .delete_category_moving_to_default(
                category_id,
                &default_category_id,
                user_id,
                workspace_id,
            )
            .await?;

        self.finish_deleted_category(
            category_id,
            &default_category_id,
            user_id,
            workspace_id,
            outcome,
        )
        .await;

        // The category is gone from the store. What is sent to the user's connections is
        // the category as it was, marked as deleted now.
        let deleted = Category {
            deleted_at: Some(now_millis()),
            ..existing
        };
        self.ws().broadcast_category_change(&deleted).await;
        Ok(deleted)
    }

    /// Best-effort post-commit follow-up after [`Store::delete_category_moving_to_default`]
    /// has already committed: announces the updated default category and re-files any legacy
    /// cross-workspace filings without turning a committed deletion into a 5xx or skipping
    /// the category deletion broadcast.
    async fn finish_deleted_category(
        &self,
        category_id: &str,
        default_category_id: &str,
        user_id: &str,
        workspace_id: &str,
        outcome: DeletedCategoryMoves,
    ) {
        if !outcome.moved.is_empty() {
            match self.read_category_containers(user_id, workspace_id).await {
                Ok(updated) => {
                    if let Err(error) = self
                        .tell_category_containers(
                            workspace_id,
                            user_id,
                            default_category_id,
                            &updated,
                        )
                        .await
                    {
                        tracing::warn!(
                            %error,
                            category_id,
                            default_category_id,
                            "deleteCategory: post-commit default-category broadcast failed"
                        );
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        %error,
                        category_id,
                        default_category_id,
                        "deleteCategory: post-commit sidebar refresh read failed"
                    );
                }
            }
        }
        for (container_id, other_workspace_id) in outcome.elsewhere {
            match self.works_in_workspace(user_id, &other_workspace_id).await {
                Ok(true) => {
                    if let Err(error) = self
                        .add_containers_to_default_category(
                            user_id,
                            &other_workspace_id,
                            std::slice::from_ref(&container_id),
                        )
                        .await
                    {
                        tracing::warn!(
                            %error,
                            category_id,
                            container_id = %container_id,
                            other_workspace_id = %other_workspace_id,
                            "deleteCategory: post-commit cross-workspace re-filing failed"
                        );
                    }
                }
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(
                        %error,
                        category_id,
                        container_id = %container_id,
                        other_workspace_id = %other_workspace_id,
                        "deleteCategory: post-commit workspace membership check failed"
                    );
                }
            }
        }
    }

    /// Returns one of a user's categories in a workspace.
    ///
    /// # Errors
    ///
    /// Returns a not-found error if there is no such category, or it is another user's or
    /// in another workspace: the categories of a user are nobody else's
    /// business, so for everyone else they do not exist.
    pub(crate) async fn user_category(
        &self,
        workspace_id: &str,
        user_id: &str,
        category_id: &str,
    ) -> Result<Category, AppError> {
        let category = self
            .store()
            .get_category(category_id)
            .await
            .or_missing(CATEGORY)?;
        if category.user_id != user_id || category.workspace_id != workspace_id {
            return Err(AppError::not_found(CATEGORY));
        }
        Ok(category)
    }

    /// Puts a user's categories in a workspace into the given order and tells the user's
    /// connection about it. Returns the order.
    ///
    /// # Errors
    ///
    /// Returns a bad request if `new_order` does not name exactly as many categories as
    /// the user has, or names one the user does not have, and the store's error if a
    /// read or write fails.
    pub async fn reorder_categories(
        &self,
        user_id: &str,
        workspace_id: &str,
        new_order: Vec<String>,
    ) -> Result<Vec<String>, AppError> {
        self.verify_new_categories_match_existing(user_id, workspace_id, &new_order)
            .await?;
        let new_order = self
            .store()
            .reorder_categories(user_id, workspace_id, new_order)
            .await?;
        self.ws()
            .broadcast_category_reorder(workspace_id, user_id, &new_order)
            .await;
        Ok(new_order)
    }

    /// Checks that a new order names every category of the user once and nothing else.
    async fn verify_new_categories_match_existing(
        &self,
        user_id: &str,
        workspace_id: &str,
        new_order: &[String],
    ) -> Result<(), AppError> {
        let existing = self
            .store()
            .get_user_categories(user_id, workspace_id)
            .await?;
        if new_order.len() != existing.len() {
            return Err(AppError::bad_request(format_args!(
                "the new order must list every category once: it has {}, the user has {}",
                new_order.len(),
                existing.len(),
            )));
        }
        let mut seen = HashSet::with_capacity(new_order.len());
        for category_id in new_order {
            if !seen.insert(category_id.as_str()) {
                return Err(AppError::bad_request(format_args!(
                    "the new order lists {category_id} more than once"
                )));
            }
        }
        let existing_ids: HashSet<&str> = existing
            .iter()
            .map(|category| category.id.as_str())
            .collect();
        match new_order
            .iter()
            .find(|category_id| !existing_ids.contains(category_id.as_str()))
        {
            Some(unknown) => Err(AppError::bad_request(format_args!(
                "the new order names {unknown}, which is none of the user's categories"
            ))),
            None => Ok(()),
        }
    }
}

/// Refuses what a client may choose of a new category past what the store keeps whole: a
/// time before the epoch or after [`MAX_TIME_MILLIS`] (the last a JavaScript `Date` holds;
/// `i64::MAX` itself would be stored as PostgreSQL's `infinity`), and a place past
/// [`MOST_SORT_ORDER`].
fn refuse_out_of_range(category: &Category) -> Result<(), AppError> {
    let mut refused = Refusals::new();
    for (member, time) in [
        ("createdAt", category.created_at),
        ("updatedAt", category.updated_at),
    ] {
        if !(0..=MAX_TIME_MILLIS).contains(&time) {
            refused.refuse(
                member,
                RefusalReason::Invalid,
                format!("{member} must be from 0 to {MAX_TIME_MILLIS}"),
            );
        }
    }
    if category.sort_order > MOST_SORT_ORDER {
        refused.refuse(
            "sortOrder",
            RefusalReason::Invalid,
            format!("sortOrder must be at most {MOST_SORT_ORDER}"),
        );
    }
    refused.into_result().map_err(AppError::from)
}
