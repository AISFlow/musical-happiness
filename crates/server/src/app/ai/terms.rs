//! Natural-language term extraction and match-centered snippet formatting for workspace AI Q&A.

use std::collections::HashSet;

use unicode_normalization::UnicodeNormalization as _;

/// Maximum distinct query terms passed to the SQL retrieval scorer.
const MAX_TERMS: usize = 12;

/// Common English and Korean question stopwords filtered when content terms exist.
const STOPWORDS: &[&str] = &[
    "a",
    "about",
    "all",
    "an",
    "and",
    "any",
    "are",
    "as",
    "at",
    "be",
    "by",
    "can",
    "could",
    "did",
    "do",
    "does",
    "find",
    "for",
    "from",
    "give",
    "have",
    "how",
    "i",
    "in",
    "is",
    "it",
    "list",
    "me",
    "my",
    "of",
    "on",
    "or",
    "our",
    "please",
    "show",
    "tell",
    "that",
    "the",
    "their",
    "them",
    "there",
    "these",
    "this",
    "to",
    "us",
    "was",
    "we",
    "were",
    "what",
    "when",
    "where",
    "which",
    "who",
    "why",
    "will",
    "with",
    "would",
    "you",
    "your",
    "무엇",
    "무엇인가",
    "무엇인가요",
    "뭐",
    "뭐야",
    "뭐에요",
    "뭐예요",
    "어디",
    "어디에",
    "어디인가요",
    "언제",
    "언제인가요",
    "어떻게",
    "왜",
    "누가",
    "누구",
    "알려줘",
    "알려주세요",
    "설명해줘",
    "설명해주세요",
    "찾아줘",
    "찾아주세요",
    "요약해줘",
    "요약해주세요",
    "정리해줘",
    "정리해주세요",
    "있나요",
    "있어",
    "있어요",
    "인가요",
    "인지",
    "궁금해",
    "궁금합니다",
    "대해",
    "대해서",
    "관해",
    "관한",
    "관련",
    "관련된",
    "내용",
    "문서",
    "질문",
];

/// Korean postpositions stripped from tokens of length >= 3 when a meaningful stem remains.
const KO_PARTICLES: &[&str] = &[
    "에서는",
    "으로는",
    "에게는",
    "한테서",
    "로부터",
    "부터",
    "까지",
    "에서",
    "으로",
    "에게",
    "한테",
    "하고",
    "이나",
    "이며",
    "이랑",
    "처럼",
    "보다",
    "마저",
    "조차",
    "은",
    "는",
    "이",
    "가",
    "을",
    "를",
    "의",
    "에",
    "로",
    "와",
    "과",
    "도",
    "만",
    "요",
];

/// Extracts up to 12 normalized search terms from a natural-language workspace question.
///
/// Strips common Korean/English question stopwords and adds particle-stripped Korean stems
/// so questions like `"배포 일정이 언제인가요?"` match `"배포 일정"`. Falls back to raw
/// tokens if every token was a stopword.
#[must_use]
pub(super) fn extract_query_terms(question: &str) -> Vec<String> {
    // ASCII letters alone are folded, as the database folds what it searches
    // (`lower(… COLLATE "C")`): a word folded further would find nothing there.
    let normalized: String = question.nfc().collect::<String>().to_ascii_lowercase();
    let raw_tokens: Vec<&str> = normalized
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect();

    let mut terms = Vec::new();
    let mut seen = HashSet::new();
    for &token in &raw_tokens {
        if is_stopword(token) {
            continue;
        }
        if let Some(stem) = strip_ko_particle(token)
            && !is_stopword(stem)
        {
            push_term(&mut terms, &mut seen, stem);
        }
        if token.chars().count() >= 2 || has_cjk(token) {
            push_term(&mut terms, &mut seen, token);
        }
    }

    if terms.is_empty() {
        for token in raw_tokens {
            push_term(&mut terms, &mut seen, token);
        }
    }
    terms
}

/// Builds a bounded snippet (`<= max_chars` chars) from `body`, centered near the earliest
/// matching query term when `body` exceeds `max_chars`.
#[must_use]
pub(super) fn build_prompt_snippet(body: &str, terms: &[String], max_chars: usize) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() || max_chars == 0 {
        return String::new();
    }
    let chars: Vec<char> = trimmed.nfc().collect();
    if chars.len() <= max_chars {
        return chars.into_iter().collect();
    }
    slice_around_match(&chars, terms, max_chars)
}

/// Builds a single-line bounded citation excerpt (`<= max_chars` chars) from `body`,
/// falling back to `title` if the body has no plain text.
#[must_use]
pub(super) fn build_citation_excerpt(
    body: &str,
    title: &str,
    terms: &[String],
    max_chars: usize,
) -> String {
    let collapsed = collapse_whitespace(body);
    if !collapsed.is_empty() {
        return build_prompt_snippet(&collapsed, terms, max_chars);
    }
    let fallback = collapse_whitespace(title);
    build_prompt_snippet(&fallback, terms, max_chars)
}

fn push_term(terms: &mut Vec<String>, seen: &mut HashSet<String>, candidate: &str) {
    if terms.len() >= MAX_TERMS || candidate.is_empty() {
        return;
    }
    if seen.insert(candidate.to_owned()) {
        terms.push(candidate.to_owned());
    }
}

