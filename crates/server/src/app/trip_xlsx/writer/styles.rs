//! OOXML styles part (`xl/styles.xml`), cell style indices, and header row styling.

use super::super::money_rows;
use super::{Cell, StyledCell, StyledRow};

/// Row height for table headers on `1_일정_노트` and `2_경비_정산`.
const HEADER_ROW_HEIGHT: u16 = 24;

/// Settings header row on `2_경비_정산`.
const SETTINGS_HEADER: [&str; 2] = ["여행 설정", "값"];

/// Travelers header row on `2_경비_정산`.
const TRAVELER_HEADER: [&str; 4] = ["동행자", "역할", "합류일", "종료일"];

/// Style index into `xl/styles.xml`'s `<cellXfs>` table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Style {
    /// Normal data cell (`s="0"`): 11pt `맑은 고딕`, vertically centered.
    #[default]
    Normal,
    /// Sheet title cell (`s="1"`): bold 13pt `맑은 고딕`, vertically centered.
    Title,
    /// Table header / section label cell (`s="2"`): bold 11pt, tinted fill, bottom border.
    Header,
    /// Wrapped guide text cell (`s="3"`): 11pt `맑은 고딕`, vertically centered, `wrapText="1"`.
    Wrap,
}

impl Style {
    /// Zero-based `<cellXfs>` index for `<c s="…">`.
    pub(super) const fn index(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::Title => 1,
            Self::Header => 2,
            Self::Wrap => 3,
        }
    }
}

/// Standard ECMA-376 `xl/styles.xml` defining fonts, fills, borders, and cell formats.
pub(super) const STYLES_XML: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n",
    "<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
    "<fonts count=\"3\">",
    "<font><sz val=\"11\"/><name val=\"맑은 고딕\"/></font>",
    "<font><b/><sz val=\"13\"/><name val=\"맑은 고딕\"/></font>",
    "<font><b/><sz val=\"11\"/><name val=\"맑은 고딕\"/></font>",
    "</fonts>",
    "<fills count=\"3\">",
    "<fill><patternFill patternType=\"none\"/></fill>",
    "<fill><patternFill patternType=\"gray125\"/></fill>",
    "<fill><patternFill patternType=\"solid\">",
    "<fgColor rgb=\"FFF3F4F6\"/><bgColor indexed=\"64\"/>",
    "</patternFill></fill>",
    "</fills>",
    "<borders count=\"2\">",
    "<border><left/><right/><top/><bottom/><diagonal/></border>",
    "<border><left/><right/><top/>",
    "<bottom style=\"thin\"><color rgb=\"FFD1D5DB\"/></bottom>",
    "<diagonal/></border>",
    "</borders>",
    "<cellStyleXfs count=\"1\">",
    "<xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/>",
    "</cellStyleXfs>",
    "<cellXfs count=\"4\">",
    "<xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyAlignment=\"1\">",
    "<alignment vertical=\"center\"/>",
    "</xf>",
    "<xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\" applyAlignment=\"1\">",
    "<alignment vertical=\"center\"/>",
    "</xf>",
    "<xf numFmtId=\"0\" fontId=\"2\" fillId=\"2\" borderId=\"1\" xfId=\"0\" applyFont=\"1\" applyFill=\"1\" applyBorder=\"1\" applyAlignment=\"1\">",
    "<alignment vertical=\"center\"/>",
    "</xf>",
    "<xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyAlignment=\"1\">",
    "<alignment vertical=\"center\" wrapText=\"1\"/>",
    "</xf>",
    "</cellXfs>",
    "<cellStyles count=\"1\">",
    "<cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/>",
    "</cellStyles>",
    "</styleSheet>",
);

pub(super) fn plain_row(cells: Vec<Cell>) -> StyledRow {
    StyledRow {
        cells: cells
            .into_iter()
            .map(|cell| StyledCell::new(cell, Style::Normal))
            .collect(),
        height: None,
    }
}

fn header_row(cells: Vec<Cell>) -> StyledRow {
    StyledRow {
        cells: cells
            .into_iter()
            .map(|cell| StyledCell::new(cell, Style::Header))
            .collect(),
        height: Some(HEADER_ROW_HEIGHT),
    }
}

fn row_matches_labels(row: &[Cell], labels: &[&str]) -> bool {
    row.len() == labels.len()
        && row
            .iter()
            .zip(labels)
            .all(|(cell, label)| matches!(cell, Cell::Text(text) if text == label))
}

/// Applies header styling to Row 1 of `1_일정_노트`.
pub(super) fn styled_notes_rows(rows: Vec<Vec<Cell>>) -> Vec<StyledRow> {
    rows.into_iter()
        .enumerate()
        .map(|(index, row)| {
            if index == 0 && !row.is_empty() {
                header_row(row)
            } else {
                plain_row(row)
            }
        })
        .collect()
}

/// Applies header styling to the settings, travelers, and expenses header rows of `2_경비_정산`.
pub(super) fn styled_money_rows(rows: Vec<Vec<Cell>>) -> Vec<StyledRow> {
    rows.into_iter()
        .map(|row| {
            let is_header = row_matches_labels(&row, &SETTINGS_HEADER)
                || row_matches_labels(&row, &TRAVELER_HEADER)
                || row_matches_labels(&row, &money_rows::EXPENSE_HEADER);
            if is_header {
                header_row(row)
            } else {
                plain_row(row)
            }
        })
        .collect()
}
