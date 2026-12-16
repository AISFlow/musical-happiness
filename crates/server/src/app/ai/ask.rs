//! Workspace-wide cited AI Q&A (`App::ai_ask_workspace`).
//!
//! All visibility, workspace, organization, and non-diary exclusions are enforced both on
//! explicit `scopeContainerIds` and inside PostgreSQL before any snippet enters prompt
//! assembly. Every ask is counted before its sources are read: against the user's
//! allowance of searches, and as a request to the assistant (its hourly limits), even
//! when nothing matches and nothing is sent. The sources are then read as a search of
//! the database is: one of the searches that may run at once (and of the fewer the
//! assistant may hold of them), within the time of a search, or a 503
//! (`search_unavailable`), and then its turn is given back: a reading cut off costs
//! what a search costs. When nothing readable matches, the answer is empty and no
//! citation is given, and the provider is not asked. The answer is written within the
//! deadline of a question (`AiService::ask_deadline`); what was written by then is the
//! answer, marked truncated. A question its client gives up (Stop, a dialog or tab closed)
//! is given up here too: its reading is waited for no more (it ends by its own deadline),
//! and the provider is not asked, or its request is closed. Its turn stays spent, as every
//! ask's does: a client that asks and goes away does not read the sources past its limit.

use std::collections::HashSet;

use fvoci_model::ai::{
    AI_WORKSPACE_EXCERPT_MAX_CHARS, AI_WORKSPACE_MAX_SNIPPETS, AI_WORKSPACE_SNIPPET_MAX_CHARS,
    WorkspaceAiAskRequest, WorkspaceAiAskResult, WorkspaceAiCitation,
};
use fvoci_model::{ContainerKinds, OrgKind};
use fvoci_store::org_ai::{WorkspaceAiQuery, WorkspaceAiSnippet};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::terms::{build_citation_excerpt, build_prompt_snippet, extract_query_terms};
use super::{App, READ_DENIED};
use crate::ai::{WORKSPACE_ANSWER_MAX_TOKENS, WorkspaceAsk, WorkspaceSource};
use crate::error::{AppError, Reason};
use crate::permissions::ContainerPermission;
use crate::search;

/// Container kinds eligible for workspace-wide AI Q&A (excludes `Diary` and `Trip`).
const QA_CONTAINER_KINDS: ContainerKinds = ContainerKinds::BOARDS
    .union(ContainerKinds::WIKIS)
    .union(ContainerKinds::COURSES);

impl App {
    /// Answers a natural-language question across readable non-diary containers in
    /// `workspace_id`, returning grounded Markdown with numbered inline citations; an
    /// empty answer without citations when nothing readable matches.
    ///
    /// # Errors
    ///
    /// Returns 400 for invalid request members, 429 (`rate_limited`) for a user who
    /// searches too often, 403 (`ai_disabled`) when AI is disabled or in a personal space,
    /// 503 (`ai_not_configured` / `ai_key_unreadable`), 404 for scoped containers that do
    /// not exist or are hidden/diary/trip/template, 429 (`ai_rate_limited`), 503
    /// (`search_unavailable`, its turn given back) when the sources are not read in
    /// time, 409 (`ai_refused`), 503 (`ai_unavailable`, also when nothing of the answer
    /// was written by the deadline), or 409 when `given_up` is cancelled first.
    pub async fn ai_ask_workspace(
        &self,
        user_id: &str,
        workspace_id: &str,
        kind: OrgKind,
        request: &WorkspaceAiAskRequest,
        given_up: &CancellationToken,
    ) -> Result<WorkspaceAiAskResult, AppError> {
        let by = Instant::now() + self.inner.assistant.service().ask_deadline;
        request.validate()?;
        self.search().count(user_id)?;
        let resolved = self
            .resolve_ai(user_id, kind, request.conversation_id.as_deref())
            .await?;
        let scoped_ids = self
            .verify_qa_scope(user_id, &request.scope_container_ids)
            .await?;
        let org_id = self.handle_org_id()?;
        let turn = self.take_ai_turn(user_id, &org_id)?;

        let terms = extract_query_terms(&request.question);
        let reading = self.retrieve_qa_snippets(WorkspaceAiQuery {
            workspace_id: workspace_id.to_owned(),
            user_id: user_id.to_owned(),
            scope_container_ids: scoped_ids,
            include_kinds: request.resolved_kinds(),
            terms: terms.clone(),
            limit: AI_WORKSPACE_MAX_SNIPPETS,
        });
        let read = tokio::select! {
            biased;
            () = given_up.cancelled() => Err(ask_given_up()),
            read = reading => read,
        };
        if let Err(error) = &read
            && error.reason() == Some(Reason::SearchUnavailable)
        {
            self.give_back_ai_turn(user_id, &org_id, turn);
        }
        let snippets = read?;

        if snippets.is_empty() {
            return Ok(WorkspaceAiAskResult {
                answer_markdown: String::new(),
                citations: Vec::new(),
                model: resolved.model,
                provider: resolved.provider.as_str().to_owned(),
                usage: None,
                truncated: false,
            });
        }

        let (prompt_snippets, mut citations) = prepare_citations(&snippets, &terms);
        let sources: Vec<WorkspaceSource<'_>> = snippets
            .iter()
            .zip(prompt_snippets.iter())
            .zip(citations.iter())
            .map(|((snippet, text), citation)| WorkspaceSource {
                index: citation.index,
                kind: snippet.container_kind,
                container_title: &snippet.container_title,
                title: &snippet.title,
                snippet: text,
            })
            .collect();
        let (prompt, sent) = WorkspaceAsk {
            question: request.question.trim(),
            sources: &sources,
            language: request.language.as_deref(),
        }
        .prompt();
        // A source the context had no room for was not seen: it is not cited.
        citations.truncate(sent);

        let answering =
            self.complete_prompt_by(&resolved, &prompt, WORKSPACE_ANSWER_MAX_TOKENS, by);
        let completed = tokio::select! {
            biased;
            () = given_up.cancelled() => return Err(ask_given_up()),
            completed = answering => completed?,
        };
        tracing::debug!(
            user_id,
            workspace_id,
            citation_count = citations.len(),
            "AiAskWorkspace"
        );
        Ok(WorkspaceAiAskResult {
            answer_markdown: completed.result,
            citations,
            model: completed.model,
            provider: resolved.provider.as_str().to_owned(),
            usage: completed.usage,
            truncated: completed.truncated,
        })
    }

