//! Workspace-wide cited AI Q&A (`App::ai_ask_workspace`).
//!
//! All visibility, workspace, organization, and non-diary exclusions are enforced both on
//! explicit `scopeContainerIds` and inside PostgreSQL before any snippet enters prompt
//! assembly. When zero readable snippets match, the endpoint returns a calm empty answer
//! without consuming a rate-limit turn or contacting the external AI provider.

use std::collections::HashSet;

use fvoci_model::ai::{
    AI_WORKSPACE_EXCERPT_MAX_CHARS, AI_WORKSPACE_MAX_SNIPPETS, AI_WORKSPACE_NO_MATCH_ANSWER,
    AI_WORKSPACE_SNIPPET_MAX_CHARS, WorkspaceAiAskRequest, WorkspaceAiAskResult,
    WorkspaceAiCitation,
};
use fvoci_model::{ContainerKinds, OrgKind};
use fvoci_store::org_ai::{WorkspaceAiQuery, WorkspaceAiSnippet};

use super::terms::{build_citation_excerpt, build_prompt_snippet, extract_query_terms};
use super::{App, READ_DENIED};
use crate::ai::{WorkspaceAsk, WorkspaceSource};
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// Container kinds eligible for workspace-wide AI Q&A (excludes `Diary` and `Trip`).
const QA_CONTAINER_KINDS: ContainerKinds = ContainerKinds::BOARDS
    .union(ContainerKinds::WIKIS)
    .union(ContainerKinds::COURSES);

impl App {
    /// Answers a natural-language question across readable non-diary containers in
    /// `workspace_id`, returning grounded Markdown with numbered inline citations.
    ///
    /// # Errors
    ///
    /// Returns 400 for invalid request members, 404 for scoped containers that do not exist
    /// or are hidden/diary/trip/template, 403 (`ai_disabled`) when AI is disabled or in a
    /// personal space, 503 (`ai_not_configured` / `ai_key_unreadable`), 429
    /// (`ai_rate_limited`), 409 (`ai_refused`), or 503 (`ai_unavailable`).
    pub async fn ai_ask_workspace(
        &self,
        user_id: &str,
        workspace_id: &str,
        kind: OrgKind,
        request: &WorkspaceAiAskRequest,
    ) -> Result<WorkspaceAiAskResult, AppError> {
        request.validate()?;
        let scoped_ids = self
            .verify_qa_scope(user_id, &request.scope_container_ids)
            .await?;
        let (key, model, provider) = self.ai_key_model_and_provider(kind).await?;

        let terms = extract_query_terms(&request.question);
        let include_kinds = request.resolved_kinds();
        let snippets = self
            .store()
            .retrieve_workspace_ai_snippets(&WorkspaceAiQuery {
                workspace_id,
                user_id,
                scope_container_ids: &scoped_ids,
                include_kinds: &include_kinds,
                terms: &terms,
                limit: AI_WORKSPACE_MAX_SNIPPETS,
            })
            .await?;

        if snippets.is_empty() {
            return Ok(WorkspaceAiAskResult {
                answer_markdown: AI_WORKSPACE_NO_MATCH_ANSWER.to_owned(),
                citations: Vec::new(),
                model,
                provider,
                usage: None,
                truncated: false,
            });
        }

        let (prompt_snippets, citations) = prepare_citations(&snippets, &terms);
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
        let prompt = WorkspaceAsk {
            question: request.question.trim(),
            sources: &sources,
            language: request.language.as_deref(),
        }
        .prompt();

        self.take_ai_turn(user_id, &self.handle_org_id()?)?;
        let completed = self.complete_prompt(&key, &model, &prompt).await?;
        tracing::debug!(
            user_id,
            workspace_id,
            citation_count = citations.len(),
            scoped_containers = scoped_ids.len(),
            "AiAskWorkspace"
        );
        Ok(WorkspaceAiAskResult {
            answer_markdown: completed.result,
            citations,
            model: completed.model,
            provider,
            usage: completed.usage,
            truncated: completed.truncated,
        })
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