fn is_stopword(token: &str) -> bool {
    STOPWORDS.contains(&token)
}

fn has_cjk(token: &str) -> bool {
    token.chars().any(|ch| {
        matches!(
            u32::from(ch),
            0xAC00..=0xD7A3 | 0x3131..=0x318E | 0x4E00..=0x9FFF | 0x3040..=0x30FF
        )
    })
}

fn strip_ko_particle(token: &str) -> Option<&str> {
    if !has_cjk(token) || token.chars().count() < 3 {
        return None;
    }
    for suffix in KO_PARTICLES {
        if let Some(stem) = token.strip_suffix(suffix)
            && stem.chars().count() >= 2
        {
            return Some(stem);
        }
    }
    None
}

fn collapse_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len().min(512));
    for word in input.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn slice_around_match(chars: &[char], terms: &[String], max_chars: usize) -> String {
    // One folded character for each: a position in it is one in `chars`.
    let lower: Vec<char> = chars.iter().map(char::to_ascii_lowercase).collect();
    let match_pos = find_earliest_term_char_pos(&lower, terms)
        .unwrap_or(0)
        .min(chars.len());
    // Account for up to two ellipsis characters when clipping either end.
    let budget = max_chars.saturating_sub(2).max(1);
    let lead = budget / 4;
    let mut start = match_pos.saturating_sub(lead);
    if start + budget > chars.len() {
        start = chars.len().saturating_sub(budget);
    }
    let end = (start + budget).min(chars.len());
    let start = snap_start_forward(chars, start, end);
    let end = snap_end_backward(chars, start, end);

    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    for &ch in &chars[start..end] {
        out.push(ch);
    }
    if end < chars.len() {
        out.push('…');
    }
    out
}

fn find_earliest_term_char_pos(lower_chars: &[char], terms: &[String]) -> Option<usize> {
    let mut earliest: Option<usize> = None;
    for term in terms {
        let needle: Vec<char> = term.chars().collect();
        if needle.is_empty() || needle.len() > lower_chars.len() {
            continue;
        }
        if let Some(pos) = lower_chars
            .windows(needle.len())
            .position(|window| window == needle.as_slice())
        {
            earliest = Some(earliest.map_or(pos, |best| best.min(pos)));
        }
    }
    earliest
}

fn snap_start_forward(chars: &[char], start: usize, end: usize) -> usize {
    if start == 0 || chars[start - 1].is_whitespace() {
        return start;
    }
    let scan = (start + 24).min(end);
    for (idx, ch) in chars.iter().enumerate().take(scan).skip(start) {
        if ch.is_whitespace() && idx + 1 < end {
            return idx + 1;
        }
    }
    start
}

fn snap_end_backward(chars: &[char], start: usize, end: usize) -> usize {
    if end >= chars.len() || chars[end].is_whitespace() {
        return end;
    }
    let floor = end.saturating_sub(24).max(start + 1);
    chars[floor..end]
        .iter()
        .rposition(|ch| ch.is_whitespace())
        .map_or(end, |offset| floor + offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_korean_stems_and_filters_question_stopwords() {
        let terms = extract_query_terms("배포 일정이 언제인가요? QA 체크리스트도 알려주세요");
        assert!(terms.iter().any(|term| term == "배포"), "got {terms:?}");
        assert!(terms.iter().any(|term| term == "일정"), "got {terms:?}");
        assert!(terms.iter().any(|term| term == "qa"), "got {terms:?}");
        assert!(
            terms.iter().any(|term| term == "체크리스트"),
            "got {terms:?}"
        );
        assert!(!terms.iter().any(|term| term == "언제인가요"));
        assert!(!terms.iter().any(|term| term == "알려주세요"));
    }

    #[test]
    fn folds_ascii_letters_alone_as_the_database_does() {
        // A word folded further than `lower(… COLLATE "C")` folds would match nothing.
        let terms = extract_query_terms("Москва Übersicht QA");
        assert_eq!(terms, vec!["Москва", "Übersicht", "qa"]);
    }

    #[test]
    fn falls_back_to_raw_tokens_when_only_stopwords() {
        let terms = extract_query_terms("what is this?");
        assert_eq!(terms, vec!["what", "is", "this"]);
    }

    #[test]
    fn centers_snippet_around_matching_term_within_budget() {
        let prefix = "서론 문장입니다. ".repeat(40);
        let middle = "핵심 배포 일정은 5월 14일 목요일로 확정되었습니다.";
        let suffix = " 부록 내용입니다.".repeat(40);
        let body = format!("{prefix}{middle}{suffix}");
        let terms = vec!["배포".to_owned(), "일정".to_owned()];

        let snippet = build_prompt_snippet(&body, &terms, 120);
        assert!(
            snippet.chars().count() <= 120,
            "got len {}",
            snippet.chars().count()
        );
        assert!(snippet.contains("배포 일정"), "got {snippet:?}");
        assert!(snippet.starts_with('…'));
        assert!(snippet.ends_with('…'));
    }

    #[test]
    fn citation_excerpt_falls_back_to_title_when_body_empty() {
        let excerpt = build_citation_excerpt("   \n  ", "  릴리스   체크리스트  ", &[], 60);
        assert_eq!(excerpt, "릴리스 체크리스트");
    }
}
