//! What an organization used of its monthly entitlements (`org_usage`), a row a calendar
//! month in UTC: counted by one upsert in the transaction of what it counts, which
//! counts nothing past the most it is given. The upsert's lock of the row has two at
//! once counted one after the other, and the second sees the first's count. A new month
//! is a new row: nothing resets a count. With the plans off nothing is counted and the
//! row is not touched, so that no lock of it serializes an organization's work.

use fvoci_model::{EntitlementMode, Entitlements, Limit, MailClass, PeriodYm, form_grace};

use super::plans::{PlanRead, read_plan};
use crate::Store;
use crate::db::{Id, Param, Scope, Time};
use crate::error::StoreError;
use crate::mail_outbox::NewMail;

/// What a form's card did to the month's count of its organization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FormCount {
    /// It was counted; `alert` when it took the month's cap and the organization's
    /// administrators are to be told, which happens once a month.
    Taken {
        /// Whether to tell the administrators.
        alert: bool,
    },
    /// It was not: the forms took the cap and the tenth more past it this month.
    OverQuota,
}

/// A count of `org_usage`.
#[derive(Debug, Clone, Copy)]
enum Meter {
    /// The cards the forms took.
    Forms,
    /// The messages of the workspaces' mail.
    Mail,
}

impl Meter {
    const fn column(self) -> &'static str {
        match self {
            Self::Forms => "form_submissions",
            Self::Mail => "workspace_mail",
        }
    }
}

/// Counts a card a form of the organization `org_id` takes at `at`: up to the month's
/// cap of its plan and a tenth more ([`form_grace`]), so that whoever answers last does
/// not lose what they wrote; past that, nothing. With the plans off nothing is counted.
pub(crate) async fn count_form(
    scope: &mut Scope<'_>,
    org_id: &str,
    at: i64,
) -> Result<FormCount, StoreError> {
    let Some(cap) = cap_of(scope, org_id, |plan| plan.form_submissions_per_month).await? else {
        return Ok(FormCount::Taken { alert: false });
    };
    let most = cap.get().map_or(Limit::Unlimited, |cap| {
        Limit::AtMost(cap.saturating_add(form_grace(cap)))
    });
    let period = period_of(at)?;
    let Some((count, alerted)) = upsert(scope, org_id, &period, Meter::Forms, most).await? else {
        return Ok(FormCount::OverQuota);
    };
    let reached = cap.get().is_some_and(|cap| count >= cap);
    if !reached || alerted {
        return Ok(FormCount::Taken { alert: false });
    }
    // The row is held by the upsert to the end of the transaction: no other card of the
    // month claims the alert meanwhile.
    let mut sql = scope.sql("UPDATE org_usage SET forms_alerted_at = ");
    sql.bind(Time(at))
        .push_bind(" WHERE org_id = ", Id(org_id))
        .push_bind(" AND period_ym = ", period.to_string());
    scope.execute(sql).await?;
    Ok(FormCount::Taken { alert: true })
}

/// Whether `mail` is past its organization's mail of the month, and is to end
/// `over_quota` unsent: a message of a workspace's work
/// ([`MailClass::WorkspaceOperational`]) is counted, and held past the cap of its plan;
/// what the law or an account's safety sends is neither.
pub(crate) async fn over_mail_quota(
    scope: &mut Scope<'_>,
    mail: &NewMail<'_>,
) -> Result<bool, StoreError> {
    match (mail.kind.class(), mail.org_id) {
        (MailClass::WorkspaceOperational, Some(org_id)) => {
            Ok(!count_mail(scope, org_id, mail.now).await?)
        }
        (MailClass::WorkspaceOperational, None) | (MailClass::StatutoryOrSecurity, _) => Ok(false),
    }
}

/// Counts a message of the workspaces of the organization `org_id` queued at `at`, and
/// says whether it is within the month's cap of its plan; one past it is not counted.
/// With the plans off nothing is counted, and every message is within.
async fn count_mail(scope: &mut Scope<'_>, org_id: &str, at: i64) -> Result<bool, StoreError> {
    let Some(cap) = cap_of(scope, org_id, |plan| plan.workspace_mail_per_month).await? else {
        return Ok(true);
    };
    let period = period_of(at)?;
    Ok(upsert(scope, org_id, &period, Meter::Mail, cap)
        .await?
        .is_some())
}

