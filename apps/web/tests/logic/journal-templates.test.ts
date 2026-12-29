/** The structures an entry of a journal can start from. */
import { expect, it } from 'vitest';

import { validateDoc } from '$lib/editor/schema.ts';
import {
  JOURNAL_TEMPLATES,
  sectionsOf,
  templateBlocks,
  type JournalTemplate,
} from '$lib/logic/journal-templates.ts';

it.each<[JournalTemplate, string[], string[]]>([
  [
    'experiment',
    ['objective', 'hypothesis', 'method', 'observations', 'conclusion'],
    ['paragraph', 'paragraph', 'orderedList', 'bulletList', 'paragraph'],
  ],
  [
    'log',
    ['focus', 'progress', 'blockers', 'next_steps'],
    ['paragraph', 'bulletList', 'bulletList', 'taskList'],
  ],
  [
    'literature',
    ['source', 'key_claims', 'evidence', 'relevance'],
    ['paragraph', 'bulletList', 'bulletList', 'paragraph'],
  ],
  [
    'decision',
    ['context', 'options', 'decision', 'consequences'],
    ['paragraph', 'bulletList', 'paragraph', 'bulletList'],
  ],
])('%s: its sections in order, each with a blank in its shape', (template, sections, blanks) => {
  const blocks = templateBlocks(template, (section) => section);
  expect(sectionsOf(template)).toEqual(sections);
  expect(blocks.filter((_, at) => at % 2 === 0).map((node) => node.content?.[0]?.text)).toEqual(
    sections,
  );
  expect(blocks.filter((_, at) => at % 2 === 1).map(({ type }) => type)).toEqual(blanks);
  expect(validateDoc({ type: 'doc', content: blocks })).toEqual([]);
  expect(JOURNAL_TEMPLATES).toContain(template);
});
