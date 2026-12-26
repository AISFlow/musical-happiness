/**
 * The marks written in HTML (`<strong>`, `<em>`, `<del>`): which tags of a line are marks, and
 * that every other tag stays the text it is.
 */
import { describe, expect, it } from 'vitest';

import { markdownToBlocks } from '$lib/editor/markdown.ts';
import type { DocNode } from '$lib/editor/schema.ts';

import { growthOverLinear } from '../support/growth.ts';

/** A line's texts, each with its marks: `bold+italic:words`; what has none is the text alone. */
const shown = (nodes: readonly DocNode[] = []): string[] =>
  nodes.map(({ text = '', marks = [] }) =>
    marks.length === 0 ? text : `${marks.map(({ type }) => type).join('+')}:${text}`,
  );
const read = (markdown: string): string[] =>
  markdownToBlocks(markdown).content.flatMap(({ content }) => shown(content));

describe('a bare pair of tags is a mark', () => {
  it.each<[string, string, string[]]>([
    ['bold', '<strong>중요!</strong>는', ['bold:중요!', '는']],
    ['italic', '그는<em>"예"</em>', ['그는', 'italic:"예"']],
    ['struck', '<del>“값”</del>이', ['strike:“값”', '이']],
    ['one in another', '<strong>가<em>나</em></strong>다', ['bold:가', 'bold+italic:나', '다']],
    ['around marks of Markdown', '<strong>*"예"*</strong>는', ['bold+italic:"예"', '는']],
    ['inside marks of Markdown', '**가<del>(b)</del>**', ['bold:가', 'bold+strike:(b)']],
    ['the same mark twice', '<strong>a<strong>b</strong>c</strong>d', ['bold:abc', 'd']],
    ['over a line break', '<em>a\\\nb</em>', ['italic:a', '', 'italic:b']],
    ['two pairs in a row', '<em>(a)</em><del>(b)</del>', ['italic:(a)', 'strike:(b)']],
  ])('%s', (_kind, markdown, line) => {
    expect(read(markdown)).toEqual(line);
    expect(markdownToBlocks(markdown).notes).toEqual({});
  });

  it('in a heading, an entry, a quote, a link and a cell', () => {
    expect(read('## <strong>중요!</strong>는')).toEqual(['bold:중요!', '는']);
    expect(read('[<strong>중요!</strong>는](https://a.test/x)')).toEqual([
      'link+bold:중요!',
      'link:는',
    ]);
    for (const markdown of [
      '- <strong>중요!</strong>는',
      '> <strong>중요!</strong>는',
      '| a |\n| --- |\n| <strong>중요!</strong>는 |',
    ]) {
      expect(JSON.stringify(markdownToBlocks(markdown).content), markdown).toContain(
        '{"type":"text","text":"중요!","marks":[{"type":"bold"}]},{"type":"text","text":"는"}',
      );
    }
  });
});

describe('any other tag is the text it is', () => {
  it.each<[string, string]>([
    ['an attribute', '<strong class="x">a</strong>'],
    ['a handler', '<em onclick="x()">a</em>'],
    ['a space in it', '<strong >a</strong >'],
    ['another case', '<STRONG>a</STRONG>'],
    ['one that closes itself', '<strong/>a'],
    ['none that closes', '<strong>a'],
    ['none that opens', 'a</strong>'],
    ['a pair the wrong way around', '</em>a<em>'],
    ['another that closes', '<strong>a</em>'],
    ['a pair around nothing', 'use <strong></strong> here'],
    ['another name', 'a <b>b</b> <i>i</i> <s>s</s> <u>u</u> <span>x</span>'],
    ['a script', 'a <script>alert(1)</script>'],
  ])('%s', (_kind, markdown) => {
    expect(read(markdown)).toEqual([markdown]);
    expect(markdownToBlocks(markdown).notes).toHaveProperty('html-as-text');
  });

  it('code and what is escaped', () => {
    expect(read('`<strong>`a`</strong>`')).toEqual(['code:<strong>', 'a', 'code:</strong>']);
    expect(read('\\<strong>a\\</strong>')).toEqual(['<strong>a</strong>']);
  });

  it('one that a pair around it leaves without its other', () => {
    expect(read('<strong>a<em>b</strong>c</em>')).toEqual(['bold:a<em>b', 'c</em>']);
    // A pair with an attribute closes no pair around it.
    expect(read('x <strong>a <strong class="n">b</strong> c</strong>')).toEqual([
      'x ',
      'bold:a <strong class="n">b</strong> c',
    ]);
    expect(read('<em>a <em id="n">b</em>')).toEqual(['<em>a <em id="n">b</em>']);
    // What opens in a link or a paragraph closes there.
    expect(read('<strong>[a</strong>](https://a.test/x)')).toEqual(['<strong>', 'link:a</strong>']);
    expect(read('<strong>a\n\nb</strong>')).toEqual(['<strong>a', 'b</strong>']);
  });
});

it('reads any number of tags in one pass, and a nest of them without a call for each', () => {
  const nest = (size: number): string => `${'<em>'.repeat(size)}a${'</em>'.repeat(size)}`;
  expect(read(nest(20_000))).toEqual(['italic:a']);
  // Tags none of which has its other: each could be looked for among all before it.
  const strangers = (size: number): string => `${'<em>'.repeat(size)}a${'</del>'.repeat(size)}`;
  expect(read(strangers(100))).toEqual([strangers(100)]);
  for (const text of [nest, strangers]) {
    expect(growthOverLinear(text, 16_000, markdownToBlocks)).toBeLessThan(4);
  }
});
