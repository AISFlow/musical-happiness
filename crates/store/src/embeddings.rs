//! The embeddings of an organization's text (`org_embeddings` and the vectors of its
//! blocks, files and pages of the library): what its administrators chose, the model the
//! server resolved of it (the active model, every vector's), and the job that makes the
//! vectors.
//!
//! A write of a source owes it an embedding in its own transaction, by trigger
//! (`search_blocks_owe_embedding` and its two twins): an organization that is shared and has an active model, a
//! container that is no diary. The job ([`jobs`]) takes the organizations in turn, the
//! one served the longest ago first, reads what is owed of one of them with the same
//! exclusions in the statement that reads its text, and writes the vectors only of the
//! text as it read it. A change of the active model leaves the former model's vectors
//! to be deleted a batch at a time and the text to be queued again from the start
//! ([`upkeep`]). The searches read the vectors of the active model alone, nearest first
//! ([`nearest`]).
//!
//! The store never sees a key: what the server sealed for the organization, and the
//! hint it shows of it.

pub mod jobs;
pub mod nearest;
pub mod orgs;
pub mod upkeep;

pub use jobs::{EmbeddingSource, TakenJob, Written};
pub use nearest::{MAX_SIMILAR_PAPERS, VectorFound, VectorQuery};
pub use orgs::EmbeddingOrg;
pub use upkeep::{EmbeddingProgress, PROGRESS_COUNT_CAP};

use fvoci_model::AuditAction;
use fvoci_model::search::embedding::{ModelId, ModelName, Provider};

use crate::Store;
use crate::audit::{self, AuditEntry};
use crate::db::{FromRow, OptId, Param, Row, Scope, Time};
use crate::error::StoreError;
use crate::org_admin::held_by_admin;
use crate::org_ai::ApiKeyChange;

/// The columns of the settings, in the order [`OrgEmbeddings::from_row`] reads them.
pub(crate) const COLUMNS: &str = "provider, model, endpoint, api_key_sealed, key_hint, \
     private_only, active_provider, active_model, active_dimensions::bigint, purge_pending, \
     backfill_stage IS NOT NULL, paused_until, pause_reason, updated_at, updated_by";

/// An organization's embeddings, as they are stored.
#[derive(Clone, PartialEq, Eq)]
pub struct OrgEmbeddings {
    /// Who makes them, as its administrators chose.
    pub provider: Provider,
    /// The provider's model they chose; `None` for the provider's default.
    pub model: Option<ModelName>,
    /// The organization's own endpoint, for [`Provider::Custom`].
    pub endpoint: Option<String>,
    /// The organization's key as the server sealed it for it; `None` for none.
    pub sealed_api_key: Option<String>,
    /// What is shown of the key: its last characters behind an ellipsis.
    pub key_hint: String,
    /// Whether the hosted lane is refused to it: its own provider, or nothing.
    pub private_only: bool,
    /// The model of its vectors now; `None` for none: its search is lexical alone.
    pub active: Option<ModelId>,
    /// Whether the vectors of a former model are still to be deleted.
    pub purge_pending: bool,
    /// Whether its text is still being queued again after a change of model.
    pub backfilling: bool,
    /// Until when the job leaves it alone, its provider having refused or failed.
    pub paused_until: Option<i64>,
    /// Why the job leaves it alone, if it does.
    pub pause_reason: Option<String>,
    /// When its administrators last changed it; 0 for never.
    pub updated_at: i64,
    /// Who changed it last; `None` if nobody did, or their account is gone.
    pub updated_by: Option<String>,
}

impl Default for OrgEmbeddings {
    /// What an organization has before anybody sets anything: the platform's model,
    /// where its plan lets it, and no vector yet.
    fn default() -> Self {
        Self {
            provider: Provider::Hosted,
            model: None,
            endpoint: None,
            sealed_api_key: None,
            key_hint: String::new(),
            private_only: false,
            active: None,
            purge_pending: false,
            backfilling: false,
            paused_until: None,
            pause_reason: None,
            updated_at: 0,
            updated_by: None,
        }
    }
}

impl std::fmt::Debug for OrgEmbeddings {
    /// Leaves out the sealed key and its hint, saying only whether there is one.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrgEmbeddings")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("endpoint", &self.endpoint)
            .field("has_api_key", &self.sealed_api_key.is_some())
            .field("private_only", &self.private_only)
            .field("active", &self.active)
            .field("paused_until", &self.paused_until)
            .finish_non_exhaustive()
    }
}

/// `text` as `T`, or the column's corruption.
fn parsed<T: std::str::FromStr>(column: &'static str, text: &str) -> Result<T, StoreError> {
    text.parse().map_err(|_| StoreError::Corrupt {
        column,
        reason: format!("{text:?} is not one"),
    })
}

