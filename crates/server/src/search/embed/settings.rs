//! The embeddings of an organization, for its administrators: what they chose, where its
//! text goes now and why, and how far its vectors have come; a change of them, refused
//! where its plan does not let it or its endpoint is no address the server may reach; and
//! a try of where its text goes now.
//!
//! A key is never answered, logged or said in an error: whether one is stored, and the
//! last characters it is shown by. It is sealed with the server's key in a context of
//! its own ([`key_context`]), and one stored is kept only for the provider and endpoint
//! it was given for (`Store::put_org_embeddings`). The platform's service is any
//! organization's to choose (where its plan has no lane of it, its text goes nowhere);
//! a provider that takes the organization's key asks `can_use_byok_embeddings`, and an
//! endpoint of its own or the refusal of the platform's service asks
//! `can_enforce_private_embeddings` too. A space of a person sends nothing out, and keeps
//! no settings of it.

use fvoci_model::search::embedding::{
    EmbeddingsProgress, EmbeddingsServing, ModelName, OrgEmbeddingsChange, OrgEmbeddingsTestResult,
    OrgEmbeddingsView, Provider,
};
use fvoci_model::{Capability, Entitlements};
use fvoci_store::ApiKeyChange;
use fvoci_store::embeddings::{
    EmbeddingOrg, OrgEmbeddingsChange as StoredChange, PROGRESS_COUNT_CAP,
};

use super::route::{Route, TenantEndpoint, key_context, model_of};
use crate::app::App;
use crate::config::search::EmbedKey;
use crate::error::{AppError, OrMissing as _, Reason};

/// What a try of the embeddings asks the vector of: no member's text.
const TRIED_ON: &str = "fvoci";

/// The providers `entitlements` let an organization choose, as the module says.
fn providers_of(entitlements: &Entitlements) -> Vec<Provider> {
    let mut providers = vec![Provider::Hosted];
    if entitlements.can_use_byok_embeddings {
        providers.extend([Provider::OpenAi, Provider::Gemini, Provider::Voyage]);
        if entitlements.can_enforce_private_embeddings {
            providers.push(Provider::Custom);
        }
    }
    providers
}

/// Where `route` sends the text, and why nowhere, where it does not.
fn serving_of(route: &Route) -> (EmbeddingsServing, Option<String>) {
    match route {
        Route::Platform { .. } => (EmbeddingsServing::Platform, None),
        Route::Tenant { .. } => (EmbeddingsServing::Own, None),
        Route::Lexical(why) => (EmbeddingsServing::None, Some(why.as_str().to_owned())),
    }
}

impl App {
    /// The embeddings of this handle's organization, as its administrators see them.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the settings, the plan or the progress cannot be read.
    pub async fn org_embeddings_view(&self) -> Result<OrgEmbeddingsView, AppError> {
        let org = self.store().embedding_org().await?;
        let entitlements = self.entitlements().await?;
        let (serving, why_none) = serving_of(&self.embedding_route(&org).await?);
        let settings = org.settings;
        let now = self.store().now_millis();
        let paused_until = settings.paused_until.filter(|&until| until > now);
        let pause_reason = paused_until.and(settings.pause_reason);
        let progress = self
            .store()
            .embedding_progress(settings.active.as_ref())
            .await?;
        Ok(OrgEmbeddingsView {
            provider: settings.provider,
            model: settings
                .model
                .as_ref()
                .map_or_else(String::new, |model| model.as_str().to_owned()),
            endpoint: settings.endpoint,
            has_api_key: settings.sealed_api_key.is_some(),
            key_hint: settings.key_hint,
            private_only: settings.private_only,
            providers: providers_of(&entitlements),
            can_enforce_private: entitlements.can_enforce_private_embeddings,
            serving,
            why_none,
            active_model: settings.active.as_ref().map(ToString::to_string),
            progress: EmbeddingsProgress {
                embedded_chunks: progress.embedded_chunks,
                owed: progress.owed,
                failed: progress.failed,
                backfilling: progress.backfilling,
                cap: PROGRESS_COUNT_CAP,
            },
            paused_until,
            pause_reason,
            updated_at: settings.updated_at,
        })
    }

    /// Stores `change` as the embeddings of this handle's organization, as its
    /// administrator `actor_id` makes it; the job resolves where its text goes at its
    /// next run.
    ///
    /// # Errors
    ///
    /// Returns 403 for a space of a person, and `plan_limit` for what its plan does not
    /// let it choose; 400 for a model, an endpoint or a key that is not what it must be
    /// (never saying the key); 409 (`secret_key_required`) for a key the server has no
    /// key to seal with; 404 if `actor_id` administers it no more; or the store's error.
    pub async fn put_org_embeddings(
        &self,
        actor_id: &str,
        change: &OrgEmbeddingsChange,
    ) -> Result<OrgEmbeddingsView, AppError> {
        let org = self.store().embedding_org().await?;
        let stored = self.embeddings_change(&org, &self.entitlements().await?, change)?;
        self.store()
            .put_org_embeddings(&stored, actor_id)
            .await
            .or_missing("organization")?;
        self.search().embedder().reset_org(&org.org_id);
        self.org_embeddings_view().await
    }

