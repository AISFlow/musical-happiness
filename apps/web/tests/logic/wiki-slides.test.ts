/** A wiki page's body as slides: where it is parted, and what of it only the speaker sees. */
import { describe, expect, it } from 'vitest';

import { plainText } from '$lib/editor/body-text.ts';
import { markdownToBlocks } from '$lib/editor/markdown.ts';
import { validateDoc } from '$lib/editor/schema.ts';
import { textOf, type BodyNode } from '$lib/logic/body-nodes.ts';
import { withoutNotes } from '$lib/logic/speaker-notes.ts';
import { buildWikiDeck, MAX_SLIDES, type SplitMode } from '$lib/logic/wiki-slides.ts';

const text = (value: string, ...marks: string[]): BodyNode => ({
  type: 'text',
  text: value,
  ...(marks.length > 0 && { marks: marks.map((type) => ({ type })) }),
});
const p = (...inline: (string | BodyNode)[]): BodyNode => ({
  type: 'paragraph',
  ...(inline.length > 0 && {
    content: inline.map((one) => (typeof one === 'string' ? text(one) : one)),
  }),
});
const h = (level: number, title: string): BodyNode => ({
  type: 'heading',
  attrs: { level },
  content: [text(title)],
});
const quote = (...content: BodyNode[]): BodyNode => ({ type: 'blockquote', content });
const rule: BodyNode = { type: 'horizontalRule' };
const br: BodyNode = { type: 'hardBreak' };
const code = (source: string): BodyNode => ({
  type: 'codeBlock',
  attrs: { language: 'rust' },
  content: [text(source)],
});
const box = (type: string, ...content: BodyNode[]): BodyNode => ({ type, content });
const task = (...content: BodyNode[]): BodyNode => ({
  type: 'taskItem',
  attrs: { checked: false },
  content,
});
const math: BodyNode = { type: 'blockMath', attrs: { latex: 'E=mc^2' } };

const deckOf = (blocks: BodyNode[], mode?: SplitMode, title = 'Talk') =>
  buildWikiDeck(title, { type: 'doc', content: blocks }, { mode });
const words = (doc: BodyNode | null): string => (doc?.content ?? []).map(textOf).join('|');
/** Each slide as `cover/what it shows/its notes`. */
const said = (blocks: BodyNode[], mode?: SplitMode, title?: string): string[] =>
  deckOf(blocks, mode, title).slides.map(
    ({ cover, body, notes }) => `${cover}/${words(body)}/${words(notes)}`,
  );

describe('a page is parted', () => {
  it.each<[string, BodyNode[], SplitMode | undefined, SplitMode, string[]]>([
    ['at its dividers', [p('a'), rule, p('b')], undefined, 'rule', ['Talk/a/', '/b/']],
    [
      'at its headings when asked, dividers at an edge left out',
      [p('a'), rule, h(1, 'One'), p('b'), h(3, 'Deep'), rule, h(2, 'Two')],
      'headings',
      'headings',
      ['Talk/a/', '/One|b|Deep/', '/Two/'],
    ],
    ['at its headings without dividers', [h(2, 'A')], 'rule', 'headings', ['Talk//', '/A/']],
    ['at none that parts nothing', [p('a'), p(), rule], undefined, 'headings', ['Talk/a/']],
    ['with no empty slides', [rule, p('a'), rule, p(' '), rule], 'rule', 'rule', ['Talk//', '/a/']],
    ['under its own title', [h(1, 'Mine'), rule, p('b')], undefined, 'rule', ['/Mine/', '/b/']],
    ['without its title twice', [h(2, 'Talk'), p('a')], undefined, 'headings', ['/Talk|a/']],
    ['into one slide when empty', [], undefined, 'headings', ['Talk//']],
  ])('%s', (_name, blocks, asked, mode, slides) => {
    expect(said(blocks, asked)).toEqual(slides);
    expect(deckOf(blocks, asked).mode).toBe(mode);
  });

  it('into one slide that says nothing, when it has neither a title nor a body', () => {
    const blank = { cover: '', name: '', excerpt: '', body: null, notes: null, from: -1 };
    expect(buildWikiDeck(' ', null)).toEqual({ mode: 'headings', divided: false, slides: [blank] });
  });

  it('into two hundred slides at most, the last with all that is left', () => {
    const { slides } = deckOf(Array.from({ length: 450 }, (_, at) => h(2, `s${at}`)));
    expect(slides).toHaveLength(MAX_SLIDES);
    expect(slides.at(-2)?.name).toBe('s197');
    expect(words(slides.at(-1)?.body ?? null)).toMatch(/^s198\|\|s199\|.*\|s449$/);
  });
});

