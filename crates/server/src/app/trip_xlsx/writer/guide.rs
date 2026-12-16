//! The `00_안내` help sheet of a trip workbook, structured as a clean 2-column table.

use super::styles::Style;
use super::{Cell, StyledCell, StyledRow, StyledSheet};

/// The sheet of help, which the importer does not read.
pub(in super::super) const GUIDE_SHEET: &str = "00_안내";

/// Column widths (characters) for `00_안내`: wide enough for bold Column A labels and
/// single-line desktop instructions without horizontal clipping.
const GUIDE_WIDTHS: [u16; 2] = [28, 108];

/// Row height for the merged title row (`A1:B1`).
const TITLE_ROW_HEIGHT: u16 = 28;

/// Row height for the table header row (`A2:B2`).
const HEADER_ROW_HEIGHT: u16 = 24;

/// Row height (points) for each wrapped guidance row, leaving room for two wrapped lines
/// without vertical clipping across desktop spreadsheets and the viewer.
const GUIDE_ROW_HEIGHT: u16 = 34;

/// Title banner shown in merged `A1:B1`.
const GUIDE_TITLE: &str = "FVOCI 여행 양식 · FVOCI trip workbook";

/// Table headers shown in `A2` and `B2`.
const GUIDE_HEADER: (&str, &str) = (
    "항목 · Section",
    "작성 방법 (가져오기는 이 시트를 읽지 않습니다 · Importing never reads this sheet)",
);

/// Korean guide rows (`(section label, 1-sentence instruction <= 105 display columns)`).
const KOREAN_GUIDE_ROWS: [(&str, &str); 7] = [
    (
        "1_일정_노트 (노트 시작)",
        "첫 칸(구분/날짜)에 개요, 날짜(2026-07-10), Day, 후보를 쓰면 새 노트가 시작되고 셋째 칸이 제목입니다.",
    ),
    (
        "1_일정_노트 (노트 줄)",
        "첫 칸을 비운 줄은 노트의 한 줄입니다: 시각(09:00), 장소 또는 내용, 지도 링크/좌표, 체크(Y/N), 메모.",
    ),
    (
        "2_경비_정산 (구성)",
        "설정(여행 이름·시작일·종료일·기준/여행 통화·환율 JPY=9.1·예산(기준 통화)), 동행자, 경비 순입니다.",
    ),
    (
        "2_경비_정산 (금액·분담)",
        "금액은 통화 단위(12.50), 결제자·분담 상세는 동행자 이름으로 씁니다(균등 'A; B', 금액 지정 'A=10; B=5').",
    ),
    (
        "빈칸 규칙: 공통",
        "빈 줄과 구조화 칸(날짜·통화·분류·결제자·분담·지도·체크)의 '-'는 비워 둔 것으로 처리합니다.",
    ),
    (
        "빈칸 규칙: 날짜·덮어쓰기",
        "새 여행은 빈 시작·종료일을 일정 날짜에서 추론합니다. 덮어쓰기는 빈칸/'-'로 비우고 행을 빼면 유지합니다.",
    ),
    (
        "빈칸 규칙: 경비 기본값",
        "경비의 날짜·통화·분류·분담은 비워 둘 수 있고, 내역을 비우면 분류·메모로 채워 안내합니다.",
    ),
];

/// English guide rows (`(section label, 1-sentence instruction <= 105 display columns)`).
const ENGLISH_GUIDE_ROWS: [(&str, &str); 6] = [
    (
        "1_일정_노트 (Notes)",
        "First cell 개요/overview, YYYY-MM-DD, Day, or 후보/Plan B starts a note; third cell is its title.",
    ),
    (
        "1_일정_노트 (Lines)",
        "Rows below with an empty first cell add lines: time, place/text, map URL or lat,lng, check (Y/N), memo.",
    ),
    (
        "2_경비_정산 (Money)",
        "Settings first, travelers under '동행자', expenses under '날짜 | 내역 | …'; amounts in currency units.",
    ),
    (
        "Blank cells: general",
        "Empty rows and '-' in date/currency/category/payer/split/map/check cells act as blank.",
    ),
    (
        "Blank cells: dates",
        "New trips infer blank dates from notes; on replace, blank/'-' clears a row and omitting keeps it.",
    ),
    (
        "Blank cells: expenses",
        "Expense date/currency/category/split use defaults; a blank title uses category or memo with a notice.",
    ),
];

fn guide_row(section: &str, detail: &str) -> StyledRow {
    StyledRow {
        cells: vec![
            StyledCell::new(Cell::text(section), Style::Header),
            StyledCell::new(Cell::text(detail), Style::Wrap),
        ],
        height: Some(GUIDE_ROW_HEIGHT),
    }
}

/// Builds the styled `00_안내` guide sheet.
pub(super) fn guide_sheet() -> StyledSheet {
    let mut rows = Vec::with_capacity(KOREAN_GUIDE_ROWS.len() + ENGLISH_GUIDE_ROWS.len() + 3);
    rows.push(StyledRow {
        cells: vec![StyledCell::new(Cell::text(GUIDE_TITLE), Style::Title)],
        height: Some(TITLE_ROW_HEIGHT),
    });
    rows.push(StyledRow {
        cells: vec![
            StyledCell::new(Cell::text(GUIDE_HEADER.0), Style::Header),
            StyledCell::new(Cell::text(GUIDE_HEADER.1), Style::Header),
        ],
        height: Some(HEADER_ROW_HEIGHT),
    });
    for (section, detail) in KOREAN_GUIDE_ROWS {
        rows.push(guide_row(section, detail));
    }
    rows.push(StyledRow::default());
    for (section, detail) in ENGLISH_GUIDE_ROWS {
        rows.push(guide_row(section, detail));
    }
    StyledSheet {
        name: GUIDE_SHEET.to_owned(),
        widths: GUIDE_WIDTHS.to_vec(),
        rows,
        merges: vec!["A1:B1".to_owned()],
    }
}