/// The active model of three columns, all or none.
fn active_model(
    provider: Option<String>,
    model: Option<String>,
    dimensions: Option<i64>,
) -> Result<Option<ModelId>, StoreError> {
    match (provider, model, dimensions) {
        (None, None, None) => Ok(None),
        (Some(provider), Some(model), Some(1024)) => Ok(Some(ModelId {
            provider: parsed("active_provider", &provider)?,
            model: parsed("active_model", &model)?,
        })),
        _ => Err(StoreError::Corrupt {
            column: "active_model",
            reason: "the active model is not whole".to_owned(),
        }),
    }
}

impl OrgEmbeddings {
    /// The settings of [`COLUMNS`] as `row` has them from its column `at` on.
    pub(crate) fn from_row_at(row: &Row, at: usize) -> Result<Self, StoreError> {
        let model = row.text(at + 1)?;
        Ok(Self {
            provider: parsed("provider", &row.text(at)?)?,
            model: (!model.is_empty())
                .then(|| parsed("model", &model))
                .transpose()?,
            endpoint: row.opt_text(at + 2)?,
            sealed_api_key: row.opt_text(at + 3)?,
            key_hint: row.text(at + 4)?,
            private_only: row.bool(at + 5)?,
            active: active_model(
                row.opt_text(at + 6)?,
                row.opt_text(at + 7)?,
                row.opt_int(at + 8)?,
            )?,
            purge_pending: row.bool(at + 9)?,
            backfilling: row.bool(at + 10)?,
            paused_until: row.opt_time(at + 11)?,
            pause_reason: row.opt_text(at + 12)?,
            updated_at: row.time(at + 13)?,
            updated_by: row.opt_id(at + 14)?,
        })
    }
}

impl FromRow for OrgEmbeddings {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Self::from_row_at(row, 0)
    }
}

/// A change of an organization's embeddings by its administrators, whole: what is not
/// changed is given as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgEmbeddingsChange {
    /// Who makes them.
    pub provider: Provider,
    /// The provider's model; `None` for its default.
    pub model: Option<ModelName>,
    /// The organization's own endpoint, for [`Provider::Custom`] alone.
    pub endpoint: Option<String>,
    /// What becomes of the organization's key. One that is kept is kept only for the
    /// provider and the endpoint it was given for: a change of either clears it.
    pub api_key: ApiKeyChange,
    /// Whether the hosted lane is refused to it.
    pub private_only: bool,
}

impl Store {
    /// The embeddings of the handle's organization; the defaults where none were stored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if the query fails.
    pub async fn org_embeddings(&self) -> Result<OrgEmbeddings, StoreError> {
        self.with_conn(async |scope| Ok(read(scope).await?.unwrap_or_default()))
            .await
    }

    /// The handle's organization as the embeddings see it: whether it is shared, and its
    /// embeddings (the defaults where none were stored).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a query fails.
    pub async fn embedding_org(&self) -> Result<EmbeddingOrg, StoreError> {
        self.with_conn(async |scope| {
            let org_id = scope.org_id().ok_or(StoreError::NoOrganization)?;
            let mut sql = scope
                .sql("SELECT EXISTS (SELECT 1 FROM organizations WHERE kind = 'shared' AND id = ");
            sql.bind(scope.org()?).push(")");
            let shared: bool = scope.first(sql).await?.unwrap_or(false);
            Ok(EmbeddingOrg {
                org_id,
                shared,
                settings: read(scope).await?.unwrap_or_default(),
            })
        })
        .await
    }