describe('the notes of the speaker', () => {
  it.each<[string, BodyNode[], string]>([
    ['a quote', [quote(p(), p('Note: slow'), p('down')), p('x')], 'Talk/x/slow|down'],
    [
      'a quote whose marker is bold',
      [p('x'), quote(p(text('노트:', 'bold'), ' 천천히'))],
      'Talk/x/천천히',
    ],
    [
      'a callout',
      [{ type: 'callout', attrs: { tone: 'tip' }, content: [p('Speaker notes： hi')] }],
      'Talk//hi',
    ],
    ['a comment', [p('<!-- notes: ask\nthem -->'), p('x')], 'Talk/x/ask\nthem'],
    ['a comment in a line', [p('a <!--notes b--> c <!-- 노트: d -->')], 'Talk/a c/b|d'],
    ['a comment closed as HTML may be', [p('a<!-- notes: b --!>, c')], 'Talk/a, c/b'],
    ['a fence in a line', [p('x'), p(':::notes hi :::')], 'Talk/x/hi'],
    ['a fence over lines', [p(':::notes', br, 'hi', br, ':::', br, 'x')], 'Talk/x/hi'],
    [
      'a fence around blocks, whose heading and divider part nothing',
      [p('x'), p(':::notes'), h(2, 'H'), rule, code('c'), p(':::'), p('y')],
      'Talk/x|y/H||c',
    ],
  ])('are read from %s', (_name, blocks, slide) => {
    expect(said(blocks)).toEqual([slide]);
  });

  // Markdown reads a line right under a list, a quote or a table as more of it.
  it.each([
    ['around a list', ':::notes\n- s\n- t\n:::\n\na', '/a/s|t'],
    ['around a quote of a list', ':::notes\n> - s\n:::\n\na', '/a/s'],
    ['in a list, which is one again', '1. a\n2. b\n:::notes\n1. s\n:::\n3. c', '/a|b|c/s'],
    ['from a list on', '- a\n:::notes\n\ns\n\n:::\n\nb', '/a+b/s'],
    ['under a table', '| a |\n|---|\n| b |\n:::notes\ns\n:::', '/a|b/s'],
    ['in a column', ':::columns\n\na\n\n:::column\n\n:::notes\n\ns\n\n:::\n\nb\n\n:::', '/a|b/s'],
    ['with a table under a list', ':::notes\n- s\n| t | u |\n|---|---|\n:::\n\na', '/a/s|t | u'],
    [
      'in a column to the end of the row, and after it',
      ':::columns\n\na\n\n:::column\n\n:::notes\n\ns\n\n:::\n\nb\n\n:::notes\n\nt\n\n:::',
      '/a+b/s+t',
    ],
  ])('are read from a fence written %s', (_name, markdown, slide) => {
    const [first, ...more] = deckOf(markdownToBlocks(markdown).content, 'rule', '').slides;
    /** The lines of each block, a `+` between two blocks. */
    const lines = (doc: BodyNode | null = null): string =>
      (doc?.content ?? [])
        .map((block) => plainText(block).split('\n').filter(Boolean).join('|'))
        .join('+');
    expect([`/${lines(first?.body)}/${lines(first?.notes)}`, more]).toEqual([slide, []]);
    expect(validateDoc(first?.body)).toEqual([]);
  });

  const [secret, comment] = [quote(p('Note: secret')), '<!-- notes: secret -->'];
  const cells = (...content: BodyNode[][]): BodyNode =>
    box('table', box('tableRow', ...content.map((each) => box('tableCell', ...each))));
  it.each<[string, BodyNode, BodyNode | undefined]>([
    [
      'an entry of a list',
      box('bulletList', box('listItem', p(`a ${comment} b`)), box('listItem', p(comment))),
      box('bulletList', box('listItem', p('a b'))),
    ],
    [
      'an entry that goes on with a list',
      box('orderedList', box('listItem', p(comment), box('bulletList', box('listItem', p('a'))))),
      box('orderedList', box('listItem', p(), box('bulletList', box('listItem', p('a'))))),
    ],
    ['a task', box('taskList', task(p('a'), secret)), box('taskList', task(p('a')))],
    [
      'a column',
      box('columnList', box('columnItem', secret), box('columnItem', p('a'))),
      box('columnList', box('columnItem', p()), box('columnItem', p('a'))),
    ],
    ['a cell', cells([secret], [p('a'), p(comment)]), cells([p()], [p('a')])],
    [
      'a toggle, and its summary',
      box('details', box('detailsSummary', text(`a ${comment}`)), box('detailsContent', secret)),
      box('details', box('detailsSummary', text('a')), box('detailsContent', p())),
    ],
    ['a quote in a quote', quote(p('a'), secret), quote(p('a'))],
    ['a heading', h(2, `a ${comment}`), h(2, 'a')],
    ['a block of nothing else', box('bulletList', box('listItem', p(comment))), undefined],
  ])('are taken out of %s, and leave a body that may be stored', (_name, block, left) => {
    const [first, second] = deckOf([block, p('.')], 'rule', '').slides;
    expect(second).toBeUndefined();
    const content = left ? [left, p('.')] : [p('.')];
    expect(first?.body).toEqual({ type: 'doc', content: content });
    expect(words(first?.notes ?? null)).toMatch(/^secret(\|secret)*$/);
    expect(validateDoc(first?.body)).toEqual([]);
    expect(withoutNotes({ type: 'doc', content: [block, p('.')] })).toEqual(first?.body);
  });

  it.each<[string, BodyNode[]]>([
    ['a quote that begins otherwise', [quote(p('Notes on it'))]],
    ['a word that only begins so', [p(':::notesy x :::')]],
    ['a marker nothing closes', [p('-->'), p('<!-- notes: a'), p(':::notes b')]],
    ['a marker written as code', [p(text('<!-- notes: a -->', 'code'))]],
  ])('are not %s', (_name, blocks) => {
    expect(deckOf(blocks).slides[0]).toMatchObject({ body: { content: blocks }, notes: null });
  });

  it('go with their slide, and with the one before when theirs shows nothing', () => {
    const note = (value: string) => quote(p(`Note: ${value}`));
    expect(
      said([note('0'), rule, note('1'), h(1, 'A'), note('2'), rule, note('3')], 'rule', ''),
    ).toEqual(['/A/0|1|2|3']);
  });
});

