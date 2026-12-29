//! The rows of the signups: who holds the names they ask for, the signup a link or a browser
//! proves, and how one is made, taken, renewed and discarded.

use std::collections::BTreeSet;

use fvoci_model::{PrivacyDestructionChannel, PrivacyDestructionKind};

use super::{ACCOUNT_NAMES_LOCK, COLUMNS, SIGNUP_LINK_LIFETIME_MILLIS};
use crate::db::{FromRow, Id, OptId, OptTime, Param, RowLock, Scope, Sql, Time, Unranked};
use crate::directory::{self, OpenedWall};
use crate::error::{StoreError, Taken};
use crate::link_locks::{self, Turn};
use crate::mail_outbox::{self, ClaimedMail};
use crate::operator_compliance::{self, NewOperatorAudit, NewPrivacyDestruction};
use crate::server_lock::ServerFence;
use crate::signups::types::{Proof, Signup, SignupStart};
use crate::{handles, users};

/// Holds account names across `users` and `signups` until the transaction ends.
pub(crate) async fn claim_account_names(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let rank = crate::db::LockRank::AccountNames;
    scope.wait_for_turn(rank, "names", ACCOUNT_NAMES_LOCK).await
}

/// Which of the name and address an unexpired registration holds at `now`.
pub(crate) async fn signup_has_names(
    scope: &mut Scope<'_>,
    username: &str,
    email: &str,
    now: i64,
) -> Result<Option<Taken>, StoreError> {
    holder_of_names(scope, Holders::Signups { live_at: now }, username, email).await
}

/// Who holds account names besides the table a new row goes into.
#[derive(Debug, Clone, Copy)]
enum Holders {
    /// The accounts, deleted or not.
    Accounts,
    /// The registrations that have not ended at `live_at`.
    Signups { live_at: i64 },
}

/// Which of the name and the address `holders` hold, in any letter case; the name
/// first where one holds each.
async fn holder_of_names(
    scope: &mut Scope<'_>,
    holders: Holders,
    username: &str,
    email: &str,
) -> Result<Option<Taken>, StoreError> {
    let from_where = match holders {
        Holders::Accounts => ") FROM users WHERE (lower(username) = lower(",
        Holders::Signups { .. } => ") FROM signups WHERE (lower(username) = lower(",
    };
    let mut sql = scope.sql("SELECT lower(username) = lower(");
    sql.bind(username)
        .push(from_where)
        .bind(username)
        .push(") OR lower(email) = lower(")
        .bind(email)
        .push("))");
    if let Holders::Signups { live_at } = holders {
        sql.push_bind(" AND expires_at > ", Time(live_at));
    }
    sql.push(" ORDER BY 1 DESC");
    Ok(match scope.fetch_optional(sql).await? {
        Some(row) if row.bool(0)? => Some(Taken::Username),
        Some(_) => Some(Taken::Email),
        None => None,
    })
}

/// Stores `signup`, holding its handle and address against every account and
/// registration; one that chose no handle is given one of its address first, not
/// `skip_handle` ([`handles::settle`]).
///
/// # Errors
///
/// Returns [`StoreError::Conflict`] if an account, deleted or not, or a registration
/// that has not ended has the name or the address, or a link that gives an account its
/// address back holds the address ([`crate::email_revert`]): as if that account had it.
pub(crate) async fn hold_names(
    scope: &mut Scope<'_>,
    signup: &mut Signup,
    skip_handle: Option<&str>,
) -> Result<(), StoreError> {
    claim_account_names(scope).await?;
    handles::settle(scope, &mut signup.username, &signup.email, skip_handle).await?;
    if let Some(taken) =
        holder_of_names(scope, Holders::Accounts, &signup.username, &signup.email).await?
    {
        return Err(StoreError::Conflict(taken));
    }
    if crate::email_revert::holds(scope, &signup.email, None, signup.created_at).await? {
        return Err(StoreError::Conflict(Taken::Email));
    }
    insert(scope, signup).await
}

