//! The sheet of notes (`1_일정_노트`): a row whose first column names a section (`개요`,
//! a date, `Day`, `후보`) starts a note and gives its title; each row under it is a line
//! of the note — its time, place or text, map link or coordinates, check and memo.
//!
//! A line is written into a note's body as the editor writes it: a time first
//! (`09:00 `), the text (a link to the map link, if one is given), coordinates as code
//! after a space, and a memo in italics after ` — `; a checked or unchecked row is an
//! item of a checklist. The export reads a line back the same way, so a sheet read and
//! written again is the same sheet.

use fvoci_model::{Body, BodyNode, NewTripNote, TripList, TripNote, TripNoteSeed, TripSectionKind};
use serde_json::{Value, json};

use super::ooxml::{ParsedSheet, XlsxCell, parse_cell_date, parse_cell_time};
use super::writer::{Cell, unescape_formula};
use super::{Warnings, cell_at, find_col, header_map, is_blank_placeholder, text_at};

/// The sheet's name.
pub(super) const SHEET_NAME: &str = "1_일정_노트";

/// The sheet's header.
pub(super) const HEADER: [&str; 6] = [
    "구분/날짜",
    "시각",
    "장소 또는 내용",
    "지도 링크/좌표",
    "체크(Y/N)",
    "메모",
];

/// What separates a line's memo from the rest of it.
const MEMO_SEPARATOR: &str = " — ";

/// The notes a sheet gives, with the number of lines written into them.
#[derive(Debug, Default)]
pub(super) struct SheetNotes {
    pub(super) notes: Vec<TripNoteSeed>,
    pub(super) lines: usize,
    /// Why the lines of the first note that has them could not be its body: such a note
    /// has none, which over a trip's note would empty it.
    pub(super) unreadable: Option<String>,
}

/// A note being read: its seed and its lines, as the body's blocks.
struct Reading {
    seed: TripNoteSeed,
    lines: Vec<(Option<bool>, Vec<BodyNode>)>,
}

/// The columns of the sheet, by its header, or in their places.
struct Columns {
    section: Option<usize>,
    time: Option<usize>,
    content: Option<usize>,
    map: Option<usize>,
    check: Option<usize>,
    memo: Option<usize>,
}

impl Columns {
    fn of(header: &[XlsxCell]) -> Self {
        let h = header_map(header);
        Self {
            section: find_col(&h, &["구분/날짜", "구분", "날짜", "section", "date", "day"])
                .or(Some(0)),
            time: find_col(&h, &["시각", "시간", "time"]).or(Some(1)),
            content: find_col(
                &h,
                &["장소 또는 내용", "장소", "내용", "place", "content", "text"],
            )
            .or(Some(2)),
            map: find_col(
                &h,
                &[
                    "지도 링크/좌표",
                    "지도",
                    "좌표",
                    "링크",
                    "map",
                    "link",
                    "coord",
                ],
            )
            .or(Some(3)),
            check: find_col(&h, &["체크(y/n)", "체크", "완료", "check", "done"]).or(Some(4)),
            memo: find_col(&h, &["메모", "비고", "memo", "note"]).or(Some(5)),
        }
    }
}

/// The section and day a note's first cell names: `개요` or `overview`, `후보` or
/// `Plan B`, a date, or any other text (`Day 3`) for a day without a date.
fn section_of(cell: &XlsxCell) -> (TripSectionKind, Option<String>) {
    let key = cell.text.trim().to_lowercase();
    if key.starts_with("개요") || key.starts_with("overview") {
        return (TripSectionKind::Overview, None);
    }
    let squeezed: String = key.chars().filter(|ch| ch.is_alphanumeric()).collect();
    if key.starts_with("후보") || squeezed.starts_with("planb") {
        return (TripSectionKind::PlanB, None);
    }
    (TripSectionKind::Day, parse_cell_date(cell))
}