    /// The snippets `query` finds, read as a search of the database is: once one of the
    /// searches that may run at once is free (of the fewer the assistant may hold),
    /// within the time of a search, in a task of its own that holds that turn until its
    /// statement ends (the request may be given up sooner; the statement is stopped by
    /// the time all the same).
    ///
    /// # Errors
    ///
    /// Returns 503 (`search_unavailable`) when no turn is free, no connection is given,
    /// or the statement does not end in time, and the store's error otherwise.
    async fn retrieve_qa_snippets(
        &self,
        query: WorkspaceAiQuery,
    ) -> Result<Vec<WorkspaceAiSnippet>, AppError> {
        let by = self.search().deadline();
        let Some(turn) = self.search().assistant_turn(by).await else {
            tracing::warn!("the workspace assistant's sources waited for a turn too long");
            return Err(search::unavailable());
        };
        let store = self.store().clone();
        let reading = crate::scheduler::spawn_inheriting_scope(async move {
            let _turn = turn;
            store
                .retrieve_workspace_ai_snippets(&query, by.into_std())
                .await
        });
        let Ok(read) = tokio::time::timeout_at(by, reading).await else {
            tracing::warn!("the workspace assistant's sources were not read in time");
            return Err(search::unavailable());
        };
        match read
            .map_err(|error| AppError::internal(format_args!("the reading failed: {error}")))?
        {
            Ok(Some(snippets)) => Ok(snippets),
            Ok(None) => {
                tracing::warn!("the workspace assistant's sources were not read in time");
                Err(search::unavailable())
            }
            Err(error) if error.is_pool_timeout() => Err(search::unavailable()),
            Err(error) => Err(AppError::from(error)),
        }
    }

    /// Verifies that every explicit container ID in `scope_container_ids` names a live,
    /// non-template board, wiki, or course the caller may read (`ContainerPermission::View`).
    /// Diaries, trips, hidden private containers, and foreign IDs all return uniform 404.
    async fn verify_qa_scope(
        &self,
        user_id: &str,
        scope_container_ids: &[String],
    ) -> Result<Vec<String>, AppError> {
        if scope_container_ids.is_empty() {
            return Ok(Vec::new());
        }
        let qa_app = self.clone().reaching(QA_CONTAINER_KINDS);
        let mut seen = HashSet::with_capacity(scope_container_ids.len());
        let mut verified = Vec::with_capacity(scope_container_ids.len());
        for container_id in scope_container_ids {
            if !seen.insert(container_id.as_str()) {
                continue;
            }
            let on = qa_app.reach(user_id, container_id).await?;
            let container =
                on.require_through(ContainerPermission::View, READ_DENIED, "container")?;
            if container.is_template || container.is_builtin {
                return Err(AppError::not_found("container"));
            }
            verified.push(container_id.clone());
        }
        Ok(verified)
    }
}

/// The answer to a question its client gave up: no one reads it.
fn ask_given_up() -> AppError {
    AppError::conflict("the question was given up by its client")
}

fn prepare_citations(
    snippets: &[WorkspaceAiSnippet],
    terms: &[String],
) -> (Vec<String>, Vec<WorkspaceAiCitation>) {
    let mut prompt_snippets = Vec::with_capacity(snippets.len());
    let mut citations = Vec::with_capacity(snippets.len());
    for (offset, snippet) in snippets.iter().enumerate() {
        let index = u32::try_from(offset + 1).unwrap_or(u32::MAX);
        let bounded =
            build_prompt_snippet(&snippet.body_text, terms, AI_WORKSPACE_SNIPPET_MAX_CHARS);
        let excerpt = build_citation_excerpt(
            &snippet.body_text,
            &snippet.title,
            terms,
            AI_WORKSPACE_EXCERPT_MAX_CHARS,
        );
        prompt_snippets.push(bounded);
        citations.push(WorkspaceAiCitation {
            index,
            block_id: snippet.block_id.clone(),
            container_id: snippet.container_id.clone(),
            container_kind: snippet.container_kind,
            container_title: snippet.container_title.clone(),
            title: snippet.title.clone(),
            excerpt,
        });
    }
    (prompt_snippets, citations)
}