/// What an organization counted of its plan, but the bytes of its files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CountedUsage {
    /// Its members.
    pub members: u64,
    /// The cards its forms took in the month.
    pub form_submissions: u64,
    /// The messages its workspaces queued in the month, those held past the cap aside.
    pub workspace_mail: u64,
}

impl Store {
    /// The members of the handle's organization, and the cards its forms took and the
    /// messages its workspaces queued in `period`. With the plans off, `org_usage` is not
    /// read and the monthly counts are zero.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a query fails.
    pub async fn counted_usage(&self, period: PeriodYm) -> Result<CountedUsage, StoreError> {
        self.with_conn(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            let mut sql = scope.sql("SELECT COUNT(*) FROM organization_members WHERE org_id = ");
            sql.bind(Id(&org_id));
            let members = counted(scope.first(sql).await?.unwrap_or(0))?;
            let (form_submissions, workspace_mail) = match scope.entitlement_mode() {
                EntitlementMode::On => used_in(scope, &org_id, period).await?,
                EntitlementMode::Off => (0, 0),
            };
            Ok(CountedUsage {
                members,
                form_submissions,
                workspace_mail,
            })
        })
        .await
    }
}

/// The cards the forms of the organization `org_id` took and the messages its
/// workspaces queued in `period`.
async fn used_in(
    scope: &mut Scope<'_>,
    org_id: &str,
    period: PeriodYm,
) -> Result<(u64, u64), StoreError> {
    let mut sql =
        scope.sql("SELECT form_submissions, workspace_mail FROM org_usage WHERE org_id = ");
    sql.bind(Id(org_id))
        .push_bind(" AND period_ym = ", period.to_string());
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok((0, 0));
    };
    Ok((counted(row.int(0)?)?, counted(row.int(1)?)?))
}

/// The limit `pick` reads of the plan of `org_id`, as it is in this transaction; `None`
/// with the plans off, when nothing is read or counted.
async fn cap_of(
    scope: &mut Scope<'_>,
    org_id: &str,
    pick: fn(&Entitlements) -> Limit,
) -> Result<Option<Limit>, StoreError> {
    let mode = scope.entitlement_mode();
    if matches!(mode, EntitlementMode::Off) {
        return Ok(None);
    }
    let plan = read_plan(scope, org_id, PlanRead::Read).await?;
    Ok(Some(pick(&plan.resolve(mode))))
}

/// Counts one more of `meter` of `org_id` in `period` while the count is below `most`,
/// and returns the count then and whether the administrators were told of the forms'
/// cap this month; `None`, with nothing counted, when it is not.
async fn upsert(
    scope: &mut Scope<'_>,
    org_id: &str,
    period: &PeriodYm,
    meter: Meter,
    most: Limit,
) -> Result<Option<(u64, bool)>, StoreError> {
    let most = match most {
        Limit::AtMost(0) => return Ok(None),
        Limit::AtMost(most) => Some(i64::try_from(most).unwrap_or(i64::MAX)),
        Limit::Unlimited => None,
    };
    let column = meter.column();
    let mut sql = scope.sql([
        "INSERT INTO org_usage (org_id, period_ym, ",
        column,
        ") VALUES (",
    ]);
    sql.bind(Id(org_id))
        .push_bind(", ", period.to_string())
        .push([
            ", 1) ON CONFLICT (org_id, period_ym) DO UPDATE SET ",
            column,
            " = org_usage.",
            column,
            " + 1",
        ])
        .push_bind(" WHERE ", Param::OptInt(most))
        .push(["::bigint IS NULL OR org_usage.", column])
        .push_bind(" < ", Param::OptInt(most))
        .push([
            "::bigint RETURNING ",
            column,
            ", forms_alerted_at IS NOT NULL",
        ]);
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    Ok(Some((counted(row.int(0)?)?, row.bool(1)?)))
}

/// The month of `at` in UTC.
fn period_of(at: i64) -> Result<PeriodYm, StoreError> {
    PeriodYm::of_millis(at).map_err(|_| StoreError::TimeOutOfRange(at))
}

/// A count the database keeps, which is never below zero.
pub(super) fn counted(count: i64) -> Result<u64, StoreError> {
    u64::try_from(count).map_err(|error| StoreError::Corrupt {
        column: "org_usage",
        reason: error.to_string(),
    })
}
