//! The round trip through PostgreSQL: the lexemes of a text as the text of
//! `to_tsvector('simple', $1)`, and a query as `$2::tsquery`, both bound, as the store
//! binds them. The database is the one `cargo xtask test` gives the tests
//! (`FVOCI_STORE_TEST_CONN_STRING`); no table is made or read.

use fvoci_analyzer::{analyze, analyze_query};
use sqlx::{Connection as _, PgConnection};

use super::hostile::{Random, text};
use super::mixed::{
    DIGITS, FALSE_PATH, FILE_IN_FOLDER, FILE_SPELLINGS, IDEOGRAPHS, IN_IDEOGRAPHS,
    NOT_IN_IDEOGRAPHS, WIDTH_FORMS, file_is_found,
};

/// The variable that holds the PostgreSQL URL of the role the tests run as.
const CONN_STRING_ENV: &str = "FVOCI_STORE_TEST_CONN_STRING";

async fn connect() -> PgConnection {
    let url = std::env::var(CONN_STRING_ENV)
        .unwrap_or_else(|_| panic!("{CONN_STRING_ENV} names the test database"));
    PgConnection::connect(&url)
        .await
        .unwrap_or_else(|error| panic!("connecting to the test database: {error}"))
}

/// Texts of every kind the analysis makes lexemes of; the round trip takes texts at
/// random besides, as the hostile ones are made.
const TEXTS: [&str; 15] = [
    "주간 보고서를 작성했습니다",
    "서울대학교병원 예약",
    "회의록에서 프로젝트일정을 찾았다",
    "fvoci의 v1.2.3 릴리스노트.pdf를 확인하세요",
    "DOI 10.1000/xyz123 논문 참고",
    "getUserName 함수를 호출",
    "report_final-v2.docx 첨부",
    "東京都の天気 カタカナ",
    "Привет мир, ÉCOLE, straße",
    "हिन्दी भाषा, مرحبا, ภาษาไทย",
    "2026년 12월 6일 09:30",
    "ＡＢＣ１２３ 𝒳 ß İ",
    "src/getUserName.md, report_final-v2.docx",
    "𠀀𠀁𠀂 𰀀𰀁 𱍐𱍑 ｶﾞｲﾄﾞ Ｅ\u{0301}cole",
    "٢٠٢٦년 v٢.٠.١ २०२६ 𝟐𝟎𝟐𝟔",
];

#[tokio::test(flavor = "current_thread")]
async fn postgres_keeps_every_lexeme_as_the_analysis_wrote_it() {
    let mut connection = connect().await;
    let mut random = Random(26);
    let texts = TEXTS
        .map(str::to_owned)
        .into_iter()
        .chain((0..400).map(|_| text(&mut random, 24)));
    for text in texts {
        let analysis = analyze(&text);
        for lexemes in [&analysis.best, &analysis.added] {
            let mut written: Vec<&str> = lexemes.as_str().split_whitespace().collect();
            written.sort_unstable();
            written.dedup();
            let stored: Vec<String> = sqlx::query_scalar(
                "SELECT lexeme FROM unnest(to_tsvector('simple', $1)) ORDER BY lexeme COLLATE \"C\"",
            )
            .bind(lexemes.as_str())
            .fetch_all(&mut connection)
            .await
            .unwrap_or_else(|error| panic!("the vector of {text}: {error}"));
            let mut stored: Vec<&str> = stored.iter().map(String::as_str).collect();
            stored.sort_unstable();
            assert_eq!(
                stored, written,
                "to_tsvector('simple', …) of {text}: {lexemes}"
            );
        }
    }
}

/// Whether the vector of a text as the index holds it, its best reading (`$1`) and
/// what the next adds (`$2`), matches the query `$3`.
const FINDS: &str = "SELECT (setweight(to_tsvector('simple', $1), 'A') \
                     || setweight(to_tsvector('simple', $2), 'D')) @@ $3::tsquery";

/// Whether the query typed as `query` finds `text` in PostgreSQL.
async fn found(connection: &mut PgConnection, query: &str, text: &str) -> bool {
    let tsquery = analyze_query(query)
        .unwrap_or_else(|| panic!("{query} is something to search for"))
        .tsquery();
    let analysis = analyze(text);
    sqlx::query_scalar(FINDS)
        .bind(analysis.best.as_str())
        .bind(analysis.added.as_str())
        .bind(&tsquery)
        .fetch_one(connection)
        .await
        .unwrap_or_else(|error| panic!("{tsquery} against {text}: {error}"))
}

