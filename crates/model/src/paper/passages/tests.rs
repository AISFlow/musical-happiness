use super::{MAX_PASSAGES, PASSAGE_MAX_CHARS, PASSAGE_MAX_TOKENS, passage_tokens, split_passages};

fn assert_bounded(passages: &[String]) {
    for (index, passage) in passages.iter().enumerate() {
        let tokens = passage_tokens(passage);
        let chars = passage.chars().count();
        assert!(
            tokens <= PASSAGE_MAX_TOKENS,
            "passage {index} has {tokens} tokens"
        );
        assert!(
            chars <= PASSAGE_MAX_CHARS,
            "passage {index} has {chars} chars"
        );
        assert!(!passage.trim().is_empty(), "passage {index} is empty");
        assert_eq!(passage.trim(), passage, "passage {index} is trimmed");
    }
}

#[test]
fn every_passage_counts_at_most_the_bound_by_the_same_counter() {
    let korean = "주의 집중 메커니즘은 입력의 각 위치가 다른 위치를 참고하게 한다. ".repeat(300);
    let english =
        "Attention lets every position of the input look at every other one. ".repeat(300);
    let mixed = format!("{korean}\n{english}\n짧은 문단\n{}", "x".repeat(10_000));
    for text in [korean.as_str(), english.as_str(), mixed.as_str()] {
        let (passages, cut) = split_passages(text);
        assert!(!cut);
        assert!(passages.len() > 1);
        assert_bounded(&passages);
    }
}

#[test]
fn a_megabyte_without_whitespace_still_splits() {
    for text in ["가".repeat(350_000), "a".repeat(1_048_576)] {
        let (passages, cut) = split_passages(&text);
        assert!(!cut, "a megabyte fits within the passage count");
        assert!(passages.len() > 100);
        assert_bounded(&passages);
        let rejoined: String = passages.iter().map(|p| p.replace(' ', "")).collect();
        assert_eq!(
            rejoined, text,
            "no character is lost or added but the spaces between pieces"
        );
    }
}

#[test]
fn a_document_gives_at_most_the_bound_of_passages() {
    let paragraph = "단락 ".repeat(PASSAGE_MAX_TOKENS / 2);
    let text = std::iter::repeat_n(paragraph.as_str(), MAX_PASSAGES + 50)
        .collect::<Vec<_>>()
        .join("\n");
    let (passages, cut) = split_passages(&text);
    assert_eq!(passages.len(), MAX_PASSAGES);
    assert!(cut);
    assert_bounded(&passages);
}

#[test]
fn paragraphs_are_kept_whole_and_packed_while_they_fit() {
    let (passages, cut) = split_passages("  첫 문단  \n\n둘째 문단\nthird paragraph\n");
    assert_eq!(passages, ["첫 문단\n둘째 문단\nthird paragraph"]);
    assert!(!cut);

    let long = "word ".repeat(PASSAGE_MAX_TOKENS);
    let (passages, _) = split_passages(&format!("head\n{long}\ntail"));
    assert_eq!(passages.first().map(String::as_str), Some("head"));
    assert!(passages.last().is_some_and(|p| p.ends_with("tail")));
    assert_bounded(&passages);
}

#[test]
fn nothing_but_whitespace_gives_no_passage() {
    assert_eq!(split_passages(""), (Vec::new(), false));
    assert_eq!(split_passages(" \n\t\n "), (Vec::new(), false));
}

#[test]
fn the_count_is_an_upper_estimate_that_cutting_never_raises() {
    assert_eq!(passage_tokens("한국어"), 3);
    assert_eq!(passage_tokens("attention"), 3);
    assert_eq!(passage_tokens("a, b."), 4);
    assert_eq!(passage_tokens("   "), 0);
    let word = "transformer";
    let (head, tail) = word.split_at(5);
    assert!(passage_tokens(head) + passage_tokens(tail) >= passage_tokens(word));
}