it('reads a line of many notes once, and lines the last slide only while it may be drawn', () => {
  const marked = Array.from({ length: 40_000 }, (_, at) =>
    text(`${at % 9} <!--notes a-->`, ...(at % 2 ? ['bold'] : [])),
  );
  const began = performance.now();
  expect(textOf(deckOf([p(...marked)]).slides[0]?.notes ?? p())).toHaveLength(79_999);
  // Reading it anew for each note took 25 seconds.
  expect(performance.now() - began).toBeLessThan(5_000);

  const page = { type: 'doc', content: Array.from({ length: 300 }, () => h(2, 'a')) };
  const last = (maxNodes: number) =>
    buildWikiDeck('', page, { maxNodes }).slides.at(-1)?.body?.content?.length;
  // 101 headings of two nodes each, the lines between them, and the body itself.
  expect([last(303), last(302)]).toEqual([201, 101]);
});

it('keeps every block as it is stored, in slides that are bodies themselves', () => {
  const li = (...content: BodyNode[]): BodyNode => ({ type: 'listItem', content });
  const blocks: BodyNode[] = [
    p(text('<img src=x onerror=alert(1)>', 'bold'), { type: 'inlineMath', attrs: { latex: 'x' } }),
    { type: 'bulletList', content: [li(p('one')), li(p('two'))] },
    {
      type: 'taskList',
      content: [{ type: 'taskItem', attrs: { checked: true }, content: [p('t')] }],
    },
    {
      type: 'table',
      content: [{ type: 'tableRow', content: [{ type: 'tableCell', content: [p('c')] }] }],
    },
    quote(p('said')),
    math,
    code('let a = 1 < 2;'),
    { type: 'image', attrs: { fileId: 'file-1', alt: 'A graph' } },
  ];
  const { slides } = deckOf([...blocks, rule, h(1, 'End'), quote(p('Note: bye')), p('.')], 'rule');
  expect(slides[0]?.body?.content).toEqual(blocks);
  expect(slides.map(({ name }) => name)).toEqual(['Talk', 'End']);
  for (const { body, notes } of slides) {
    expect(validateDoc(body)).toEqual([]);
    if (notes) expect(validateDoc(notes)).toEqual([]);
  }
});
