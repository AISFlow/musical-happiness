//! What an export costs is held to its size: tags on one line read without recursion,
//! panels, code and tables written without growing past their markup as they are
//! written, an ADF document's tree held to what it shows, closers looked for once, lists
//! and comments refused as they pass their limits and the lists of a row cut at theirs,
//! links held to their limit as they are gathered, and a conversion past its deadline
//! refused.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use serde_json::json;

use super::super::adf::RichText;
use super::super::jira_markup::jira_to_markdown;
use super::super::links::{Keys, predecessors};
use super::super::table::ROW_ITEMS;
use super::super::text::markdown_bound;
use super::super::{Deadline, Issue, TrackerLimits, convert_export};
use super::{card, convert, limits, property, value};
use crate::app::import::heap::peak_of;
use crate::app::import::summary::{ImportFormat, ImportSummary, ImportWarningCode};
use crate::error::ErrorKind;

/// How long a conversion of these inputs may take, debug build and busy runner alike:
/// each is many times longer where its cost is the square of its size.
const LINEAR_TIME: Duration = Duration::from_secs(5);

fn deadline() -> Deadline {
    limits().deadline
}

#[test]
fn panel_tags_on_one_line_are_read_in_a_loop_on_a_small_stack() {
    let markup = "{info}".repeat(10_000);
    let written = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || jira_to_markdown(&markup, deadline()))
        .expect("thread")
        .join()
        .expect("10,000 tags on one line take no stack per tag");
    assert!(written.contains("[!NOTE]"), "{written}");
}

#[test]
fn panels_close_by_name_and_markdown_stays_within_its_bound() {
    let markup = "{info}\n{note}\n".repeat(2_000);
    let written = jira_to_markdown(&markup, deadline());
    assert!(
        written.len() <= markdown_bound(markup.len()),
        "{} bytes of Markdown of {} of markup",
        written.len(),
        markup.len()
    );
    // `{info}` closes the info panel and the note panel open in it.
    let written = jira_to_markdown("{info}\n{note}\nin both\n{info}\nafter", deadline());
    assert!(written.contains("> > in both"), "{written}");
    assert!(written.ends_with("\n\nafter"), "{written}");
    // Every panel open, then 20,000 empty lines: the text alone.
    let markup = format!(
        "{{info}}{{note}}{{tip}}{{warning}}{{panel}}{{quote}}\n{}end",
        "\n".repeat(20_000)
    );
    let written = jira_to_markdown(&markup, deadline());
    assert!(
        written.len() <= markdown_bound(markup.len()),
        "{}",
        written.len()
    );
    assert!(written.contains("end"), "{written}");
}

#[test]
fn marks_that_never_close_are_looked_for_once() {
    for (what, markup) in [
        ("brackets", "[".repeat(1_000_000)),
        ("braces", "{{".repeat(200_000)),
        ("strong", "*a ".repeat(60_000)),
        ("citations", "??a ".repeat(60_000)),
        ("colors", "{color".repeat(100_000)),
    ] {
        let started = Instant::now();
        let written = jira_to_markdown(&markup, deadline());
        assert!(
            started.elapsed() < LINEAR_TIME,
            "{what}: {:?} for {} bytes",
            started.elapsed(),
            markup.len()
        );
        assert!(written.len() <= markdown_bound(markup.len()), "{what}");
    }
    let written = jira_to_markdown("*a *b* c* and _d_ [x|https://x.y] {{e}}", deadline());
    assert_eq!(
        written, "**a \\*b** c\\* and *d* [x](<https://x.y>) ` e `",
        "marks that close are kept"
    );
}