    /// `change` as the store keeps it, its key sealed, or why it is refused.
    fn embeddings_change(
        &self,
        org: &EmbeddingOrg,
        entitlements: &Entitlements,
        change: &OrgEmbeddingsChange,
    ) -> Result<StoredChange, AppError> {
        if !org.shared {
            return Err(AppError::forbidden(
                "a space of a person sends nothing out: its search is by its words alone",
            ));
        }
        let provider = change.provider;
        if provider != Provider::Hosted && !entitlements.can_use_byok_embeddings {
            return Err(AppError::plan_limit(Capability::CanUseByokEmbeddings));
        }
        if (provider == Provider::Custom || change.private_only)
            && !entitlements.can_enforce_private_embeddings
        {
            return Err(AppError::plan_limit(
                Capability::CanEnforcePrivateEmbeddings,
            ));
        }
        let model = chosen_model(provider, change.model.as_deref())?;
        let endpoint = match (
            provider,
            change
                .endpoint
                .as_deref()
                .map(str::trim)
                .filter(|raw| !raw.is_empty()),
        ) {
            (Provider::Custom, Some(raw)) => {
                let model = model_of(provider, model.as_ref(), self.search().embedder().service());
                let checked = TenantEndpoint::of(provider, &model, Some(raw)).map_err(|_| {
                    AppError::bad_request(
                        "`endpoint` must be an https address of a public host (a name with a \
                         dot, or a public address), without credentials, a query or a fragment",
                    )
                })?;
                Some(checked.url().as_str().to_owned())
            }
            (Provider::Custom, None) => {
                return Err(AppError::bad_request("`custom` asks for an `endpoint`"));
            }
            (_, Some(_)) => {
                return Err(AppError::bad_request("an `endpoint` is for `custom` alone"));
            }
            (_, None) => None,
        };
        Ok(StoredChange {
            provider,
            model,
            endpoint,
            api_key: self.key_change(&org.org_id, change)?,
            private_only: change.private_only,
        })
    }

    /// What becomes of the organization's key in `change`: a key given, sealed for
    /// `org_id`; never said in an error.
    fn key_change(
        &self,
        org_id: &str,
        change: &OrgEmbeddingsChange,
    ) -> Result<ApiKeyChange, AppError> {
        let plain = match (&change.api_key, change.clear_api_key) {
            (Some(_), true) => {
                return Err(AppError::bad_request(
                    "give `apiKey` or `clearApiKey`, not both",
                ));
            }
            (Some(plain), false) => plain,
            (None, true) => return Ok(ApiKeyChange::Clear),
            (None, false) => return Ok(ApiKeyChange::Keep),
        };
        if change.provider == Provider::Hosted {
            return Err(AppError::bad_request(
                "the platform's service takes no key of the organization's",
            ));
        }
        let key = EmbedKey::new(plain).ok_or_else(|| {
            AppError::bad_request("`apiKey` must be 1 to 512 printable characters without spaces")
        })?;
        let Some(secret) = &self.config().secret_key else {
            return Err(
                AppError::conflict("the server has no secret_key to seal the key with")
                    .with_reason(Reason::SecretKeyRequired),
            );
        };
        Ok(ApiKeyChange::Set {
            sealed: secret.seal(key.expose(), &key_context(org_id)),
            hint: key.hint(),
        })
    }

    /// Tries where this handle's organization's text goes now, for its administrator
    /// `user_id`: the vector of a text of no member's, asked as a search asks it (the
    /// query lane's calls at once, its second, its breaker, which a failure counts on as
    /// a search's does), and said in a word.
    ///
    /// # Errors
    ///
    /// Returns 429 past `user_id`'s allowance of searches, or the store's error if the
    /// settings or the plan cannot be read.
    pub async fn test_org_embeddings(
        &self,
        user_id: &str,
    ) -> Result<OrgEmbeddingsTestResult, AppError> {
        let by = self
            .search()
            .admit(user_id)
            .map_err(AppError::rate_limited)?;
        let org = self.store().embedding_org().await?;
        let route = self.embedding_route(&org).await?;
        if let Route::Lexical(why) = route {
            return Ok(OrgEmbeddingsTestResult {
                outcome: why.as_str().to_owned(),
                model: None,
            });
        }
        let model = route.model().map(ToString::to_string);
        let embedder = self.search().embedder();
        let outcome = match embedder
            .embed_query(&org.org_id, &route, TRIED_ON, by)
            .await
        {
            Ok(_) => "ok",
            Err(fallback) => fallback.used().as_str(),
        };
        Ok(OrgEmbeddingsTestResult {
            outcome: outcome.to_owned(),
            model,
        })
    }
}

/// The model `provider` is to be asked for, as `given`; `None` for its default.
///
/// # Errors
///
/// Returns 400 for a model of the platform's service, which has its own, and for a name
/// that is no model's.
fn chosen_model(provider: Provider, given: Option<&str>) -> Result<Option<ModelName>, AppError> {
    let Some(name) = given.map(str::trim).filter(|name| !name.is_empty()) else {
        return Ok(None);
    };
    if provider == Provider::Hosted {
        return Err(AppError::bad_request(
            "the platform's service has a model of its own: leave `model` out",
        ));
    }
    name.parse()
        .map(Some)
        .map_err(|_| AppError::bad_request("`model` is no model's name"))
}