#[tokio::test(flavor = "current_thread")]
async fn a_korean_query_finds_a_korean_text_through_postgres() {
    let mut connection = connect().await;
    for (query, text) in [
        ("보고서 작성", "주간 보고서를 작성했습니다"),
        ("보고서작성", "주간 보고서를 작성했습니다"),
        ("보고서", "주간보고서"),
        ("대학교", "서울대학교병원 예약"),
        ("프로젝트 일정", "회의록에서 프로젝트일정을 찾았다"),
        ("배포하다", "어제 배포합니다"),
        (
            "릴리스노트 v1.2.3",
            "fvoci의 v1.2.3 릴리스노트.pdf를 확인하세요",
        ),
        ("10.1000/xyz123", "DOI 10.1000/xyz123 논문 참고"),
        ("get_user_name", "getUserName 함수를 호출"),
        ("東京", "東京都の天気 カタカナ"),
    ] {
        assert!(
            found(&mut connection, query, text).await,
            "{query} finds {text}"
        );
    }
    for (query, text) in [
        ("보고서 작성", "회의록에서 프로젝트일정을 찾았다"),
        ("v1.3.2", "fvoci의 v1.2.3 릴리스노트.pdf를 확인하세요"),
    ] {
        assert!(
            !found(&mut connection, query, text).await,
            "{query} misses {text}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn spellings_width_forms_and_ideographs_find_each_other_through_postgres() {
    let mut connection = connect().await;
    let files = || FILE_SPELLINGS.into_iter().chain([FILE_IN_FOLDER]);
    for query in files() {
        for text in files() {
            assert_eq!(
                found(&mut connection, query, text).await,
                file_is_found(query, text),
                "{query} against {text}"
            );
        }
    }
    for text in files() {
        assert!(
            !found(&mut connection, FALSE_PATH, text).await,
            "{FALSE_PATH} misses {text}"
        );
    }
    for (digits, ascii) in DIGITS {
        assert!(
            found(&mut connection, digits, ascii).await,
            "{digits} finds {ascii}"
        );
        assert!(
            found(&mut connection, ascii, digits).await,
            "{ascii} finds {digits}"
        );
    }
    for (form, letters) in WIDTH_FORMS {
        assert!(
            found(&mut connection, form, letters).await,
            "{form} finds {letters}"
        );
        assert!(
            found(&mut connection, letters, form).await,
            "{letters} finds {form}"
        );
    }
    for query in IN_IDEOGRAPHS {
        assert!(
            found(&mut connection, query, IDEOGRAPHS).await,
            "{query} finds {IDEOGRAPHS}"
        );
    }
    assert!(!found(&mut connection, NOT_IN_IDEOGRAPHS, IDEOGRAPHS).await);
}

#[tokio::test(flavor = "current_thread")]
async fn the_gap_between_layouts_holds_past_the_positions_postgres_keeps_of_it() {
    let mut connection = connect().await;
    // PostgreSQL keeps 256 positions of a lexeme: the gap's run out after 256 names,
    // and the positions of the words after them still count it.
    let text = format!("{} fooBar.txt", "getUserName.md ".repeat(300));
    assert!(!found(&mut connection, "txt/foobar.txt", &text).await);
    for query in ["fooBar.txt", "foobar.txt", "foo_bar.txt"] {
        assert!(found(&mut connection, query, &text).await, "{query}");
    }
}

/// The most characters of what was typed that a query asks for.
const MAX_QUERY_CHARS: usize = 1_024;

/// Texts of `length` characters of the shapes that make the longest queries: one
/// phrase of a part a character, a part and a whole a character, ideographs one by
/// one, and distinct words.
fn longest(length: usize) -> [String; 5] {
    let cycle = |piece: &str| piece.chars().cycle().take(length).collect::<String>();
    let words: String = (0..)
        .map(|index| format!("w{index} "))
        .flat_map(|word| word.chars().collect::<Vec<_>>())
        .take(length)
        .collect();
    [
        cycle("a."),
        cycle("aB"),
        cycle("東"),
        cycle("보고서 "),
        words,
    ]
}

#[tokio::test(flavor = "current_thread")]
async fn the_longest_query_postgres_is_given_is_one_it_evaluates() {
    let mut connection = connect().await;
    let lengths = [MAX_QUERY_CHARS, MAX_QUERY_CHARS + 1, 1_400_000];
    for typed in lengths.into_iter().flat_map(longest) {
        let length = typed.chars().count();
        let query = analyze_query(&typed).expect("words to search for");
        // Spaces past the bound are no more than was typed within it.
        let cut = typed
            .chars()
            .skip(MAX_QUERY_CHARS)
            .any(|c| !c.is_whitespace());
        assert_eq!(query.is_cut(), cut, "{length} characters");
        let text = typed.chars().take(MAX_QUERY_CHARS).collect::<String>();
        let tsquery = query.tsquery();
        let result: Result<bool, sqlx::Error> =
            sqlx::query_scalar("SELECT to_tsvector('simple', $1) @@ $2::tsquery")
                .bind(analyze(&text).best.as_str())
                .bind(&tsquery)
                .fetch_one(&mut connection)
                .await;
        let prefix: String = typed.chars().take(16).collect();
        assert!(
            result.is_ok(),
            "{length} characters of {prefix}…: {result:?}"
        );
    }
}

/// The rank PostgreSQL gives `text` as the index holds it for the query typed as
/// `query` (`ts_rank`); 0 if the query does not find it.
async fn rank(connection: &mut PgConnection, query: &str, text: &str) -> f32 {
    let tsquery = analyze_query(query)
        .unwrap_or_else(|| panic!("{query} is something to search for"))
        .tsquery();
    let analysis = analyze(text);
    sqlx::query_scalar(
        "SELECT ts_rank(setweight(to_tsvector('simple', $1), 'A') \
         || setweight(to_tsvector('simple', $2), 'D'), $3::tsquery)",
    )
    .bind(analysis.best.as_str())
    .bind(analysis.added.as_str())
    .bind(&tsquery)
    .fetch_one(connection)
    .await
    .unwrap_or_else(|error| panic!("the rank of {text} for {tsquery}: {error}"))
}

#[tokio::test(flavor = "current_thread")]
async fn a_text_found_by_its_best_reading_ranks_above_one_found_by_what_the_next_adds() {
    let mut connection = connect().await;
    let by_best = rank(&mut connection, "협력", "협력 업체 목록").await;
    let by_added = rank(&mut connection, "협력", "협력사 미팅 일정").await;
    assert!(
        by_added > 0.0 && by_best > by_added,
        "협력 ranks 협력 업체 ({by_best}) above 협력사, which the next reading finds \
         ({by_added})"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_compound_ranks_a_text_that_has_it_above_one_that_has_its_kept_part() {
    let mut connection = connect().await;
    let whole = rank(&mut connection, "뒷거래", "뒷거래 의혹").await;
    let part = rank(&mut connection, "뒷거래", "거래 의혹").await;
    assert!(
        part > 0.0 && whole > part,
        "뒷거래, of which only 거래 is kept, ranks 뒷거래 의혹 ({whole}) above 거래 의혹 \
         ({part})"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn what_the_next_reading_adds_stands_apart_from_the_best_in_postgres() {
    let mut connection = connect().await;
    let analysis = analyze("협력사 미팅 일정");
    assert_eq!(
        analysis.added.as_str(),
        "-0 협력",
        "what the next reading adds"
    );
    let (last, first): (i32, i32) = sqlx::query_as(
        "SELECT (SELECT max(p) FROM unnest(to_tsvector('simple', $1)) AS b, \
                 unnest(b.positions) AS p)::int, \
                (SELECT min(p) FROM unnest(setweight(to_tsvector('simple', $1), 'A') \
                 || setweight(to_tsvector('simple', $2), 'D')) AS v, unnest(v.positions) AS p \
                 WHERE v.lexeme = '협력')::int",
    )
    .bind(analysis.best.as_str())
    .bind(analysis.added.as_str())
    .fetch_one(&mut connection)
    .await
    .unwrap_or_else(|error| panic!("the positions: {error}"));
    assert_eq!(
        first,
        last + 2,
        "the added noun is one position past the end of the best reading"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn what_was_typed_reaches_postgres_only_as_lexemes() {
    let mut connection = connect().await;
    let typed = "'보고서' | !작성 & x:* <-> ' OR 1=1 --\\";
    let tsquery = analyze_query(typed).expect("words to search for").tsquery();
    let read: String = sqlx::query_scalar("SELECT $1::tsquery::text")
        .bind(&tsquery)
        .fetch_one(&mut connection)
        .await
        .unwrap_or_else(|error| panic!("{tsquery} as a tsquery: {error}"));
    let lexemes = |text: &str| -> Vec<String> {
        text.split('\'')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        lexemes(&read),
        lexemes(&tsquery),
        "PostgreSQL reads the lexemes the query was written with: {read}"
    );
    assert!(
        !read.contains('!') && !read.contains(":*") && !read.contains("--"),
        "no operator of the typed text: {read}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn negated_and_prefixed_queries_never_rank_plain_text_first_in_postgres() {
    let mut connection = connect().await;
    for (prefixed, plain) in super::golden::PREFIX_AND_NEGATION_PAIRS {
        let prefixed_doc = format!("{prefixed} 문서 검토");
        let plain_doc = format!("{plain} 문서 검토");
        assert!(
            found(&mut connection, prefixed, &prefixed_doc).await,
            "{prefixed}: must match prefixed doc ({prefixed_doc})"
        );
        assert!(
            !found(&mut connection, prefixed, &plain_doc).await,
            "{prefixed}: plain doc ({plain_doc}) must not match negated/prefixed query"
        );
        let prefixed_rank = rank(&mut connection, prefixed, &prefixed_doc).await;
        assert!(
            prefixed_rank > 0.0,
            "{prefixed}: matched prefixed doc must have positive rank ({prefixed_rank})"
        );
    }
}