/// An ADF document of one table whose first row has `width` cells and whose other
/// `width` rows have one.
fn wide_adf_table(width: usize) -> String {
    let cell = |text: String| json!({"type": "tableCell", "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]});
    let mut rows = vec![
        json!({"type": "tableRow", "content": (0..width).map(|at| cell(format!("c{at}"))).collect::<Vec<_>>()}),
    ];
    rows.extend(
        (0..width).map(|at| json!({"type": "tableRow", "content": [cell(format!("r{at}"))]})),
    );
    json!({"type": "doc", "content": [{"type": "table", "content": rows}]}).to_string()
}

#[test]
fn a_wide_table_is_written_without_filling_out_its_rows() {
    let json = wide_adf_table(2_500);
    let text: RichText = serde_json::from_str(&json).expect("an ADF document");
    let written = text.to_markdown(deadline()).expect("converted");
    assert!(
        written.len() <= json.len(),
        "{} bytes of Markdown of {} of JSON",
        written.len(),
        json.len()
    );
    assert!(
        written.starts_with("c0 \\| c1 \\| c2"),
        "{}",
        &written[..40]
    );
    assert!(written.ends_with("r2499"), "the rows of one cell are kept");
    let narrow: RichText = serde_json::from_str(&wide_adf_table(3)).expect("an ADF document");
    assert_eq!(
        narrow.to_markdown(deadline()).expect("converted"),
        "| c0 | c1 | c2 |\n| --- | --- | --- |\n| r0 |\n| r1 |\n| r2 |",
        "of a table a body holds, the header row is filled out (Markdown fills the others)"
    );
}

fn small_limits() -> TrackerLimits {
    TrackerLimits {
        issues: 5,
        items: 10,
        comments: 10,
        ..limits()
    }
}

fn refusal(format: ImportFormat, text: &str, limits: &TrackerLimits) -> String {
    let error = convert_export(format, text.as_bytes(), limits).expect_err(text);
    assert_eq!(error.kind(), ErrorKind::PayloadTooLarge, "{error}");
    error.to_string()
}

#[test]
fn json_lists_are_refused_as_they_pass_their_limits() {
    let limits = small_limits();
    // Issues of no number would be refused as no export, after all were read.
    let issues = format!("[{}{{}}]", "{},".repeat(5));
    assert!(refusal(ImportFormat::Github, &issues, &limits).contains("more than 5 issues"));
    let labels = format!(
        "[{{\"number\": 1, \"labels\": [{}{{}}]}}]",
        "{},".repeat(10)
    );
    assert!(refusal(ImportFormat::Github, &labels, &limits).contains("more than 10 items"));
    // Custom fields other than the start day and the epic link are passed over: they
    // are not held, nor counted.
    let fields: Vec<String> = (0..11)
        .map(|at| format!("\"customfield_{at}\": \"v\""))
        .collect();
    let fields = fields.join(", ");
    let search = format!(
        "{{\"issues\": [{{\"key\": \"K-1\", \"fields\": {{{fields}}}}}], \"names\": {{{fields}}}}}"
    );
    convert_export(ImportFormat::Jira, search.as_bytes(), &limits).expect("no list passes");
    let issues = format!("[{}{{}}]", "{},".repeat(10_000));
    assert!(refusal(ImportFormat::Github, &issues, &super::limits()).contains("10000 issues"));
}

#[test]
fn csv_comments_are_refused_as_they_are_read() {
    // Eleven comments, then a row of more columns than are read: the comments are
    // refused before that row is reached.
    let mut csv = String::from("Issue key,Summary,Comment,Comment,Comment,Comment\n");
    for at in 0..3 {
        writeln!(csv, "K-{at},Issue {at},a,b,c,d").expect("a String takes any text");
    }
    csv.push_str(&"x,".repeat(2_001));
    csv.push('\n');
    assert!(refusal(ImportFormat::Jira, &csv, &small_limits()).contains("10 comments"));
}

#[test]
fn a_conversion_past_its_deadline_is_refused() {
    let limits = TrackerLimits {
        deadline: Deadline::after(Duration::ZERO),
        ..limits()
    };
    for (format, text) in [
        (ImportFormat::Jira, "Issue key,Summary\nK-1,One\n"),
        (
            ImportFormat::Github,
            "[{\"number\": 1, \"title\": \"One\"}]",
        ),
        (
            ImportFormat::Linear,
            "[{\"identifier\": \"L-1\", \"title\": \"One\"}]",
        ),
    ] {
        let error = convert_export(format, text.as_bytes(), &limits).expect_err(text);
        assert_eq!(error.kind(), ErrorKind::BadRequest, "{error}");
        assert!(error.to_string().contains("parse timeout"), "{error}");
    }
}

#[test]
fn predecessors_are_held_to_their_limit_as_they_are_gathered() {
    let mut issues: Vec<Issue> = (0..100_000)
        .map(|at| Issue {
            key: format!("K-{at}"),
            blocks: vec!["K-0".to_owned()],
            ..Issue::default()
        })
        .collect();
    issues[0].blocks.clear();
    let keys = Keys::of(&issues);
    let mut summary = ImportSummary::new(ImportFormat::Jira);
    let started = Instant::now();
    let before = predecessors(&issues, &keys, &mut summary);
    assert!(started.elapsed() < LINEAR_TIME, "{:?}", started.elapsed());
    assert_eq!(
        before[0],
        (1..=fvoci_model::RELATION_LIMIT).collect::<Vec<_>>()
    );
    let truncated = summary
        .warnings
        .iter()
        .filter(|warning| warning.code == ImportWarningCode::ContentTruncated)
        .count();
    assert_eq!(truncated, 1, "{:?}", summary.warnings);
}

#[test]
fn an_issue_is_found_by_its_key_and_its_card_by_the_key_in_its_title() {
    let issues = json!([
        {"number": 412, "title": "Crash", "type": {"name": "x".repeat(150)}},
        {"number": 413, "title": "#413 Fix"},
    ]);
    let archive = convert(ImportFormat::Github, &issues.to_string());
    let titles: Vec<&str> = archive.containers[0]
        .blocks
        .iter()
        .map(|block| block.title.as_str())
        .filter(|title| title.starts_with('#'))
        .collect();
    assert_eq!(titles, ["#412 Crash", "#413 Fix"]);
    assert!(
        archive
            .summary
            .warnings
            .iter()
            .any(|warning| warning.reason.contains("numbered anew")),
        "{:?}",
        archive.summary.warnings
    );
    // A type longer than an option's label keeps its card's value.
    let kind = property(&archive, "Type");
    assert!(value(card(&archive, "Crash"), kind).is_some());
}

#[test]
fn jira_fields_are_named_by_names_and_linear_issues_by_their_ids() {
    let search = json!({
        "names": {"customfield_10014": "Story Points"},
        "issues": [
            {"key": "K-1", "id": "42", "fields": {"summary": "Forty-two"}},
            {"key": "K-2", "id": "43", "fields": {"summary": "Pointed", "customfield_10014": "42"}},
        ]
    });
    let archive = convert(ImportFormat::Jira, &search.to_string());
    assert_eq!(
        card(&archive, "Pointed").parent_id,
        "",
        "a field `names` calls Story Points is no epic link"
    );
    let linear = json!([
        {"identifier": "ENG-1", "id": "uuid-1", "title": "Parent"},
        {"identifier": "ENG-2", "title": "Child", "parent": {"id": "uuid-1"},
            "inverseRelations": [{"type": "blocks", "issue": {"id": "uuid-1"}}]},
    ]);
    let archive = convert(ImportFormat::Linear, &linear.to_string());
    let parent = card(&archive, "Parent");
    let child = card(&archive, "Child");
    assert_eq!(child.parent_id, parent.id);
    let relation = property(&archive, "Blocked by");
    assert_eq!(super::predecessors(child, relation), [parent.id.as_str()]);
}

/// How much heap converting a text may take, at most, as times the bytes it may be
/// written as ([`markdown_bound`]): the Markdown (and the room it grows into), the tree of
/// what the text shows, and the plain text it falls back to.
const HEAP_PER_BOUND: usize = 3;

/// Converts the ADF document `json`, and the most heap that took.
fn converted_adf(json: &str) -> (String, usize) {
    let text: RichText = serde_json::from_str(json).expect("an ADF document");
    let (written, peak) = peak_of(|| text.to_markdown(deadline()).expect("converted"));
    assert!(
        peak <= HEAP_PER_BOUND * markdown_bound(json.len()),
        "{peak} bytes of heap to convert {} bytes of JSON",
        json.len()
    );
    (written, peak)
}

fn text_cell(text: &str) -> serde_json::Value {
    json!({"type": "tableCell", "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]})
}

#[test]
fn a_table_of_rows_without_cells_is_written_without_them() {
    // A row of twenty cells, then 200,000 rows that are a bare `0`.
    let header = json!({"type": "tableRow", "content": (0..20).map(|at| text_cell(&format!("c{at}"))).collect::<Vec<_>>()});
    let json = format!(
        "{{\"type\": \"doc\", \"content\": [{{\"type\": \"table\", \"content\": [{header}{}]}}]}}",
        ",0".repeat(200_000)
    );
    let (written, peak) = converted_adf(&json);
    assert!(
        peak <= json.len(),
        "{peak} bytes of heap for {} of JSON",
        json.len()
    );
    assert!(
        written.starts_with("| c0 | c1 |") && written.ends_with("| --- |"),
        "the table, its rows without cells left out: {}",
        &written[..written.len().min(200)]
    );
}

#[test]
fn nested_tables_are_written_flat_in_their_cells_each_pipe_escaped_once() {
    // Eight tables, each in a cell of the one around it under a row of twenty cells; the
    // innermost holds 2,000 rows of one cell `a|b`.
    let mut table = json!({"type": "table", "content": (0..2_000).map(|_| json!({"type": "tableRow", "content": [text_cell("a|b")]})).collect::<Vec<_>>()});
    for _ in 1..8 {
        let header = json!({"type": "tableRow", "content": (0..20).map(|at| text_cell(&format!("h{at}"))).collect::<Vec<_>>()});
        let inner =
            json!({"type": "tableRow", "content": [{"type": "tableCell", "content": [table]}]});
        table = json!({"type": "table", "content": [header, inner]});
    }
    let json = json!({"type": "doc", "content": [table]}).to_string();
    let (written, _) = converted_adf(&json);
    assert!(written.len() <= json.len() / 4, "{} bytes", written.len());
    assert!(written.starts_with("| h0 | h1 |"), "{}", &written[..80]);
    assert!(
        written.contains(" h19 a\\|b a\\|b "),
        "the innermost rows, on the line of their cell"
    );
    assert!(!written.contains("\\\\|"), "a `|` escaped more than once");
}

#[test]
fn nodes_that_show_nothing_are_not_held() {
    // 200,000 objects of no node, then one text.
    let json = format!(
        "{{\"type\": \"doc\", \"content\": [{}{{\"type\": \"paragraph\", \"content\": [{{\"type\": \"text\", \"text\": \"kept\"}}]}}]}}",
        "{\"a\": 0},".repeat(200_000)
    );
    let (written, peak) = converted_adf(&json);
    assert_eq!(written, "kept");
    assert!(
        peak <= json.len(),
        "{peak} bytes of heap for {} of JSON",
        json.len()
    );
}

#[test]
fn code_in_quotes_is_given_up_as_soon_as_it_passes_its_bound() {
    // Thirty quotes around a code block of 200,000 lines: each line would take sixty
    // bytes of `> `, twenty times its JSON.
    let mut node =
        json!({"type": "codeBlock", "content": [{"type": "text", "text": "x\n".repeat(200_000)}]});
    for _ in 0..30 {
        node = json!({"type": "blockquote", "content": [node]});
    }
    let json = json!({"type": "doc", "content": [node]}).to_string();
    let (written, _) = converted_adf(&json);
    assert!(
        written.len() <= markdown_bound(json.len()) && written.starts_with("x\\\nx"),
        "the text alone: {}",
        &written[..40]
    );
}

#[test]
fn a_code_block_of_markup_is_given_up_before_it_passes_its_bound() {
    // Every panel open, then a code block of a million lines: each would take twelve
    // bytes of `> `, thirteen times its markup. It is given up as its lines are read,
    // before any is written.
    let markup = format!(
        "{{info}}{{note}}{{warning}}{{tip}}{{panel}}{{quote}}\n{{code}}\n{}",
        "\n".repeat(1_000_000)
    );
    let (written, peak) = peak_of(|| jira_to_markdown(&markup, deadline()));
    assert!(
        peak <= 2 * markup.len(),
        "{peak} bytes of heap for {} of markup",
        markup.len()
    );
    assert!(written.len() <= markdown_bound(markup.len()));
    let written = jira_to_markdown("{code:java}int x = 1;{code} then the fix", deadline());
    assert!(
        written.ends_with("```\n\nthen the fix"),
        "what follows the tag that closes code is kept: {written}"
    );
}

#[test]
fn csv_lists_are_cut_per_row_and_counted_over_the_export() {
    let words = |count: usize| vec!["a"; count].join(" ");
    let csv = format!(
        "Issue key,Summary,Labels,Labels\nK-1,One,{},{}\n",
        words(ROW_ITEMS),
        words(5)
    );
    let archive = convert(ImportFormat::Jira, &csv);
    assert!(
        archive
            .summary
            .skipped
            .iter()
            .any(|entry| entry.item == "K-1" && entry.reason.contains("labels past the first")),
        "{:?}",
        archive.summary.skipped
    );
    // Eleven labels over two rows, past the ten items of the export.
    let csv = format!(
        "Issue key,Summary,Labels\nK-1,One,{}\nK-2,Two,{}\n",
        words(6),
        words(5)
    );
    assert!(refusal(ImportFormat::Jira, &csv, &small_limits()).contains("more than 10 items"));
    let csv = format!("Task ID,Name,Tags\n1,One,\"{}\"\n", ["t"; 11].join(","));
    assert!(refusal(ImportFormat::Asana, &csv, &small_limits()).contains("more than 10 items"));
}
