/** Tab and Shift+Tab in the field of a body's Markdown source (markdown-source-field.ts). */
import { expect, it } from 'vitest';

import { indented } from '$lib/features/card/markdown-source-field.ts';

/** A text with its selection marked: `[` where it starts and `]` where it ends. */
const read = (marked: string) => ({
  text: marked.replace(/[[\]]/g, ''),
  start: marked.indexOf('['),
  end: marked.indexOf(']') - 1,
});

it.each([
  ['Shift+Tab before an empty first line', true, '[]\nabc', '[]\nabc'],
  ['Tab from an empty first line on', false, '[\nabc]', '  [\n  abc]'],
  ['Tab from the start on', false, '[ab\ncd]', '  [ab\n  cd]'],
  ['Shift+Tab within a line', true, 'ab\n  c[]d', 'ab\nc[]d'],
  ['Tab at the caret', false, 'a[]b', 'a  []b'],
])('%s', (_, outdent, before, after) => {
  expect(indented(read(before), outdent)).toEqual(read(after));
});
