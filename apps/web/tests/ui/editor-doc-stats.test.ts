/** What the line under the editor counts of a body, and the headings it lists. */
import { getSchema } from '@tiptap/core';
import { describe, expect, it } from 'vitest';

import { countTasks } from '$lib/editor/body-text.ts';
import { docStats } from '$lib/editor/doc-stats.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import type { DocNode } from '$lib/editor/schema.ts';

import {
  bullets,
  code,
  doc,
  heading,
  item,
  lineBreak,
  math,
  mention,
  paragraph,
  task,
  tasks,
  text,
  toggle,
} from '../support/body-docs.ts';

const schema = getSchema(bodyExtensions());
const PERSON = '01930000-0000-7000-8000-00000000c001';
const read = (...content: DocNode[]) => docStats(schema.nodeFromJSON(doc(...content)));

describe('the numbers of a body', () => {
  it('counts nothing in an empty one', () => {
    expect(read(paragraph())).toEqual({
      characters: 0,
      charactersWithoutSpaces: 0,
      words: 0,
      minutes: 0,
      tasks: { done: 0, total: 0 },
      headings: [],
    });
  });

  it.each([
    ['English', "Don't ship 3.14 of a well-known plan.", 37, 31, 7],
    ['Korean, by its spaces', '오늘 할 일을 적는다', 11, 8, 4],
    ['Japanese and Chinese, by the letter', '計画を書く。中文', 8, 8, 7],
    ['a letter of two code units', 'ok 👍', 4, 3, 1],
    ['Hangul typed in parts', '한글'.normalize('NFD'), 2, 2, 1],
    ['Latin with Hangul after it, by its spaces', 'Svelte5를 C++로 배포(CI)한다', 22, 20, 3],
    ['Hangul beside an ideograph', '第3장 (끝)', 7, 6, 3],
  ])('counts %s', (_kind, value, characters, charactersWithoutSpaces, words) => {
    expect(read(paragraph(text(value)))).toMatchObject({
      characters,
      charactersWithoutSpaces,
      words,
    });
  });

  it('counts the text of every block and no line break, person or formula', () => {
    expect(
      read(
        heading(1, text('ab')),
        bullets(item(paragraph(text('cd'), lineBreak(), text('ef')))),
        toggle([text('gh')], code('js', 'i\nj')),
        paragraph(text('k'), mention(PERSON), text('l'), math('x^2')),
      ),
    ).toMatchObject({ characters: 12, words: 8 });
  });

  it('gives whole minutes, by the letter for Korean and by the word for English', () => {
    expect(read(paragraph(text('가'.repeat(500)))).minutes).toBe(1);
    expect(read(paragraph(text('가'.repeat(1240)))).minutes).toBe(3);
    expect(read(paragraph(text('word '.repeat(240)))).minutes).toBe(2);
    expect(read(paragraph(text('one'))).minutes).toBe(1);
    // 220 words spelled out and 220 letters.
    expect(read(paragraph(text('Svelte5를 '.repeat(220)))).minutes).toBe(2);
  });

  it('counts the tasks as the badge of a card does', () => {
    const body = tasks(
      task(true, paragraph(text('a')), tasks(task(false, paragraph(text('b'))))),
      task(true, paragraph()),
    );
    const { total, checked } = countTasks(doc(body));
    expect(read(body).tasks).toEqual({ done: checked, total });
    expect(read(body).tasks).toEqual({ done: 2, total: 3 });
  });
});

describe('the headings of a body', () => {
  it('lists those with words, each where it is, in a toggle too', () => {
    const body = schema.nodeFromJSON(
      doc(
        heading(1, text('One '), mention(PERSON)),
        paragraph(text('x')),
        heading(2),
        toggle([text('more')], heading(3, text('Three'), lineBreak(), text('b'))),
      ),
    );
    const { headings } = docStats(body, (leaf) => (leaf.type.name === 'mention' ? '@Ada' : ' '));
    expect(headings.map(({ level, text: words }) => [level, words])).toEqual([
      [1, 'One @Ada'],
      [3, 'Three b'],
    ]);
    for (const { pos } of headings) expect(body.nodeAt(pos)?.type.name).toBe('heading');
  });
});