    /// Stores `change` as the embeddings of the handle's organization, as `actor_id`,
    /// its administrator, makes it, and records what it changed
    /// (`org_embeddings_updated`, by name, never the key). A change that changes nothing
    /// writes nothing; one that does gives the sources given up on another go (a refusal
    /// may have been of a setting). The active model is the server's to resolve again
    /// after it ([`Store::activate_embeddings`]), first at the job's next run (it is
    /// noted resolved never: `Store::embedding_orgs_to_resolve`); a change of endpoint
    /// takes it away at once, and every vector of the organization goes before one is
    /// active again: the endpoint before may have served another model under the same
    /// name.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `actor_id` administers the organization no
    /// more, [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn put_org_embeddings(
        &self,
        change: &OrgEmbeddingsChange,
        actor_id: &str,
    ) -> Result<OrgEmbeddings, StoreError> {
        self.transaction(async |scope| {
            held_by_admin(scope, actor_id).await?;
            let before = read(scope).await?.unwrap_or_default();
            let (sealed, hint) = kept_key(&before, change);
            let changed = changed_names(&before, change, sealed.as_deref());
            if changed.is_empty() {
                return Ok(before);
            }
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO org_embeddings (org_id, provider, model, endpoint, api_key_sealed, \
                 key_hint, private_only, updated_at, updated_by) VALUES (",
            );
            sql.bind(scope.org()?)
                .push_bind(", ", change.provider.as_str())
                .push_bind(", ", change.model.as_ref().map_or("", ModelName::as_str))
                .push_bind(", ", Param::OptText(change.endpoint.clone()))
                .push_bind(", ", Param::OptText(sealed))
                .push_bind(", ", hint)
                .push_bind(", ", change.private_only)
                .push_bind(", ", Time(now))
                .push_bind(", ", OptId(actor_id))
                .push(
                    ") ON CONFLICT (org_id) DO UPDATE SET provider = excluded.provider, \
                     model = excluded.model, endpoint = excluded.endpoint, \
                     api_key_sealed = excluded.api_key_sealed, key_hint = excluded.key_hint, \
                     private_only = excluded.private_only, updated_at = excluded.updated_at, \
                     updated_by = excluded.updated_by, paused_until = NULL, pause_reason = NULL, \
                     resolved_at = NULL, ",
                )
                .push(ENDPOINT_CHANGED_DEACTIVATES)
                .push(" RETURNING ")
                .push(COLUMNS);
            let stored: OrgEmbeddings = scope
                .first(sql)
                .await?
                .ok_or_else(|| StoreError::not_found("organization"))?;
            let mut revive = scope.sql(
                "UPDATE embedding_jobs SET dead_at = NULL, attempts = 0, failure = NULL, \
                 due_at = NULL WHERE org_id = ",
            );
            revive.bind(scope.org()?).push(" AND dead_at IS NOT NULL");
            scope.execute(revive).await?;
            let org_id = scope.org_id().unwrap_or_default();
            let entry = AuditEntry::new("", actor_id, AuditAction::OrgEmbeddingsUpdated, &org_id)
                .with_detail(&changed.join(","));
            audit::record_entry(scope, &entry).await?;
            Ok(stored)
        })
        .await
    }

    /// Makes `active` the model of the handle's organization's vectors, as the server
    /// resolved it of its settings, its plan and its own lanes; `None` for none. A
    /// change leaves the former model's vectors to the job to delete, and, to a model,
    /// the text to be queued again from the start. The first resolution of an
    /// organization is stored whatever it is, so that it is not one of those never
    /// resolved (`Store::embedding_orgs_to_resolve`) any more. Whether it changed
    /// anything.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] if the handle names none, and
    /// [`StoreError::Database`] if a statement fails.
    pub async fn activate_embeddings(&self, active: Option<&ModelId>) -> Result<bool, StoreError> {
        self.transaction(async |scope| {
            let before = read(scope).await?;
            if before.is_some_and(|stored| stored.active.as_ref() == active) {
                return Ok(false);
            }
            let now = scope.now_millis();
            let (provider, model, dimensions) = match active {
                Some(model) => (
                    Some(model.provider.as_str().to_owned()),
                    Some(model.model.as_str().to_owned()),
                    Some(i64::from(model.dimensions())),
                ),
                None => (None, None, None),
            };
            let stage = active.map(|_| "blocks".to_owned());
            let mut sql = scope.sql(
                "INSERT INTO org_embeddings (org_id, active_provider, active_model, \
                 active_dimensions, activated_at, purge_pending, backfill_stage, updated_at) \
                 VALUES (",
            );
            sql.bind(scope.org()?)
                .push_bind(", ", Param::OptText(provider))
                .push_bind(", ", Param::OptText(model))
                .push_bind(", ", Param::OptInt(dimensions))
                .push_bind(", ", Time(now))
                .push(", true")
                .push_bind(", ", Param::OptText(stage))
                .push_bind(", ", Time(now))
                .push(
                    ") ON CONFLICT (org_id) DO UPDATE SET \
                     active_provider = excluded.active_provider, \
                     active_model = excluded.active_model, \
                     active_dimensions = excluded.active_dimensions, \
                     activated_at = excluded.activated_at, purge_pending = true, \
                     backfill_stage = excluded.backfill_stage, backfill_after = NULL, \
                     backfill_page = NULL",
                );
            scope.execute(sql).await?;
            Ok(true)
        })
        .await
    }
}