/// What a check cell says: checked, unchecked, or no checklist item.
fn check_of(raw: &str) -> Option<bool> {
    if is_blank_placeholder(raw) {
        return None;
    }
    match raw.trim().to_lowercase().as_str() {
        "y" | "yes" | "o" | "v" | "✓" | "✔" | "☑" | "☒" | "✅" | "[x]" | "true" | "1" | "done"
        | "checked" | "완료" | "예" => Some(true),
        "n" | "no" | "x" | "✗" | "✘" | "☐" | "[]" | "[ ]" | "false" | "0" | "미완료" | "아니오" => {
            Some(false)
        }
        _ => None,
    }
}

/// Whether `text` is a web link.
fn is_web_link(text: &str) -> bool {
    let lower = text.trim_start().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

fn text_node(text: &str, mark: Option<Value>) -> Value {
    match mark {
        Some(mark) => json!({ "type": "text", "text": text, "marks": [mark] }),
        None => json!({ "type": "text", "text": text }),
    }
}

/// The inline content of a line of `time`, `content`, `map` and `memo`, as the module
/// says; empty for a line of nothing.
fn line_content(time: &str, content: &str, map: &str, memo: &str) -> Vec<BodyNode> {
    let mut nodes = Vec::new();
    let mut plain = String::new();
    let link = is_web_link(map).then(|| map.trim());
    let shown = if content.is_empty() {
        link.unwrap_or("")
    } else {
        content
    };
    if !time.is_empty() {
        plain.push_str(time);
        if !shown.is_empty() || !map.is_empty() {
            plain.push(' ');
        }
    }
    if let Some(href) = link {
        if !plain.is_empty() {
            nodes.push(text_node(&std::mem::take(&mut plain), None));
        }
        let mark = json!({ "type": "link", "attrs": { "href": href } });
        nodes.push(text_node(shown, Some(mark)));
    } else {
        plain.push_str(shown);
        if !map.is_empty() {
            if !plain.is_empty() {
                plain.push(' ');
            }
            nodes.push(text_node(&std::mem::take(&mut plain), None));
            nodes.push(text_node(map, Some(json!({ "type": "code" }))));
        }
    }
    if !memo.is_empty() {
        plain.push_str(MEMO_SEPARATOR);
        nodes.push(text_node(&std::mem::take(&mut plain), None));
        nodes.push(text_node(memo, Some(json!({ "type": "italic" }))));
    }
    if !plain.is_empty() {
        nodes.push(text_node(&plain, None));
    }
    nodes.retain(|node| node["text"].as_str().is_some_and(|text| !text.is_empty()));
    nodes.into_iter().map(BodyNode).collect()
}

/// A note's body of its lines: checked or unchecked lines next to each other are one
/// checklist.
fn body_of(lines: Vec<(Option<bool>, Vec<BodyNode>)>) -> Value {
    let paragraph = |content: Vec<BodyNode>| {
        if content.is_empty() {
            json!({ "type": "paragraph" })
        } else {
            json!({ "type": "paragraph", "content": content })
        }
    };
    let mut blocks: Vec<Value> = Vec::new();
    for (check, content) in lines {
        let Some(checked) = check else {
            blocks.push(paragraph(content));
            continue;
        };
        let item = json!({
            "type": "taskItem",
            "attrs": { "checked": checked },
            "content": [paragraph(content)],
        });
        match blocks.last_mut() {
            Some(last) if last["type"] == "taskList" => {
                if let Some(items) = last["content"].as_array_mut() {
                    items.push(item);
                }
            }
            _ => blocks.push(json!({ "type": "taskList", "content": [item] })),
        }
    }
    json!({ "type": "doc", "content": blocks })
}

/// The title a note without one takes: a day keeps none, for each reader's language
/// names it.
fn default_title(section: TripSectionKind) -> String {
    match section {
        TripSectionKind::Overview => "개요".to_owned(),
        TripSectionKind::PlanB => "후보 (Plan B)".to_owned(),
        TripSectionKind::Day => String::new(),
    }
}

/// Ends the note being read: its lines are its body, refused with a warning if it is
/// larger than a body may be.
fn finish(reading: Reading, out: &mut SheetNotes, w: &mut Warnings) {
    let mut seed = reading.seed;
    if !reading.lines.is_empty() {
        let count = reading.lines.len();
        match serde_json::from_value::<Body>(body_of(reading.lines)) {
            Ok(body) => {
                seed.body = Some(body);
                out.lines += count;
            }
            Err(err) => {
                let why = format!("{SHEET_NAME} {}: lines skipped ({err})", seed.title);
                out.unreadable.get_or_insert_with(|| why.clone());
                w.push(why);
            }
        }
    }
    out.notes.push(seed);
}

/// Reads the sheet of notes.
pub(super) fn import_notes(sheet: &ParsedSheet, w: &mut Warnings) -> SheetNotes {
    let mut out = SheetNotes::default();
    let Some((header, data)) = sheet.rows.split_first() else {
        return out;
    };
    let cols = Columns::of(header);
    let mut reading: Option<Reading> = None;
    let mut skipping = false;
    for (index, row) in data.iter().enumerate() {
        let at = |col| cell_at(row, col);
        if let Some(cell) =
            at(cols.section).filter(|cell| !is_blank_placeholder(unescape_formula(&cell.text)))
        {
            if let Some(done) = reading.take() {
                finish(done, &mut out, w);
            }
            let (section, day) = section_of(cell);
            let title = text_at(row, cols.content);
            let new = NewTripNote {
                title: if title.trim().is_empty() {
                    default_title(section)
                } else {
                    title
                },
                section_kind: Some(section),
                day_date: day,
                after: None,
            };
            skipping = !w.admit(
                sheet,
                index + 1,
                TripList::Notes,
                out.notes.len(),
                new.check_request(),
            );
            if !skipping {
                reading = Some(Reading {
                    seed: TripNoteSeed {
                        title: new.title,
                        section_kind: section,
                        day_date: new.day_date,
                        body: None,
                    },
                    lines: Vec::new(),
                });
            }
            continue;
        }
        let time = at(cols.time).and_then(parse_cell_time).unwrap_or_default();
        let content = text_at(row, cols.content);
        let link_of = |col| {
            at(col)
                .and_then(|cell| cell.hyperlink.as_deref())
                .filter(|link| is_web_link(link))
                .map(str::to_owned)
        };
        let map = link_of(cols.map)
            .or_else(|| Some(text_at(row, cols.map)).filter(|text| !is_blank_placeholder(text)))
            .or_else(|| link_of(cols.content))
            .unwrap_or_default();
        let memo = text_at(row, cols.memo);
        let check = check_of(&text_at(row, cols.check));
        let nodes = line_content(&time, content.trim(), map.trim(), memo.trim());
        if nodes.is_empty() {
            continue;
        }
        match reading.as_mut() {
            Some(note) => note.lines.push((check, nodes)),
            None if skipping => {}
            None => w.push(format!(
                "{SHEET_NAME} row {}: skipped (no note above it)",
                index + 2
            )),
        }
    }
    if let Some(done) = reading {
        finish(done, &mut out, w);
    }
    out
}

/// One run of a line's text, with the marks the sheet reads.
struct Run {
    text: String,
    href: Option<String>,
    code: bool,
    italic: bool,
}

fn run_of(node: &Value) -> Option<Run> {
    let text = match node["type"].as_str()? {
        "text" => node["text"].as_str()?.to_owned(),
        "hardBreak" => " ".to_owned(),
        "mention" => format!("@{}", node["attrs"]["label"].as_str().unwrap_or_default()),
        _ => return None,
    };
    let marks = node["marks"].as_array().map_or_default(Vec::as_slice);
    let has = |name: &str| marks.iter().any(|mark| mark["type"] == name);
    let href = marks
        .iter()
        .find(|mark| mark["type"] == "link")
        .and_then(|mark| mark["attrs"]["href"].as_str())
        .filter(|href| is_web_link(href))
        .map(str::to_owned);
    Some(Run {
        text,
        href,
        code: has("code"),
        italic: has("italic"),
    })
}

/// The time a line starts with (`H:MM` or `HH:MM`, `0:00`..=`23:59`, then a space or nothing), and the rest.
fn split_time(text: &str) -> (&str, &str) {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let clock_end = digits + 3;
    let is_clock = (1..=2).contains(&digits)
        && text.as_bytes().get(digits) == Some(&b':')
        && text
            .get(..digits)
            .and_then(|hh| hh.parse::<u32>().ok())
            .is_some_and(|hh| hh < 24)
        && text
            .get(digits + 1..clock_end)
            .filter(|mm| mm.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|mm| mm.parse::<u32>().ok())
            .is_some_and(|mm| mm < 60)
        && text[clock_end..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace);
    if is_clock {
        (&text[..clock_end], text[clock_end..].trim_start())
    } else {
        ("", text)
    }
}

/// The cells of one line of a body: time, content, map link or coordinates, memo.
fn line_cells(nodes: &[Value]) -> [String; 4] {
    let mut runs: Vec<Run> = nodes.iter().filter_map(run_of).collect();
    let mut memo = String::new();
    let before_memo = runs.len().checked_sub(2).map(|at| &runs[at]);
    if runs
        .last()
        .is_some_and(|run| run.italic && !run.code && run.href.is_none())
        && before_memo.is_some_and(|run| run.text.ends_with(MEMO_SEPARATOR))
        && let Some(last) = runs.pop()
        && let Some(prev) = runs.last_mut()
    {
        memo = last.text;
        prev.text.truncate(prev.text.len() - MEMO_SEPARATOR.len());
        if prev.text.is_empty() {
            runs.pop();
        }
    }
    let mut map = String::new();
    if runs
        .last()
        .is_some_and(|run| run.code && run.href.is_none())
        && let Some(last) = runs.pop()
    {
        map = last.text;
        if let Some(prev) = runs.last_mut()
            && prev.text.ends_with(' ')
        {
            prev.text.pop();
        }
    }
    if map.is_empty()
        && let Some(href) = runs.iter().find_map(|run| run.href.clone())
    {
        map = href;
    }
    let plain: String = runs.iter().map(|run| run.text.as_str()).collect();
    let (time, rest) = split_time(&plain);
    let content = if rest == map {
        String::new()
    } else {
        rest.to_owned()
    };
    [time.to_owned(), content, map, memo]
}

/// Pushes the rows of the lines below `node`: each block of text a row, checked or not
/// if it is the first of a checklist's item.
fn push_line_rows(node: &Value, check: Option<bool>, rows: &mut Vec<Vec<Cell>>) {
    let kind = node["type"].as_str().unwrap_or_default();
    let children = node["content"].as_array().map_or_default(Vec::as_slice);
    if fvoci_model::TRIP_NOTE_LINE_TYPES.contains(&kind) {
        let [time, content, map, memo] = line_cells(children);
        if time.is_empty() && content.is_empty() && map.is_empty() && memo.is_empty() {
            return;
        }
        let check = check.map_or(Cell::Empty, |done| Cell::text(if done { "Y" } else { "N" }));
        rows.push(vec![
            Cell::Empty,
            Cell::text(time),
            Cell::text(content),
            Cell::text(map),
            check,
            Cell::text(memo),
        ]);
        return;
    }
    let mut first = if kind == "taskItem" {
        Some(node["attrs"]["checked"] == true)
    } else {
        check
    };
    for child in children {
        push_line_rows(child, first.take(), rows);
    }
}

/// The first cell of a note's row: its section, or its day's date.
fn section_cell(note: &TripNote) -> String {
    match note.section_kind {
        TripSectionKind::Overview => "개요".to_owned(),
        TripSectionKind::PlanB => "후보".to_owned(),
        TripSectionKind::Day => note.day_date.clone().unwrap_or_else(|| "Day".to_owned()),
    }
}

/// The rows of the sheet of `notes`, header first.
pub(super) fn export_rows(notes: &[TripNote]) -> Vec<Vec<Cell>> {
    let mut rows = vec![HEADER.iter().map(|title| Cell::text(*title)).collect()];
    for note in notes {
        rows.push(vec![
            Cell::text(section_cell(note)),
            Cell::Empty,
            Cell::text(note.title.clone()),
        ]);
        if let Some(body) = &note.body {
            push_line_rows(&body.document().0, None, &mut rows);
        }
    }
    rows
}
