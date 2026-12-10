//! The checks of inline comment requests, and their statuses' names.

use super::*;

#[test]
fn extract_handles_ignores_emails_and_trailing_punctuation() {
    let handles = extract_mention_handles(
        "Hi @Alice, please ask @bob.smith. Skip mail@example.com and @alice again (@carol_1)!",
    );
    assert_eq!(handles, vec!["alice", "bob.smith", "carol_1"]);
}

#[test]
fn new_thread_validates_bounds_and_nul() {
    let ok = NewInlineCommentThread {
        anchor_quote: "  선택된 문장  ".to_owned(),
        body: "확인 부탁해요 @Reviewer".to_owned(),
        mentions: vec![
            "01930000-0000-7000-8000-000000000001".to_owned(),
            "01930000-0000-7000-8000-000000000001".to_owned(),
        ],
        anchor: None,
    }
    .check_request()
    .expect("valid thread");
    assert_eq!(ok.anchor_quote, "선택된 문장");
    assert_eq!(ok.mentioned_user_ids.len(), 1);
    assert_eq!(ok.mentioned_handles, vec!["reviewer"]);

    let too_long_quote = NewInlineCommentThread {
        anchor_quote: "가".repeat(INLINE_COMMENT_ANCHOR_MAX_CHARS + 1),
        body: "ok".to_owned(),
        mentions: Vec::new(),
        anchor: None,
    }
    .check_request();
    assert!(too_long_quote.is_err());

    let empty_body = NewInlineCommentThread {
        anchor_quote: "quote".to_owned(),
        body: "   ".to_owned(),
        mentions: Vec::new(),
        anchor: None,
    }
    .check_request();
    assert!(empty_body.is_err());

    let nul_body = NewInlineCommentThread {
        anchor_quote: "quote".to_owned(),
        body: "bad\0text".to_owned(),
        mentions: Vec::new(),
        anchor: None,
    }
    .check_request();
    assert!(nul_body.is_err());
}

#[test]
fn status_and_filter_round_trip() {
    assert_eq!(
        "open".parse::<InlineCommentStatus>(),
        Ok(InlineCommentStatus::Open)
    );
    assert_eq!(
        "resolved".parse::<InlineCommentStatus>(),
        Ok(InlineCommentStatus::Resolved)
    );
    assert!("closed".parse::<InlineCommentStatus>().is_err());

    assert_eq!(
        "all".parse::<InlineCommentStatusFilter>(),
        Ok(InlineCommentStatusFilter::All)
    );
    assert!("other".parse::<InlineCommentStatusFilter>().is_err());
}

#[test]
fn an_anchor_is_two_relative_positions_in_base64() {
    let with = |start: &str, end: &str| {
        NewInlineCommentThread {
            anchor_quote: "q".to_owned(),
            body: "b".to_owned(),
            mentions: Vec::new(),
            anchor: Some(InlineCommentAnchor {
                start: start.to_owned(),
                end: end.to_owned(),
            }),
        }
        .check_request()
    };
    let checked = with("AAEC", "AQID").expect("valid");
    let decoded = CheckedInlineCommentAnchor {
        start: vec![0, 1, 2],
        end: vec![1, 2, 3],
    };
    assert_eq!(checked.anchor, Some(decoded));
    assert!(with("!", "AQID").is_err(), "no base64");
    assert!(with("", "AQID").is_err(), "nothing");
    assert!(with(&"A".repeat(200), "AQID").is_err(), "too long");
}
