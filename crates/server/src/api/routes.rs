//! Assembly of the `/api/v1` route groups for the HTTP router and the OpenAPI contract.

use axum::Router;
use utoipa_axum::router::OpenApiRouter;

use super::{
    account_deletion, ai, api_tokens, archive, attachments, auth, automations, board_forms,
    board_ops, board_snapshot, board_spreadsheet, calendar_feed, card_activity, card_comments,
    card_markdown, cards, categories, config, container_teams, containers, content_search,
    course_events, course_schedules, courses, dav, dav_tokens, diaries, diary_versions, edu,
    email_change, email_verification, favorites, file_leases, file_versions, files, fsrs, graph,
    invitation_mail, invitations, library_sync, lists, mail_events, mcp, members, notifications,
    oidc, onboarding, operator, operator_mail, org, org_admin, org_ai, org_geo, org_oidc_domains,
    org_webhooks, organizations, overview, page_comments, page_versions, password_reset, plans,
    public_links, reactions, reader, references, search, shared, subscriptions, system, teams,
    templates, time_entries, today, trash, trip_geo, trip_tabs, trips, unit_comments,
    unit_progress, unit_reviews, unit_versions, uploads, users, views, wiki_seals, wikis,
    workspace, workspace_members, zotero_downloads,
};
use crate::app::App;

/// The routes under `/api/v1`, grouped by their request body limit and credential model.
pub(super) struct Routes {
    /// The routes that take JSON from a session.
    pub(super) json: OpenApiRouter<App>,
    /// The routes anyone can send a body to: they come before there is a session.
    pub(super) unauthenticated: OpenApiRouter<App>,
    /// The routes that take files.
    pub(super) uploads: OpenApiRouter<App>,
    /// The routes of a shared board, read with its read token: they look at no session.
    pub(super) shared: OpenApiRouter<App>,
    /// The routes the mail providers' events come to: signed, with no session.
    pub(super) mail_events: OpenApiRouter<App>,
    /// Zotero incremental sync routes authenticated solely by `library_sync` device tokens.
    pub(super) library_sync: OpenApiRouter<App>,
}

/// Every route under `/api/v1`. Both the HTTP router and the OpenAPI contract read from this.
pub(super) fn routes() -> Routes {
    let json = core_session_routes().merge(domain_session_routes());
    let uploads = OpenApiRouter::new()
        .merge(files::upload_routes())
        .merge(uploads::routes())
        .merge(wikis::upload_routes())
        .merge(board_spreadsheet::upload_routes())
        .merge(trips::upload_routes());
    Routes {
        json,
        unauthenticated: unauthenticated_routes(),
        uploads,
        shared: shared::routes()
            .merge(calendar_feed::feed_routes())
            .merge(board_forms::public_routes()),
        mail_events: mail_events::routes(),
        library_sync: library_sync::device_routes(),
    }
}

/// All `/api/v1` routes combined for OpenAPI generation.
pub(crate) fn contract_routes() -> OpenApiRouter<App> {
    let r = routes();
    OpenApiRouter::new()
        .merge(r.json)
        .merge(r.unauthenticated)
        .merge(r.uploads)
        .merge(r.shared)
        .merge(r.mail_events)
        .merge(r.library_sync)
}

/// Top-level non-`/api/v1` routers mounted beside the API: `/dav` and `/downloads/zotero`.
pub(crate) fn non_api_routes() -> Router<App> {
    Router::new()
        .nest(dav::PREFIX, dav::router())
        .nest(zotero_downloads::PREFIX, zotero_downloads::router())
}

fn core_session_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .merge(account_deletion::routes())
        .merge(operator::routes())
        .merge(operator_mail::routes())
        .merge(plans::routes())
        .merge(api_tokens::routes())
        .merge(dav_tokens::routes())
        .merge(library_sync::workspace_routes())
        .merge(calendar_feed::routes())
        .merge(archive::routes())
        .merge(auth::routes())
        .merge(containers::routes())
        .merge(board_ops::routes())
        .merge(views::routes())
        .merge(board_snapshot::routes())
        .merge(attachments::routes())
        .merge(card_activity::routes())
        .merge(card_comments::routes())
        .merge(card_markdown::routes())
        .merge(lists::routes())
        .merge(mcp::routes())
        .merge(cards::routes())
        .merge(today::routes())
        .merge(trash::routes())
        .merge(categories::routes())
        .merge(favorites::routes())
        .merge(config::routes())
        .merge(files::routes())
        .merge(file_versions::routes())
        .merge(file_leases::routes())
        .merge(invitations::routes())
        .merge(invitation_mail::routes())
        .merge(members::routes())
        .merge(notifications::routes())
        .merge(workspace_members::routes())
        .merge(teams::routes())
        .merge(container_teams::routes())
        .merge(onboarding::routes())
}

fn domain_session_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .merge(wikis::routes())
        .merge(page_comments::routes())
        .merge(page_versions::routes())
        .merge(wiki_seals::routes())
        .merge(diaries::routes())
        .merge(diary_versions::routes())
        .merge(courses::routes())
        .merge(course_events::routes())
        .merge(course_schedules::routes())
        .merge(unit_comments::routes())
        .merge(unit_progress::routes())
        .merge(unit_reviews::routes())
        .merge(fsrs::routes())
        .merge(reader::routes())
        .merge(unit_versions::routes())
        .merge(org::routes())
        .merge(org_admin::routes())
        .merge(org_ai::routes())
        .merge(org_geo::routes())
        .merge(org_oidc_domains::routes())
        .merge(org_webhooks::routes())
        .merge(ai::routes())
        .merge(trips::routes())
        .merge(trip_tabs::routes())
        .merge(trip_geo::routes())
        .merge(organizations::routes())
        .merge(overview::routes())
        .merge(references::routes())
        .merge(graph::routes())
        .merge(search::routes())
        .merge(content_search::routes())
        .merge(public_links::routes())
        .merge(board_forms::routes())
        .merge(automations::routes())
        .merge(reactions::routes())
        .merge(subscriptions::routes())
        .merge(templates::routes())
        .merge(time_entries::routes())
        .merge(users::routes())
        .merge(workspace::routes())
}

fn unauthenticated_routes() -> OpenApiRouter<App> {
    OpenApiRouter::new()
        .merge(auth::unauthenticated_routes())
        .merge(password_reset::routes())
        .merge(email_verification::routes())
        .merge(email_change::routes())
        .merge(edu::unauthenticated_routes())
        .merge(invitations::unauthenticated_routes())
        .merge(oidc::unauthenticated_routes())
        .merge(system::routes())
}
