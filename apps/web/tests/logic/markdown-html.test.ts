/** The tags of HTML written in Markdown, as the toggles' readers find them (`logic/markdown-html.ts`). */
import { describe, expect, it } from 'vitest';

import {
  closedAfter,
  closesDetailsLine,
  opensDetailsLine,
  tagAt,
  tagsIn,
} from '$lib/logic/markdown-html.ts';

describe('a tag written in Markdown', () => {
  it('ends at the > that no quoted value holds, its name in lower case', () => {
    const text = '<DETAILS title="a > b" open>x';
    expect(tagAt(text, 0)).toEqual({ name: 'details', closing: false, end: text.indexOf('x') });
    // A quote in a bare word opens no value.
    expect(tagAt("<details don't>", 0)?.end).toBe(15);
    expect(tagAt('</summary  >', 0)).toEqual({ name: 'summary', closing: true, end: 12 });
  });

  it('is no tag without its >, after a name that is no name, or closed by />', () => {
    for (const text of [
      '<details',
      '<details title="a>',
      '< details>',
      '<1x>',
      '<details/>',
      '<detailsx',
    ]) {
      expect(tagAt(text, 0)?.name === 'details').toBe(false);
    }
  });

  it('finds every tag of a text, and the first close no backslash of its own escapes', () => {
    const text = '<summary>a \\</summary> b \\\\</summary> c';
    expect([...tagsIn(text)].map(({ name, closing, start }) => [name, closing, start])).toEqual([
      ['summary', false, 0],
      ['summary', true, 12],
      ['summary', true, 27],
    ]);
    expect(closedAfter(text, 9, 'summary')).toEqual({ start: 27, end: 37 });
  });

  it('opens and closes a toggle on a line at most three spaces in', () => {
    expect(opensDetailsLine('   <details open>text')).toBe(true);
    expect(opensDetailsLine('    <details>')).toBe(false);
    expect(closesDetailsLine(' </details >')).toBe(true);
    expect(closesDetailsLine('</details> more')).toBe(false);
  });
});
