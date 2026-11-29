/**
 * What a spreadsheet would run as a formula, as the export guards it: NFKC folds
 * `⁺`, `﹦`, `﹣`, `﹫` and the subscript digit `₊` to `+`, `=`, `-`, `@` and a number, so
 * the server's `board.csv` (`board_csv.rs`) and this file decide alike.
 */
import { describe, expect, it } from 'vitest';

import { csvCell } from '$lib/logic/csv.ts';

/** Whether the cell is written after an apostrophe, which is how a formula is guarded. */
function guarded(text: string): boolean {
  return csvCell(text).startsWith(`"'`);
}

describe('a CSV cell a spreadsheet would read as a formula', () => {
  it('is guarded in every form NFKC folds to a sign', () => {
    for (const text of ['⁺1+1', '﹦SUM(A1)', '﹣a', '﹫me', '₌2', '＝SUM(A1)']) {
      expect(guarded(text), JSON.stringify(text)).toBe(true);
    }
  });

  it('leaves a number alone, also one written in the sub- or superscripts', () => {
    for (const text of ['₊1', '-5', '+3.5']) {
      expect(guarded(text), JSON.stringify(text)).toBe(false);
    }
  });
});
