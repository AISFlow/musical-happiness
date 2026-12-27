//! What a question to the workspace is answered from ([`QaSources`]): documents its asker
//! may open, and papers of the library everyone in the workspace reads, numbered as one
//! list in the prompt and in the citations of the answer.

use fvoci_model::ai::{
    AI_WORKSPACE_EXCERPT_MAX_CHARS, AI_WORKSPACE_MAX_SNIPPETS, AI_WORKSPACE_SNIPPET_MAX_CHARS,
    WorkspaceAiAskRequest, WorkspaceAiCitation, WorkspaceAiPaperCitation,
};
use fvoci_store::org_ai::WorkspaceAiSnippet;
use fvoci_store::paper::{PaperPassage, PassageMatch};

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
    /// The sources of one answer, at most [`AI_WORKSPACE_MAX_SNIPPETS`]. The documents
    /// that matched least make room for the papers that hold every word of the question;
    /// those that hold some of them take what room is left.
    pub(super) fn new(
        mut documents: Vec<WorkspaceAiSnippet>,
        mut papers: Vec<PaperPassage>,
    ) -> Self {
        let whole = papers
            .iter()
            .filter(|paper| paper.matched == PassageMatch::EveryWord)
            .count();
        documents.truncate(AI_WORKSPACE_MAX_SNIPPETS.saturating_sub(whole));
        papers.truncate(AI_WORKSPACE_MAX_SNIPPETS.saturating_sub(documents.len()));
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

#[cfg(test)]
mod tests {
    use fvoci_model::ai::WorkspaceAiKind;

    use super::*;

    #[test]
    fn only_a_paper_that_holds_every_word_takes_the_place_of_a_document() {
        let document = |number: usize| WorkspaceAiSnippet {
            block_id: number.to_string(),
            container_id: String::new(),
            container_kind: WorkspaceAiKind::Wiki,
            container_title: String::new(),
            title: String::new(),
            body_text: String::new(),
        };
        let paper = |matched| PaperPassage {
            citekey: String::new(),
            title: String::new(),
            owner_id: String::new(),
            library_id: String::new(),
            item_key: String::new(),
            text: String::new(),
            matched,
        };
        for (documents, matched, kept) in [
            (AI_WORKSPACE_MAX_SNIPPETS, PassageMatch::EveryWord, (5, 3)),
            (AI_WORKSPACE_MAX_SNIPPETS, PassageMatch::SomeWords, (8, 0)),
            (6, PassageMatch::SomeWords, (6, 2)),
            (0, PassageMatch::SomeWords, (0, 3)),
        ] {
            let sources = QaSources::new(
                (0..documents).map(document).collect(),
                vec![paper(matched); MAX_PAPERS],
            );
            let held = (sources.documents.len(), sources.papers.len());
            assert_eq!(held, kept, "{documents} documents, {matched:?}");
        }
    }
}
