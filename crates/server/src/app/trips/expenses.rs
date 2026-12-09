//! The expenses of a trip, with their splits, and its settlement.

use fvoci_model::{
    NewTripExpense, TripExpense, TripExpensePatch, TripSettlementSummary, compute_trip_settlement,
};

use super::{EDIT_DENIED, READ_DENIED};
use crate::app::App;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

impl App {
    /// Lists expenses of `container_id`.
    ///
    /// # Errors
    ///
    /// Returns 403/404 on access denial, or store errors.
    pub async fn list_trip_expenses(
        &self,
        container_id: &str,
        user_id: &str,
    ) -> Result<Vec<TripExpense>, AppError> {
        self.require_trip(
            container_id,
            user_id,
            ContainerPermission::View,
            READ_DENIED,
        )
        .await?;
        Ok(self.store().list_trip_expenses(container_id).await?)
    }

    /// Creates an expense and its splits on `container_id`.
    ///
    /// # Errors
    ///
    /// Returns 400 on invalid input, 403/404 on access denial, or store errors.
    pub async fn create_trip_expense(
        &self,
        container_id: &str,
        user_id: &str,
        input: &NewTripExpense,
    ) -> Result<TripExpense, AppError> {
        let ws = self
            .require_trip(
                container_id,
                user_id,
                ContainerPermission::ManageCards,
                EDIT_DENIED,
            )
            .await?;
        let saved = self
            .store()
            .create_trip_expense(container_id, input)
            .await?;
        self.notify_trip_changed(&ws, container_id, "expenses")
            .await;
        Ok(saved)
    }

    /// Patches an expense and (optionally) its splits on `container_id`.
    ///
    /// # Errors
    ///
    /// Returns 400 on invalid patch, 403/404 on denial or missing expense, or store errors.
    pub async fn patch_trip_expense(
        &self,
        container_id: &str,
        expense_id: &str,
        user_id: &str,
        patch: &TripExpensePatch,
    ) -> Result<TripExpense, AppError> {
        let ws = self
            .require_trip(
                container_id,
                user_id,
                ContainerPermission::ManageCards,
                EDIT_DENIED,
            )
            .await?;
        let saved = self
            .store()
            .patch_trip_expense(container_id, expense_id, patch)
            .await?;
        self.notify_trip_changed(&ws, container_id, "expenses")
            .await;
        Ok(saved)
    }

    /// Deletes an expense on `container_id`.
    ///
    /// # Errors
    ///
    /// Returns 403/404 on denial or missing expense, or store errors.
    pub async fn delete_trip_expense(
        &self,
        container_id: &str,
        expense_id: &str,
        user_id: &str,
    ) -> Result<(), AppError> {
        let ws = self
            .require_trip(
                container_id,
                user_id,
                ContainerPermission::ManageCards,
                EDIT_DENIED,
            )
            .await?;
        self.store()
            .delete_trip_expense(container_id, expense_id)
            .await?;
        self.notify_trip_changed(&ws, container_id, "expenses")
            .await;
        Ok(())
    }

    /// Computes multi-currency totals and minimal settlement transfers for `container_id`.
    ///
    /// # Errors
    ///
    /// Returns 403/404 on access denial, or store errors.
    pub async fn trip_settlement(
        &self,
        container_id: &str,
        user_id: &str,
    ) -> Result<TripSettlementSummary, AppError> {
        self.require_trip(
            container_id,
            user_id,
            ContainerPermission::View,
            READ_DENIED,
        )
        .await?;
        let settings = self.store().get_trip_settings(container_id).await?;
        let travelers = self.store().list_trip_travelers(container_id).await?;
        let expenses = self.store().list_trip_expenses(container_id).await?;
        Ok(compute_trip_settlement(&settings, &travelers, &expenses))
    }
}