async fn insert(scope: &mut Scope<'_>, signup: &Signup) -> Result<(), StoreError> {
    // The name of an organization is never empty: the empty one is of a registration
    // that starts none, and one by a link has no name at all.
    let (organization_name, invitation_id, invitation_org_id) = match &signup.start {
        SignupStart::Organization(name) => (Some(name.clone()), "", ""),
        SignupStart::Alone => (Some(String::new()), "", ""),
        SignupStart::Invitation { id, org_id } => (None, id.as_str(), org_id.as_str()),
    };
    let mut sql = scope.sql(["INSERT INTO signups (", COLUMNS, ") VALUES ("]);
    sql.bind(Id(&signup.id))
        .push_bind(", ", &signup.username)
        .push_bind(", ", &signup.email)
        .push_bind(", ", &signup.custom_name)
        .push_bind(", ", &signup.password_hash)
        .push_bind(", ", &signup.language)
        .push_bind(", ", Param::OptText(organization_name))
        .push_bind(", ", Time(signup.created_at))
        .push_bind(", ", Time(signup.expires_at))
        .push_bind(", ", OptId(invitation_id))
        .push_bind(", ", OptId(invitation_org_id))
        .push_bind(", NULLIF(", &signup.browser_hash)
        .push(", '')")
        .push_bind(", ", Param::OptText(signup.terms_version.clone()))
        .push_bind(", ", Param::OptText(signup.privacy_version.clone()))
        .push_bind(", ", OptTime(signup.consented_at))
        .push_bind(", ", signup.age_confirmed)
        .push(")");
    match scope.execute(sql).await {
        Ok(_) => Ok(()),
        Err(StoreError::Database(error)) => Err(users::unique_violation(error)),
        Err(error) => Err(error),
    }
}

/// The registration `proof` names, if it and its link have not ended by `now`.
pub(super) async fn find(
    scope: &mut Scope<'_>,
    proof: Proof<'_>,
    now: i64,
) -> Result<Option<Signup>, StoreError> {
    let mut sql = scope.sql(["SELECT ", COLUMNS, " FROM signups WHERE "]);
    push_proof(&mut sql, proof, now);
    sql.push_bind(" AND expires_at > ", Time(now));
    scope.first(sql).await
}

/// Removes the registration `signup_id` if `proof` still names it at `now`; says
/// whether it did. Of two transactions that take one, one does.
pub(crate) async fn take(
    scope: &mut Scope<'_>,
    signup_id: &str,
    proof: Proof<'_>,
    now: i64,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("DELETE FROM signups WHERE ");
    push_proof(&mut sql, proof, now);
    sql.push_bind(" AND expires_at > ", Time(now))
        .push_bind(" AND id = ", Id(signup_id));
    Ok(scope.execute(sql).await? == 1)
}

pub(crate) async fn record_signup_audit_in_tx(
    scope: &mut Scope<'_>,
    operator_audit: Option<&NewOperatorAudit<'_>>,
    user_id: &str,
) -> Result<(), StoreError> {
    if let Some(audit) = operator_audit {
        let mut entry = audit.clone();
        entry.subject_user_id = Some(user_id);
        operator_compliance::record_operator_audit_in_tx(scope, &entry).await?;
    }
    Ok(())
}

pub(super) fn push_proof(sql: &mut Sql, proof: Proof<'_>, now: i64) {
    match proof {
        Proof::Link(digest) => {
            sql.push_bind("token_hash = ", digest)
                .push_bind(" AND token_expires_at > ", Time(now));
        }
        Proof::Operator(username) => {
            sql.push_bind("lower(username) = lower(", username)
                .push(")");
        }
        Proof::OperatorSignupId(signup_id) => {
            sql.push_bind("id = ", Id(signup_id));
        }
    }
}

/// Removes the registration made from the browser whose marker has the digest
/// `browser`, if there is one, ended or not: its name and address are free again, and
/// the use of a link it was made by is given back, in whatever organization the link
/// is. For a transaction that stores what replaces it, and holds the turn: what it
/// holds besides is another link. Says whether there was one.
pub(crate) async fn discard_of_browser(
    scope: &mut Scope<'_>,
    browser: &str,
    turn: Turn,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql(["SELECT ", COLUMNS, " FROM signups WHERE browser_hash = "]);
    sql.bind(browser);
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(false);
    };
    discard(scope, &Signup::from_row(&row)?, Some(turn)).await
}

/// Removes the registration that waits at the address `email`, in any letter case, if
/// it was made by a link of the scope's organization, ended or not: for the
/// transaction that signs in the person the organization's provider vouches for at
/// that address, who needs no registration confirmed. Its name is free again, and the
/// use of the link is given back. A provider's word is worth nothing outside its
/// organization: a registration of its own, or by a link of another organization,
/// stays. Returns the identifier of the one that went.
pub(crate) async fn discard_at_address(
    scope: &mut Scope<'_>,
    email: &str,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        COLUMNS,
        " FROM signups WHERE lower(email) = lower(",
    ]);
    sql.bind(email)
        .push_bind(") AND invitation_org_id = ", scope.org()?);
    let Some(signup) = scope.first::<Signup>(sql).await? else {
        return Ok(None);
    };
    // The one link of the sign-in, after the account it signs in, which a deletion
    // does not hold.
    Ok(discard(scope, &signup, None).await?.then_some(signup.id))
}

