//! What a question to the workspace is answered from ([`QaSources`]): documents its asker
//! may open, and papers of the library everyone in the workspace reads, numbered as one
//! list in the prompt and in the citations of the answer.

use fvoci_model::ai::{
    AI_WORKSPACE_EXCERPT_MAX_CHARS, AI_WORKSPACE_MAX_SNIPPETS, AI_WORKSPACE_SNIPPET_MAX_CHARS,
    WorkspaceAiAskRequest, WorkspaceAiCitation, WorkspaceAiPaperCitation,
};
use fvoci_store::org_ai::WorkspaceAiSnippet;
use fvoci_store::paper::PaperPassage;

use super::terms::{build_citation_excerpt, build_prompt_snippet};
use crate::ai::{Prompt, WorkspaceAsk, WorkspaceSource};

/// The most papers an answer is written from.
pub(super) const MAX_PAPERS: usize = 3;

/// The sources read for one question.
#[derive(Default)]
pub(super) struct QaSources {
    documents: Vec<WorkspaceAiSnippet>,
    papers: Vec<PaperPassage>,
}

/// What the assistant is asked, and the sources its prompt holds.
pub(super) struct QaAsk {
    pub(super) prompt: Prompt,
    pub(super) citations: Vec<WorkspaceAiCitation>,
    pub(super) papers: Vec<WorkspaceAiPaperCitation>,
}

impl QaSources {
    /// The sources of one answer, at most [`AI_WORKSPACE_MAX_SNIPPETS`]: the documents
    /// that matched least make room for the papers.
    pub(super) fn new(mut documents: Vec<WorkspaceAiSnippet>, papers: Vec<PaperPassage>) -> Self {
        documents.truncate(AI_WORKSPACE_MAX_SNIPPETS.saturating_sub(papers.len()));
        Self { documents, papers }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.documents.is_empty() && self.papers.is_empty()
    }

    /// The prompt that asks `request` of the sources, of each what is around `terms`. A
    /// source the context had no room for was not seen: it is not cited.
    pub(super) fn ask(&self, request: &WorkspaceAiAskRequest, terms: &[String]) -> QaAsk {
        let texts: Vec<String> = self
            .documents
            .iter()
            .map(|document| document.body_text.as_str())
            .chain(self.papers.iter().map(|paper| paper.text.as_str()))
            .map(|text| build_prompt_snippet(text, terms, AI_WORKSPACE_SNIPPET_MAX_CHARS))
            .collect();
        let named = self
            .documents
            .iter()
            .map(|document| {
                (
                    document.container_kind.as_str(),
                    document.container_title.as_str(),
                    document.title.as_str(),
                )
            })
            .chain(
                self.papers
                    .iter()
                    .map(|paper| ("paper", paper.citekey.as_str(), paper.title.as_str())),
            );
        let sources: Vec<WorkspaceSource<'_>> = named
            .zip(&texts)
            .zip(1..)
            .map(
                |(((kind, container_title, title), snippet), index)| WorkspaceSource {
                    index,
                    kind,
                    container_title,
                    title,
                    snippet,
                },
            )
            .collect();
        let (prompt, sent) = WorkspaceAsk {
            question: request.question.trim(),
            sources: &sources,
            language: request.language.as_deref(),
        }
        .prompt();
        let documents = sent.min(self.documents.len());
        QaAsk {
            prompt,
            citations: self.citations(terms, documents),
            papers: self.paper_citations(terms, sent - documents),
        }
    }

    fn citations(&self, terms: &[String], sent: usize) -> Vec<WorkspaceAiCitation> {
        self.documents[..sent]
            .iter()
            .zip(1..)
            .map(|(document, index)| WorkspaceAiCitation {
                index,
                block_id: document.block_id.clone(),
                container_id: document.container_id.clone(),
                container_kind: document.container_kind,
                container_title: document.container_title.clone(),
                title: document.title.clone(),
                excerpt: excerpt_of(&document.body_text, &document.title, terms),
            })
            .collect()
    }

    fn paper_citations(&self, terms: &[String], sent: usize) -> Vec<WorkspaceAiPaperCitation> {
        let numbers = (1..).skip(self.documents.len());
        self.papers[..sent]
            .iter()
            .zip(numbers)
            .map(|(paper, index)| WorkspaceAiPaperCitation {
                index,
                citekey: paper.citekey.clone(),
                title: paper.title.clone(),
                owner_id: paper.owner_id.clone(),
                library_id: paper.library_id.clone(),
                item_key: paper.item_key.clone(),
                excerpt: excerpt_of(&paper.text, &paper.title, terms),
            })
            .collect()
    }
}

fn excerpt_of(text: &str, title: &str, terms: &[String]) -> String {
    build_citation_excerpt(text, title, terms, AI_WORKSPACE_EXCERPT_MAX_CHARS)
}