/// What a change of the settings that changes the endpoint does to the row stored
/// besides: no model active, everything to purge, no backfill (an `ON CONFLICT` set).
const ENDPOINT_CHANGED_DEACTIVATES: &str = "\
    active_provider = CASE WHEN org_embeddings.endpoint IS DISTINCT FROM excluded.endpoint \
        THEN NULL ELSE org_embeddings.active_provider END, \
    active_model = CASE WHEN org_embeddings.endpoint IS DISTINCT FROM excluded.endpoint \
        THEN NULL ELSE org_embeddings.active_model END, \
    active_dimensions = CASE WHEN org_embeddings.endpoint IS DISTINCT FROM excluded.endpoint \
        THEN NULL ELSE org_embeddings.active_dimensions END, \
    purge_pending = org_embeddings.purge_pending \
        OR org_embeddings.endpoint IS DISTINCT FROM excluded.endpoint, \
    backfill_stage = CASE WHEN org_embeddings.endpoint IS DISTINCT FROM excluded.endpoint \
        THEN NULL ELSE org_embeddings.backfill_stage END, \
    backfill_after = CASE WHEN org_embeddings.endpoint IS DISTINCT FROM excluded.endpoint \
        THEN NULL ELSE org_embeddings.backfill_after END, \
    backfill_page = CASE WHEN org_embeddings.endpoint IS DISTINCT FROM excluded.endpoint \
        THEN NULL ELSE org_embeddings.backfill_page END";

/// The settings of the transaction's organization, if they were ever stored.
async fn read(scope: &mut Scope<'_>) -> Result<Option<OrgEmbeddings>, StoreError> {
    let mut sql = scope.sql(["SELECT ", COLUMNS, " FROM org_embeddings WHERE org_id = "]);
    sql.bind(scope.org()?);
    scope.first(sql).await
}

/// The sealed key and its hint `change` leaves stored: the one it sets, the one stored
/// if it keeps it and neither the provider nor the endpoint changes, and none otherwise.
fn kept_key(before: &OrgEmbeddings, change: &OrgEmbeddingsChange) -> (Option<String>, String) {
    match &change.api_key {
        ApiKeyChange::Set { sealed, hint } => (Some(sealed.clone()), hint.clone()),
        ApiKeyChange::Keep
            if before.provider == change.provider && before.endpoint == change.endpoint =>
        {
            (before.sealed_api_key.clone(), before.key_hint.clone())
        }
        ApiKeyChange::Keep | ApiKeyChange::Clear => (None, String::new()),
    }
}

/// The names of what `change` changes of `before`, in a fixed order, as the audit log
/// records them: `provider`, `model`, `endpoint`, `private_only`, and `key_set` or
/// `key_cleared` (`kept` is the sealed key left after it, if one is).
fn changed_names(
    before: &OrgEmbeddings,
    change: &OrgEmbeddingsChange,
    kept: Option<&str>,
) -> Vec<&'static str> {
    let mut changed = Vec::new();
    if before.provider != change.provider {
        changed.push("provider");
    }
    if before.model != change.model {
        changed.push("model");
    }
    if before.endpoint != change.endpoint {
        changed.push("endpoint");
    }
    if before.private_only != change.private_only {
        changed.push("private_only");
    }
    if matches!(change.api_key, ApiKeyChange::Set { .. }) {
        changed.push("key_set");
    } else if before.sealed_api_key.is_some() && kept.is_none() {
        changed.push("key_cleared");
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(
        provider: Provider,
        endpoint: Option<&str>,
        api_key: ApiKeyChange,
    ) -> OrgEmbeddingsChange {
        OrgEmbeddingsChange {
            provider,
            model: None,
            endpoint: endpoint.map(str::to_owned),
            api_key,
            private_only: false,
        }
    }

    #[test]
    fn a_key_is_kept_only_for_the_provider_and_the_endpoint_it_was_given_for() {
        let before = OrgEmbeddings {
            provider: Provider::Custom,
            endpoint: Some("https://embed.example.com".to_owned()),
            sealed_api_key: Some("v1.sealed".to_owned()),
            key_hint: "…wxyz".to_owned(),
            ..OrgEmbeddings::default()
        };
        let keep = change(
            Provider::Custom,
            Some("https://embed.example.com"),
            ApiKeyChange::Keep,
        );
        assert_eq!(kept_key(&before, &keep).0.as_deref(), Some("v1.sealed"));
        assert_eq!(changed_names(&before, &keep, Some("v1.sealed")), [""; 0]);
        let moved = change(
            Provider::Custom,
            Some("https://elsewhere.example.com"),
            ApiKeyChange::Keep,
        );
        assert_eq!(kept_key(&before, &moved), (None, String::new()));
        assert_eq!(
            changed_names(&before, &moved, None),
            ["endpoint", "key_cleared"]
        );
        let other = change(Provider::OpenAi, None, ApiKeyChange::Keep);
        assert_eq!(kept_key(&before, &other).0, None);
        assert_eq!(
            changed_names(&before, &other, None),
            ["provider", "endpoint", "key_cleared"]
        );
        let shown = format!("{before:?}");
        assert!(!shown.contains("v1.") && !shown.contains("wxyz"), "{shown}");
    }
}