/// Removes `signup`, giving back the use of the link it was made by; says whether it
/// was there still. The link is held first, as a confirmation holds it: the use goes
/// back only with the registration that took it, one confirmed meanwhile keeping it;
/// under the `turn`, after its organization's row.
pub(super) async fn discard(
    scope: &mut Scope<'_>,
    signup: &Signup,
    turn: Option<Turn>,
) -> Result<bool, StoreError> {
    hold_link_of(scope, signup, turn).await?;
    let mut sql = scope.sql("DELETE FROM signups WHERE id = ");
    sql.bind(Id(&signup.id));
    if scope.execute(sql).await? == 0 {
        return Ok(false);
    }
    give_back_use(scope, signup).await?;
    Ok(true)
}

/// A transaction's wall as it was opened for one link, or left as it was.
#[must_use = "the wall is closed again with `close_wall`"]
struct Wall(Option<OpenedWall>);

/// Opens the transaction's wall for a link of the organization `org_id`, to be closed
/// again with [`close_wall`]: a registration is no organization's, and the link one
/// was made by may be of another organization than the one a transaction that removes
/// it works in. Nothing but the statement on that one link, which names it and its
/// organization, runs while it is open. Only inside a transaction, whose setting it
/// is; nothing to do where the transaction is the link's organization's.
async fn open_wall(scope: &mut Scope<'_>, org_id: &str) -> Result<Wall, StoreError> {
    if scope.org_id().as_deref() == Some(org_id) {
        return Ok(Wall(None));
    }
    Ok(Wall(Some(directory::open_wall(scope).await?)))
}

/// Puts the transaction's wall back as it was before [`open_wall`].
async fn close_wall(scope: &mut Scope<'_>, wall: Wall) -> Result<(), StoreError> {
    match wall.0 {
        Some(opened) => directory::close_wall(scope, opened).await,
        None => Ok(()),
    }
}

/// Removes the registrations that ended by `now`, giving back the uses of the links
/// they were made by first; returns how many. Needs the system's reach: the links are
/// of every organization, and a statement the wall hides them from changes nothing.
/// The links are held after the rows of their organizations, and of the organizations
/// `more` names, whose registrations the caller writes after: a clean-up holds the
/// registrations of a link's board or workspace too, which their deletion deletes.
/// Under the `turn` if the caller holds it; taken here for more than one organization.
pub(super) async fn remove_ended(
    scope: &mut Scope<'_>,
    now: i64,
    turn: Option<Turn>,
    more: BTreeSet<String>,
) -> Result<u64, StoreError> {
    // Those made by a link one by one, each link held before its registration goes, as
    // a registration by it is made and confirmed: a use goes back only with the
    // registration that took it, one confirmed meanwhile keeping it.
    let mut sql = scope.sql(["SELECT ", COLUMNS, " FROM signups WHERE expires_at <= "]);
    sql.bind(Time(now))
        .push(" AND invitation_id IS NOT NULL ORDER BY invitation_org_id, invitation_id, id");
    let held: Vec<Signup> = scope.all(sql).await?;
    let mut organizations = more;
    organizations.extend(held.iter().filter_map(|signup| match &signup.start {
        SignupStart::Invitation { org_id, .. } => Some(org_id.clone()),
        SignupStart::Organization(_) | SignupStart::Alone => None,
    }));
    hold_organizations(scope, turn, &organizations).await?;
    let mut purged_ids = Vec::new();
    for signup in &held {
        // Its organization's row is held already.
        hold_link_of(scope, signup, None).await?;
        let mut sql = scope.sql("DELETE FROM signups WHERE id = ");
        sql.bind(Id(&signup.id))
            .push_bind(" AND expires_at <= ", Time(now));
        if scope.execute(sql).await? == 1 {
            give_back_use(scope, signup).await?;
            purged_ids.push(signup.id.clone());
        }
    }
    let mut sql = scope.sql("DELETE FROM signups WHERE invitation_id IS NULL AND expires_at <= ");
    sql.bind(Time(now)).push(" RETURNING id");
    let uninvited_purged: Vec<String> = scope.all(sql).await?;
    purged_ids.extend(uninvited_purged);
    for signup_id in &purged_ids {
        let subject_ref = operator_compliance::subject_ref_hash("signup", signup_id);
        operator_compliance::record_privacy_destruction_in_tx(
            scope,
            &NewPrivacyDestruction {
                subject_ref: &subject_ref,
                kind: PrivacyDestructionKind::ExpiredSignupPurged,
                actor_channel: PrivacyDestructionChannel::Housekeeping,
                actor_user_id: None,
                destroyed_items: serde_json::json!({ "signup": 1 }).into(),
                created_at: now,
            },
        )
        .await?;
    }
    Ok(u64::try_from(purged_ids.len()).unwrap_or(u64::MAX))
}

