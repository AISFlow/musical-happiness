/**
 * Wording for structured spreadsheet import warnings, shared between the
 * board spreadsheet import dialog and the Migration Hub wizard.
 */
import { m } from '$lib/i18n/paraglide/messages.js';

import {
  columnLetters,
  isImportableType,
  type ImportableType,
  type SpreadsheetWarning,
} from './spreadsheet-import-types.ts';

/** The names of the kinds a column can become, as the card's property menu names them. */
const TYPE_NAMES: Record<ImportableType, () => string> = {
  text: m['PropertyType.Text'],
  number: m['PropertyType.Number'],
  select: m['PropertyType.Select'],
  multiSelect: m['PropertyType.MultiSelect'],
  date: m['PropertyType.Date'],
  checkbox: m['PropertyType.Checkbox'],
  url: m['PropertyType.Url'],
  email: m['PropertyType.Email'],
  phone: m['PropertyType.Phone'],
};

export function importableTypeName(type: ImportableType): string {
  return TYPE_NAMES[type]();
}

/** What a warning says, in the reader's words, of the values its code names. */
function warningWords(warning: SpreadsheetWarning): string {
  const count = warning.count ?? 0;
  const limit = warning.limit ?? 0;
  const name = warning.name ?? '';
  switch (warning.code) {
    case 'controlCharacters':
      return count === 1
        ? m.board_import_warning_controlCharacters_one()
        : m.board_import_warning_controlCharacters({ count });
    case 'headerMissing':
      return m.board_import_warning_headerMissing({ name });
    case 'headerRepeated':
      return m.board_import_warning_headerRepeated({ name });
    case 'titleCut':
      return m.board_import_warning_titleCut({ limit });
    case 'valueCut':
      return m.board_import_warning_valueCut({ name });
    case 'valueDropped':
      return m.board_import_warning_valueDropped({ name });
    case 'valueMismatch':
      return m.board_import_warning_valueMismatch({
        type:
          warning.propertyType && isImportableType(warning.propertyType)
            ? importableTypeName(warning.propertyType)
            : m['PropertyType.Unknown'](),
      });
    case 'optionLimit':
      return m.board_import_warning_optionLimit();
    case 'choicesDropped':
      return count === 1
        ? m.board_import_warning_choicesDropped_one({ limit })
        : m.board_import_warning_choicesDropped({ count, limit });
    case 'choiceCut':
      return m.board_import_warning_choiceCut({ limit });
    case 'formulaValue':
      return count === 1
        ? m.board_import_warning_formulaValue_one()
        : m.board_import_warning_formulaValue({ count });
    case 'sheetPassedOver':
      return m.board_import_warning_sheetPassedOver({ name });
    case 'bodyFilesDropped':
      return m.board_import_warning_bodyFilesDropped();
    case 'bodyDropped':
      return m.board_import_warning_bodyDropped();
    case 'more':
      return count === 1
        ? m.board_import_warning_more_one()
        : m.board_import_warning_more({ count });
    default:
      return m.board_import_warning_generic();
  }
}

/** A warning as the UI lists it: where it is (its row, and its column by its letters), then what. */
export function warningLine(warning: SpreadsheetWarning): string {
  const message = warningWords(warning);
  const { row, column } = warning;
  if (row === undefined) return message;
  if (column === undefined) return m.board_import_warning_row({ row, message });
  return m.board_import_warning_cell({ row, column: columnLetters(column), message });
}
