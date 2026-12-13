/**
 * What the spreadsheet import says of the rows it read, in the reader's words:
 * the server sends a code and its values (`SpreadsheetWarning`), never a
 * sentence, and every code is worded in Korean and in English.
 */
import { afterEach, describe, expect, it } from 'vitest';

import { warningLine } from '$lib/features/board-import/spreadsheet-mapping.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import type {
  SpreadsheetWarning,
  SpreadsheetWarningCode,
} from '$lib/state/spreadsheet-import-types.ts';

afterEach(() => {
  void setLocale('en', { reload: false });
});

/** One warning of every code, with the values the server sends with it. */
const EVERY: Record<SpreadsheetWarningCode, SpreadsheetWarning> = {
  controlCharacters: { code: 'controlCharacters', row: 2, count: 3 },
  headerMissing: { code: 'headerMissing', row: 1, column: 1, name: 'B' },
  headerRepeated: { code: 'headerRepeated', row: 1, column: 2, name: 'Name (2)' },
  titleCut: { code: 'titleCut', row: 4, limit: 255 },
  valueCut: { code: 'valueCut', row: 5, name: 'Notes' },
  valueDropped: { code: 'valueDropped', row: 5, name: 'Mail' },
  valueMismatch: { code: 'valueMismatch', row: 6, column: 27, propertyType: 'number' },
  optionLimit: { code: 'optionLimit', row: 7, column: 3 },
  choicesDropped: { code: 'choicesDropped', row: 8, column: 1, count: 2, limit: 20 },
  choiceCut: { code: 'choiceCut', row: 9, column: 2, limit: 200 },
  formulaValue: { code: 'formulaValue', count: 12 },
  sheetPassedOver: { code: 'sheetPassedOver', name: 'Archive' },
  bodyFilesDropped: { code: 'bodyFilesDropped', row: 10, column: 4 },
  bodyDropped: { code: 'bodyDropped', row: 11, column: 4 },
  more: { code: 'more', count: 7 },
};

const HANGUL = /[가-힣]/;

describe('warningLine', () => {
  it('words every code in both languages, with its place and its values', async () => {
    for (const warning of Object.values(EVERY)) {
      await setLocale('en', { reload: false });
      const english = warningLine(warning);
      await setLocale('ko', { reload: false });
      const korean = warningLine(warning);
      expect(english, warning.code).not.toMatch(HANGUL);
      expect(korean, warning.code).toMatch(HANGUL);
      for (const value of [warning.count, warning.limit, warning.name, warning.row]) {
        if (value === undefined) continue;
        expect(english, warning.code).toContain(String(value));
        expect(korean, warning.code).toContain(String(value));
      }
    }
  });

  it('names a cell by its row and its column letters, as the sheet does', async () => {
    expect(warningLine(EVERY.valueMismatch)).toBe(
      'Row 6, column AB: The value doesn’t fit this property type (Number), and was left out',
    );
    expect(warningLine({ code: 'valueMismatch', row: 2, column: 0, propertyType: 'email' })).toBe(
      'Row 2, column A: The value doesn’t fit this property type (Email), and was left out',
    );
    await setLocale('ko', { reload: false });
    expect(warningLine(EVERY.choicesDropped)).toBe(
      '8행 B열: 처음 20개를 넘는 선택지 2개를 뺐습니다',
    );
    expect(warningLine(EVERY.formulaValue)).toBe(
      '수식이 든 셀 12개는 통합 문서를 마지막으로 저장할 때의 값을 읽었습니다',
    );
  });

  it('uses singular English for count === 1 and falls back cleanly for unknown codes', async () => {
    expect(warningLine({ code: 'controlCharacters', row: 2, count: 1 })).toBe(
      'Row 2: 1 control character was taken out from this row on',
    );
    expect(warningLine({ code: 'choicesDropped', row: 3, column: 0, count: 1, limit: 20 })).toBe(
      'Row 3, column A: 1 choice past the first 20 was left out',
    );
    expect(warningLine({ code: 'formulaValue', count: 1 })).toBe(
      '1 cell holds a formula: the value it had when the workbook was last saved was read',
    );
    expect(warningLine({ code: 'more', count: 1 })).toBe('1 more note');

    const unknown = { code: 'futureCode' } as unknown as SpreadsheetWarning;
    expect(warningLine(unknown)).toBe('Some imported data was adjusted');
    await setLocale('ko', { reload: false });
    expect(warningLine(unknown)).toMatch(HANGUL);
  });
});
