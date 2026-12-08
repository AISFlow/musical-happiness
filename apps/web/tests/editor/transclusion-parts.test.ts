import { describe, expect, it } from 'vitest';

import {
  headingsOf,
  MAX_TRANSCLUSION_NESTING,
  previewText,
  sectionOf,
  transclusionVerdict,
} from '$lib/editor/transclusion-parts.ts';
import type { DocNode } from '$lib/editor/schema.ts';

const text = (value: string): DocNode => ({ type: 'text', text: value });
const line = (value: string): DocNode => ({ type: 'paragraph', content: [text(value)] });
const heading = (level: number, value: string): DocNode => ({
  type: 'heading',
  attrs: { level },
  content: [text(value)],
});
const doc = (...content: DocNode[]): DocNode => ({ type: 'doc', content });

const PAGE = '01930000-0000-7000-8000-00000000b001';
const OTHER = '01930000-0000-7000-8000-00000000b002';
const THIRD = '01930000-0000-7000-8000-00000000b003';

const plan = doc(
  line('intro'),
  heading(1, 'Plan'),
  line('in plan'),
  heading(2, ' Steps  one '),
  line('in steps'),
  heading(1, 'After'),
  line('after'),
  { type: 'details', content: [{ type: 'detailsSummary', content: [text('Hidden')] }] },
);

describe('the headings of a body', () => {
  it('are those of the document itself that have words, in order', () => {
    expect(headingsOf(plan)).toEqual([
      { level: 1, text: 'Plan' },
      { level: 2, text: 'Steps one' },
      { level: 1, text: 'After' },
    ]);
    expect(headingsOf(doc(heading(2, '  ')))).toEqual([]);
    expect(headingsOf(null)).toEqual([]);
  });
});

describe('the part of a body below a heading', () => {
  it('runs from the heading to the next of its level or above', () => {
    expect(sectionOf(plan, 'Plan')).toEqual([
      heading(1, 'Plan'),
      line('in plan'),
      heading(2, ' Steps  one '),
      line('in steps'),
    ]);
    expect(sectionOf(plan, 'Steps one')).toEqual([heading(2, ' Steps  one '), line('in steps')]);
    expect(sectionOf(plan, ' After ')?.map((node) => node.type)).toEqual([
      'heading',
      'paragraph',
      'details',
    ]);
  });

  it('is nothing for a heading the body does not have', () => {
    expect(sectionOf(plan, 'Gone')).toBeUndefined();
    expect(sectionOf(plan, '')).toBeUndefined();
    expect(sectionOf(undefined, 'Plan')).toBeUndefined();
  });
});

describe('whether a transclusion is drawn', () => {
  it('is a cycle where it shows what it stands in, however deep', () => {
    expect(transclusionVerdict([PAGE], PAGE)).toBe('cycle');
    expect(transclusionVerdict([PAGE, OTHER], PAGE)).toBe('cycle');
    expect(transclusionVerdict([PAGE, OTHER], OTHER)).toBe('cycle');
  });

  it('is drawn two deep and no deeper', () => {
    expect(MAX_TRANSCLUSION_NESTING).toBe(2);
    expect(transclusionVerdict([PAGE], OTHER)).toBe('shown');
    expect(transclusionVerdict([PAGE, OTHER], THIRD)).toBe('shown');
    expect(transclusionVerdict([PAGE, OTHER, THIRD], '01930000-0000-7000-8000-00000000b004')).toBe(
      'deep',
    );
  });
});

describe('the words of a preview', () => {
  it('are the body’s lines, cut at a word near the length', () => {
    expect(previewText(plan)).toBe(
      'intro\nPlan\nin plan\n Steps  one \nin steps\nAfter\nafter\nHidden',
    );
    const long = doc(line(`${'word '.repeat(200)}end`));
    const shown = previewText(long, 600);
    expect(shown.endsWith('…')).toBe(true);
    expect(shown.length).toBeLessThanOrEqual(601);
    expect(shown.length).toBeGreaterThan(480);
    expect(previewText(null)).toBe('');
  });

  it('resolves user mentions through mentionLabel in headings, sections and preview text', () => {
    const ALICE = '01930000-0000-7000-8000-00000000a001';
    const mention: DocNode = { type: 'mention', attrs: { userId: ALICE } };
    const withMention = doc(
      { type: 'heading', attrs: { level: 2 }, content: [text('Owner '), mention] },
      { type: 'paragraph', content: [text('Ask '), mention, text(' first.')] },
    );
    const label = (id: string) => (id === ALICE ? 'Alice' : 'Unknown');
    expect(headingsOf(withMention, label)).toEqual([{ level: 2, text: 'Owner @Alice' }]);
    expect(sectionOf(withMention, 'Owner @Alice', label)).toHaveLength(2);
    expect(previewText(withMention, 600, label)).toBe('Owner @Alice\nAsk @Alice first.');
    expect(previewText(withMention, 600, label)).not.toContain(ALICE);
  });
});
