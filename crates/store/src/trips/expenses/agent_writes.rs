//! An expense of a trip written by an agent, which reads an amount as people write it in
//! the currency it saw the expense in, and is told that a traveler is not there rather
//! than that a value is wrong: both asked under the trip's lock, with the write.

use std::collections::BTreeSet;

use fvoci_model::{
    NewTripExpense, RefusalReason, Refusals, TRIP_MAX_SPLITS_PER_EXPENSE, TripExpense,
    TripExpensePatch, TripExpenseSplitInput, is_id,
};

use super::{create_in, patch_in};
use crate::Store;
use crate::db::{Id, Scope};
use crate::error::StoreError;
use crate::trips::lock_trip_container;

/// What became of a change to an expense by an agent.
#[derive(Debug, Clone, PartialEq)]
pub enum TripExpensePatched {
    /// The expense as it is now.
    Saved(Box<TripExpense>),
    /// Nothing changed: the expense is in this currency by now, not in the one its
    /// amounts were read in.
    InCurrency(String),
}

/// The currency of the expense `expense_id` of the trip.
async fn currency_of(
    scope: &mut Scope<'_>,
    container_id: &str,
    expense_id: &str,
) -> Result<String, StoreError> {
    let mut sql = scope.sql("SELECT currency FROM trip_expenses WHERE id = ");
    sql.bind(Id(expense_id))
        .push_bind(" AND container_id = ", Id(container_id))
        .push_bind(" AND org_id = ", scope.org()?);
    scope
        .first::<String>(sql)
        .await?
        .ok_or_else(|| StoreError::not_found("expense"))
}

/// Asks that `payer` and everyone who shares in `splits` is a traveler of the trip.
async fn require_travelers(
    scope: &mut Scope<'_>,
    container_id: &str,
    payer: Option<&str>,
    splits: &[TripExpenseSplitInput],
) -> Result<(), StoreError> {
    let sharing = splits.iter().map(|split| split.traveler_id.as_str());
    let named: BTreeSet<&str> = payer.into_iter().chain(sharing).collect();
    if named.is_empty() {
        return Ok(());
    }
    let mut sql = scope.sql("SELECT id FROM trip_travelers WHERE container_id = ");
    sql.bind(Id(container_id))
        .push_bind(" AND org_id = ", scope.org()?)
        .push(" AND id IN (")
        .bind_list(named.iter().map(|id| Id(id)))
        .push(")");
    if scope.fetch_all(sql).await?.len() == named.len() {
        Ok(())
    } else {
        Err(StoreError::not_found("traveler"))
    }
}

/// Refuses more sharers than an expense has, before anybody is looked for by as many
/// parameters, and a payer or a sharer that is no identifier as one who is not there:
/// the checks of an expense would refuse it for its form.
fn check_named(payer: Option<&str>, splits: &[TripExpenseSplitInput]) -> Result<(), StoreError> {
    if splits.len() > TRIP_MAX_SPLITS_PER_EXPENSE {
        let mut refused = Refusals::new();
        refused.refuse(
            "splits",
            RefusalReason::TooLong,
            format!("at most {TRIP_MAX_SPLITS_PER_EXPENSE} share an expense"),
        );
        return Err(StoreError::Refused(refused));
    }
    let sharing = splits.iter().map(|split| split.traveler_id.as_str());
    if payer.into_iter().chain(sharing).all(is_id) {
        Ok(())
    } else {
        Err(StoreError::not_found("traveler"))
    }
}

impl Store {
    /// The currency of the expense `expense_id` of the trip, which an amount that says
    /// none is read in.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the trip has no such expense.
    pub async fn trip_expense_currency(
        &self,
        container_id: &str,
        expense_id: &str,
    ) -> Result<String, StoreError> {
        self.with_conn(async |scope| currency_of(scope, container_id, expense_id).await)
            .await
    }

    /// As [`Store::create_trip_expense`], but that a payer or a sharer who is no
    /// traveler of the trip is not found.
    ///
    /// # Errors
    ///
    /// As [`Store::create_trip_expense`]; [`StoreError::NotFound`] also for a traveler.
    pub async fn create_trip_expense_by_agent(
        &self,
        container_id: &str,
        input: &NewTripExpense,
    ) -> Result<TripExpense, StoreError> {
        let payer = input.paid_by_traveler_id.as_deref();
        check_named(payer, &input.splits)?;
        input.validate()?;
        self.transaction(async |scope| {
            lock_trip_container(scope, container_id).await?;
            require_travelers(scope, container_id, payer, &input.splits).await?;
            create_in(scope, container_id, input).await
        })
        .await
    }

    /// As [`Store::patch_trip_expense`], but that a payer or a sharer `patch` names who
    /// is no traveler of the trip is not found, and that nothing changes if the expense
    /// is not in `read_in`, the currency the amounts of `patch` were read in: they are
    /// none of what another editor made it meanwhile, which is not taken back either.
    ///
    /// # Errors
    ///
    /// As [`Store::patch_trip_expense`]; [`StoreError::NotFound`] also for a traveler.
    pub async fn patch_trip_expense_by_agent(
        &self,
        container_id: &str,
        expense_id: &str,
        patch: &TripExpensePatch,
        read_in: Option<&str>,
    ) -> Result<TripExpensePatched, StoreError> {
        let payer = patch
            .paid_by_traveler_id
            .as_ref()
            .and_then(Option::as_deref);
        let splits = patch.splits.as_deref().unwrap_or_default();
        check_named(payer, splits)?;
        patch.validate()?;
        self.transaction(async |scope| {
            lock_trip_container(scope, container_id).await?;
            let currency = currency_of(scope, container_id, expense_id).await?;
            if read_in.is_some_and(|read_in| read_in != currency) {
                return Ok(TripExpensePatched::InCurrency(currency));
            }
            require_travelers(scope, container_id, payer, splits).await?;
            let saved = patch_in(scope, container_id, expense_id, patch).await?;
            Ok(TripExpensePatched::Saved(Box::new(saved)))
        })
        .await
    }
}
