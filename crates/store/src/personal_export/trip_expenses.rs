//! A trip's expenses a page at a time, each with its splits, for the member's own
//! download: a trip holds up to 5,000 of them, and the download holds one page.

use std::collections::BTreeMap;

use fvoci_model::{TripExpense, TripExpenseSplit};

use crate::Store;
use crate::db::{Id, Ids, Time};
use crate::error::StoreError;
use crate::trips::expenses::{EXPENSE_COLUMNS, ExpenseRow, SplitRow};

impl Store {
    /// Reads at most `limit` (`1..=500`) expenses of the trip `container_id` in the
    /// handle's organization, those after `after` in the trip's order
    /// (`expense_date`, `created_at`, `id`), each with its splits by traveler. A trip that
    /// is not there, or not of the organization, has none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure and [`StoreError::Corrupt`] for a row
    /// that cannot be read.
    pub async fn trip_expenses_page(
        &self,
        container_id: &str,
        after: Option<&TripExpense>,
        limit: i64,
    ) -> Result<Vec<TripExpense>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                EXPENSE_COLUMNS,
                " FROM trip_expenses WHERE container_id = ",
            ]);
            sql.bind(Id(container_id))
                .push_bind(" AND org_id = ", scope.org()?);
            if let Some(last) = after {
                sql.push_bind(
                    " AND (expense_date, created_at, id) > (",
                    &last.expense_date,
                )
                .push_bind(", ", Time(last.created_at))
                .push_bind(", ", Id(&last.id))
                .push(")");
            }
            sql.push_bind(
                " ORDER BY expense_date ASC, created_at ASC, id ASC LIMIT ",
                limit.clamp(1, 500),
            );
            let mut expenses: Vec<TripExpense> = scope
                .all::<Vec<_>, ExpenseRow>(sql)
                .await?
                .into_iter()
                .map(|row| row.0)
                .collect();
            if expenses.is_empty() {
                return Ok(expenses);
            }
            let ids: Vec<&str> = expenses.iter().map(|expense| expense.id.as_str()).collect();
            let mut splits = scope.sql(
                "SELECT expense_id, traveler_id, share_minor, weight FROM trip_expense_splits \
                 WHERE org_id = ",
            );
            splits
                .bind(scope.org()?)
                .push_bind(" AND expense_id = ANY(", Ids(&ids))
                .push(") ORDER BY expense_id ASC, traveler_id ASC");
            let mut by_expense: BTreeMap<String, Vec<TripExpenseSplit>> = BTreeMap::new();
            for row in scope.all::<Vec<_>, SplitRow>(splits).await? {
                by_expense
                    .entry(row.expense_id)
                    .or_default()
                    .push(row.split);
            }
            for expense in &mut expenses {
                if let Some(splits) = by_expense.remove(&expense.id) {
                    expense.splits = splits;
                }
            }
            Ok(expenses)
        })
        .await
    }
}
