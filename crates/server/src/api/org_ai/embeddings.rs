//! The embeddings of an organization, for its administrators: who makes them, where its
//! text goes now, how far its vectors have come, and a try of it. A key is never
//! answered: whether the organization has one, and the last characters it is shown by.

use axum::body::Bytes;
use fvoci_model::search::embedding::{
    OrgEmbeddingsChange, OrgEmbeddingsTestResult, OrgEmbeddingsView,
};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::decode_keyed;
use crate::api::contract::params::OrgId;
use crate::api::contract::tag;
use crate::api::org::OrgAdmin;
use crate::api::{ApiResult, json_response};
use crate::app::App;

pub(super) fn routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .routes(routes!(
            handle_get_org_embeddings,
            handle_put_org_embeddings
        ))
        .routes(routes!(handle_test_org_embeddings))
}

/// The embeddings of an organization
///
/// Who makes the vectors of its text, as its administrators chose (`provider`, `model`,
/// `endpoint`, `privateOnly`), the choices its plan gives (`providers`,
/// `canEnforcePrivate`), where its text goes now (`serving`, and `whyNone` where it goes
/// nowhere), the model of its vectors now (`activeModel`) and how far they have come
/// (`progress`). Whether a key of its own is stored is `hasApiKey`, shown by `keyHint`;
/// the key is never answered. A space of a person sends nothing out (`personal_space`).
#[utoipa::path(
    get,
    path = "/org/{orgId}/embeddings",
    operation_id = "getOrgEmbeddings",
    tag = tag::AI,
    params(OrgId),
    responses((status = 200, description = "The embeddings.", body = OrgEmbeddingsView)),
)]
async fn handle_get_org_embeddings(org: OrgAdmin) -> ApiResult {
    Ok(json_response(&org.app.org_embeddings_view().await?))
}

/// Set the embeddings of an organization
///
/// The whole of them: what is not changed is given as it is, but the key. `hosted` is
/// the platform's service, with its own model and no key of the organization's;
/// `openai`, `gemini` and `voyage` take a key of its own, where its plan lets it bring
/// one (403 `plan_limit`, `can_use_byok_embeddings`); `custom` is an HTTPS endpoint of
/// its own (a host with a dot or a public address, no credentials, query or fragment),
/// and `privateOnly` refuses the platform's service, where its plan lets it keep its
/// text private (`can_enforce_private_embeddings`). `apiKey` stores a key, sealed with
/// the server's key (409 `secret_key_required` without one); left out, a stored key
/// stays for the same provider and endpoint, and goes with a change of either;
/// `clearApiKey` removes it. The job resolves where the text goes at its next run; a
/// change of endpoint takes the vectors of before away. What changed is written to the
/// organization's audit log (`org_embeddings_updated`), by name, never the key.
#[utoipa::path(
    put,
    path = "/org/{orgId}/embeddings",
    operation_id = "putOrgEmbeddings",
    tag = tag::AI,
    params(OrgId),
    request_body = OrgEmbeddingsChange,
    responses((status = 200, description = "The embeddings as stored.", body = OrgEmbeddingsView)),
)]
async fn handle_put_org_embeddings(org: OrgAdmin, body: Bytes) -> ApiResult {
    let change: OrgEmbeddingsChange = decode_keyed(&body)?;
    org.app.require_org_passkey_step_up(&org.session).await?;
    let view = org
        .app
        .put_org_embeddings(&org.session.user_id, &change)
        .await?;
    tracing::debug!(user_id = %org.session.user_id, ?change, "the embeddings were set");
    Ok(json_response(&view))
}

/// Try the embeddings of an organization
///
/// Asks where its text goes now for the vector of a text of no member's, as a search
/// asks it: within a second, the calls of searches at once, and the provider left alone
/// a while after it failed again and again, which a failed try counts towards. `outcome`
/// is `ok` for a vector as it must be, or why not in a word: `whyNone`'s where the text
/// goes nowhere, the search's `vectors` where it failed. A try is one of the
/// administrator's searches (429, `Retry-After`).
#[utoipa::path(
    post,
    path = "/org/{orgId}/embeddings/test",
    operation_id = "testOrgEmbeddings",
    tag = tag::AI,
    params(OrgId),
    responses((status = 200, description = "How the try went.", body = OrgEmbeddingsTestResult)),
)]
async fn handle_test_org_embeddings(org: OrgAdmin) -> ApiResult {
    let result = org.app.test_org_embeddings(&org.session.user_id).await?;
    Ok(json_response(&result))
}