/// Holds the row of each of `organizations`, in their order: under the `turn` if the
/// caller holds it, and taken here for more than one; one organization's row alone
/// keeps its links in order (`link_locks`).
async fn hold_organizations(
    scope: &mut Scope<'_>,
    turn: Option<Turn>,
    organizations: &BTreeSet<String>,
) -> Result<(), StoreError> {
    if turn.is_none() && organizations.len() > 1 {
        link_locks::take_turn(scope).await?;
    }
    for org_id in organizations {
        let wall = open_wall(scope, org_id).await?;
        link_locks::hold_organization(scope, org_id).await?;
        close_wall(scope, wall).await?;
    }
    Ok(())
}

/// Holds the link a registration was made by, if it is there, against its acceptances
/// and confirmations, in whatever organization it is: under the `turn` after that
/// organization's row, as a deletion of the link's board or workspace holds them
/// (`link_locks`); without it alone, or after a row held already.
pub(super) async fn hold_link_of(
    scope: &mut Scope<'_>,
    signup: &Signup,
    turn: Option<Turn>,
) -> Result<(), StoreError> {
    if let SignupStart::Invitation { id, org_id } = &signup.start {
        let wall = open_wall(scope, org_id).await?;
        if turn.is_some() {
            link_locks::hold_organization(scope, org_id).await?;
        }
        let mut sql = scope.sql("SELECT id FROM invitations WHERE id = ");
        sql.bind(Id(id))
            .push_bind(" AND org_id = ", Id(org_id))
            // After the account a sign-in signs in, or under the turn after its
            // organization taken again: at no rank (`Scope::unranked_row_lock`).
            .push_lock(scope.unranked_row_lock(Unranked::LinkOfRegistration, RowLock::Update));
        scope.fetch_optional(sql).await?;
        close_wall(scope, wall).await?;
    }
    Ok(())
}

/// Gives back the use a registration took of the link it was made by, if it was, in
/// whatever organization the link is.
pub(super) async fn give_back_use(
    scope: &mut Scope<'_>,
    signup: &Signup,
) -> Result<(), StoreError> {
    if let SignupStart::Invitation { id, org_id } = &signup.start {
        let wall = open_wall(scope, org_id).await?;
        let mut sql = scope.sql("UPDATE invitations SET uses = uses - 1 WHERE id = ");
        sql.bind(Id(id))
            .push_bind(" AND org_id = ", Id(org_id))
            .push(" AND uses > 0");
        scope.execute(sql).await?;
        close_wall(scope, wall).await?;
    }
    Ok(())
}

/// The statement that gives the registration `signup_id` the link under `digest` for
/// a day from `now`, while it has not ended; its condition goes on.
pub(super) fn renewal(
    scope: &Scope<'_>,
    signup_id: &str,
    digest: &str,
    now: i64,
    claim: Option<(&ServerFence, &ClaimedMail)>,
) -> Sql {
    let mut sql = scope.sql("UPDATE signups SET token_hash = ");
    sql.bind(digest).push_bind(
        ", token_expires_at = ",
        Time(now.saturating_add(SIGNUP_LINK_LIFETIME_MILLIS)),
    );
    if let Some((_, mail)) = claim {
        mail_outbox::push_link_maker(&mut sql, mail);
    }
    sql.push_bind(" WHERE id = ", Id(signup_id))
        .push_bind(" AND expires_at > ", Time(now));
    if let Some((fence, mail)) = claim {
        mail_outbox::push_no_newer_maker(&mut sql, mail);
        mail_outbox::push_still_claimed(&mut sql, fence, mail);
    }
    sql
}
