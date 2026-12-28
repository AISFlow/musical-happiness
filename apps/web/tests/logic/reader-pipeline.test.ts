/**
 * What is made of an article and its highlights: the digest in Markdown, the page or the entry
 * and where it may go, and the flashcards; and how the highlights and the list are narrowed.
 */
import { marked } from 'marked';
import { describe, expect, it, vi } from 'vitest';

import {
  articleDoc,
  enter,
  fits,
  sendTargets,
  type SendTarget,
} from '$lib/features/reader/reader-send.ts';
import { MAX_BODY_BYTES, MAX_NODES, validateDoc } from '$lib/editor/schema.ts';
import { FSRS } from '$lib/api/contract-bounds.ts';
import { clozeIndicesOf, parseClozeSegments } from '$lib/logic/fsrs-cloze.ts';
import {
  digestFileName,
  digestMarkdown,
  quoteMarkdown,
  type DigestOptions,
} from '$lib/logic/reader-digest.ts';
import { countColors, narrowArticles, narrowHighlights } from '$lib/logic/reader-filter.ts';
import {
  cardSource,
  clozeCard,
  clozeSafe,
  hideWords,
  qaCard,
} from '$lib/logic/reader-flashcards.ts';
import type { ContainerKind } from '$lib/logic/wire.ts';
import { BackendError } from '$lib/state/problems.ts';
import type { ReaderHighlight } from '$lib/state/reader-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { item } from '../ui/reader/reader-fixtures.ts';

const ARTICLE = item('a', {
  title: 'Calm [layouts]',
  siteName: 'Example',
  author: 'Kim',
  excerpt: 'In short.',
  publishedAt: Date.UTC(2026, 0, 2, 20),
  createdAt: Date.UTC(2026, 0, 3, 1),
});
const OPTIONS: DigestOptions = {
  words: {
    source: 'Source',
    author: 'Author',
    published: 'Published',
    saved: 'Saved',
    read: 'Read',
  },
  colors: [
    { color: 'yellow', name: 'Yellow' },
    { color: 'blue', name: 'Blue' },
  ],
  timeZone: 'Asia/Seoul',
};
/** Addresses that are no link, wherever an article is cited. */
const UNSAFE = [
  'javascript:alert(1)',
  ' JaVaScRiPt:alert(1)',
  'data:text/html,<b>x</b>',
  'mailto:a@b.c',
  '/local',
];

const passage = (quoteText: string, startOffset = 0, change: Partial<ReaderHighlight> = {}) =>
  ({
    id: `h${startOffset}`,
    quoteText,
    note: '',
    color: 'yellow',
    startOffset,
    ...change,
  }) as ReaderHighlight;

describe('the digest', () => {
  it('cites the article, then quotes by colour in the order of the text', () => {
    const passages = [
      passage('Second.', 9),
      passage('Blue one.', 5, { color: 'blue', note: 'Why it *matters*\n\nand more' }),
      passage('First line\nsecond line', 1),
    ];
    expect(digestMarkdown(ARTICLE, passages, { ...OPTIONS, progress: 0.426 })).toBe(
      `# Calm \\[layouts\\]

- Source: [Example](https://example.com/a)
- Author: Kim
- Published: 2026-01-03
- Saved: 2026-01-03
- Read: 43%

## Yellow

> First line
> second line

> Second.

## Blue

> Blue one.

  Why it \\*matters\\*

  and more
`,
    );
  });

  it.each([
    ['- item', '\\- item'],
    ['+ item', '\\+ item'],
    ['# heading', '\\# heading'],
    ['> quote', '\\> quote'],
    ['1. first', '1\\. first'],
    ['12) twelfth', '12\\) twelfth'],
    ['Title\n===', 'Title\n\\==='],
    ['Title\n---', 'Title\n\\---'],
    ['    code', 'code'],
    ['  * item', '\\* item'],
    ['1.5 million - and #1 + more', '1.5 million - and #1 + more'],
    ['Literal &copy; &#38; &#x26;', 'Literal \\&copy; \\&#38; \\&#x26;'],
    ['R&D; AT&T, a && b', 'R\\&D; AT&T, a && b'],
  ])('keeps %j the text it is, in a quote and in a note', (text, escaped) => {
    const lines = digestMarkdown(ARTICLE, [passage(text, 0, { note: `n\n${text}` })], OPTIONS);
    const set = (before: string) => escaped.replace(/^/gm, before);
    expect(lines).toContain(`\n\n${set('> ')}\n\n  n\n${set('  ')}\n`);
  });

  it('reads as the text it is, and links the address it is, whatever character they name', () => {
    const url = 'https://example.com/a?x=1&copy;=2';
    const markdown = quoteMarkdown('Literal &copy; & *R&D*', '&lt;b&gt;', url);
    const html = marked.parse(markdown, { async: false });
    expect(html).toContain('Literal &amp;copy; &amp; *R&amp;D*');
    expect(html).toContain('>&amp;lt;b&amp;gt;</a>');
    const links: string[] = [];
    void marked.walkTokens(marked.lexer(markdown), (token) => {
      if (token.type === 'link') links.push(token.href as string);
    });
    expect(links).toEqual([url]);
    expect(markdown).toContain('x=1\\&copy;=2');
  });

  it.each([
    ['한글 제목: A/B?', '한글-제목-a-b-highlights.md'],
    ['../../etc/passwd', 'etc-passwd-highlights.md'],
    ['???', 'article-highlights.md'],
    ['a'.repeat(200), `${'a'.repeat(60)}-highlights.md`],
  ])('is saved, of %j, as %s', (title, name) => {
    expect(digestFileName(title)).toBe(name);
  });
});

describe('an address that is not http(s)', () => {
  it.each(UNSAFE)('%j is no link in the digest, a quote, a page or a card', (url) => {
    const unsafe = { ...ARTICLE, url, canonicalUrl: url };
    const texts = [
      digestMarkdown(unsafe, [passage('Quoted.')], OPTIONS),
      quoteMarkdown('Quoted.', 'T', url),
      JSON.stringify(articleDoc(unsafe, [passage('Quoted.')], { source: true, notes: true })),
      JSON.stringify([qaCard(unsafe, passage('Q')), clozeCard(unsafe, passage('Q'))]),
    ];
    for (const text of texts) {
      expect(text).not.toContain(url.trim());
      expect(text).not.toMatch(/\]\(|"link"/);
    }
  });

  it('gives way to the address the article was kept by', () => {
    const kept = { ...ARTICLE, canonicalUrl: 'javascript:alert(1)' };
    expect(digestMarkdown(kept, [], OPTIONS)).toContain('(https://example.com/a)');
  });
});

describe('the page or the entry of an article', () => {
  const noted = passage('One.\n\nTwo.', 0, { note: 'Mine' });
  const paragraph = (text: string) => ({ type: 'paragraph', content: [{ type: 'text', text }] });

  it('links the source, and quotes each passage with its note under it', () => {
    const link = { type: 'link', attrs: { href: 'https://example.com/a' } };
    expect(articleDoc(ARTICLE, [noted], { source: true, notes: true }).content).toEqual([
      {
        type: 'paragraph',
        content: [
          { type: 'text', text: 'Calm [layouts]', marks: [link] },
          { type: 'text', text: ' — Example · Kim' },
        ],
      },
      { type: 'blockquote', content: [paragraph('One.'), paragraph('Two.')] },
      paragraph('Mine'),
    ]);
  });

  it.each([
    ['a passage without its note', ARTICLE, [noted], false],
    ['no passage', ARTICLE, [], true],
    ['a passage of blanks', ARTICLE, [passage(' \n ')], true],
    ['nothing at all', { ...ARTICLE, title: '', excerpt: '', url: '', canonicalUrl: '' }, [], true],
    [
      'too long an address',
      { ...ARTICLE, canonicalUrl: `https://e.com/${'한'.repeat(400)}` },
      [],
      true,
    ],
  ])('is a body the editor takes, of %s', (_name, of, passages, both) => {
    expect(validateDoc(articleDoc(of, passages, { source: both, notes: both }))).toEqual([]);
  });

  it.each([
    ['as many lines as there are nodes for', 'a\n'.repeat(MAX_NODES / 2 - 2), true],
    ['a line more than there are nodes for', 'a\n'.repeat(MAX_NODES / 2), false],
    ['more letters than a body holds', '가'.repeat(MAX_BODY_BYTES / 3), false],
  ])('holds %s: %#', (_name, quoteText, held) => {
    const body = articleDoc(ARTICLE, [passage(quoteText)], { source: false, notes: false });
    expect(fits(body)).toBe(held);
  });

  it('says what the article says of itself where no passage is picked', () => {
    expect(articleDoc(ARTICLE, [], { source: false, notes: true }).content).toEqual([
      paragraph('In short.'),
    ]);
  });
});

describe('where an article may be sent', () => {
  const container = (id: string, kind: ContainerKind, change = {}) => ({
    ...{ id, kind, title: id, workspaceId: 'ws', isTemplate: false },
    ...change,
  });
  const containers = [
    container('diary', 'diary'),
    container('wiki', 'wiki'),
    container('read-only', 'wiki'),
    container('forbidden', 'wiki'),
    container('gone', 'journal'),
    container('journal', 'journal'),
    container('board', 'board'),
    container('template', 'wiki', { isTemplate: true }),
    container('elsewhere', 'wiki', { workspaceId: 'other' }),
    container('elsewhere-journal', 'journal', { workspaceId: 'other' }),
  ];
  const refused: Record<string, 403 | 404> = { forbidden: 403, gone: 404 };
  /** What the reader may do in one they may join, by its id. */
  const joining: Record<string, object> = {
    joinable: { canEdit: true },
    'read-by-joining': { canEdit: false },
  };
  function open(change: object = {}, failing?: BackendError) {
    const asked: string[] = [];
    const myPermissions = (id: string) => {
      asked.push(id);
      const status = refused[id];
      if (failing) return Promise.reject(failing);
      if (status) return Promise.reject(new BackendError(status, { detail: 'no' }));
      const joinPermissions = joining[id];
      if (joinPermissions) return Promise.resolve({ canEdit: false, joinPermissions });
      return Promise.resolve({ canEdit: id !== 'read-only' });
    };
    const info = { id: 'ws', kind: 'shared' };
    const workspace = { entered: 'ready', info, containers, backend: { myPermissions }, ...change };
    return { asked, workspace: workspace as unknown as Workspace };
  }
  const idsOf = async (workspace: Workspace) =>
    (
      await Promise.all([
        sendTargets(workspace, 'ws', 'page'),
        sendTargets(workspace, 'ws', 'journal_entry'),
      ])
    ).map((some) => some.map(({ id }) => id));

  it('is a wiki or a journal of this workspace the reader may write in', async () => {
    const { workspace } = open();
    expect(await idsOf(workspace)).toEqual([['wiki'], ['journal']]);
  });

  it('may be one to join first, after those the reader is in', async () => {
    const some = ['joinable', 'read-by-joining', 'wiki'].map((id) => container(id, 'wiki'));
    const diary = container('joinable', 'diary');
    const { workspace } = open({ containers: [diary, ...some] });
    const offered = await sendTargets(workspace, 'ws', 'page');
    expect(offered.map(({ id, kind, joins }) => [id, kind, joins])).toEqual([
      ['wiki', 'wiki', false],
      ['joinable', 'wiki', true],
    ]);
  });

  it('is joined only while the workspace is still the one open', async () => {
    const left = { info: { id: 'other', kind: 'shared' } };
    const { workspace } = open();
    const joinContainer = vi.fn(() => {
      Object.assign(workspace, left);
      return Promise.resolve();
    });
    Object.assign(workspace.backend, { joinContainer });
    const target = { ...container('wiki', 'wiki'), joins: true } as unknown as SendTarget;
    // Left while it is joined, nothing is made in it; and once left, it is not joined at all.
    await expect(enter(workspace, 'ws', target)).rejects.toThrow('left');
    await expect(enter(workspace, 'ws', target)).rejects.toThrow('left');
    expect(joinContainer).toHaveBeenCalledOnce();
    await expect(enter(workspace, 'ws', { ...target, joins: false })).rejects.toThrow('left');
  });

  it('is NEVER a diary, even one the reader may write in: it is not so much as asked about', async () => {
    const { workspace, asked } = open();
    const offered = (await idsOf(workspace)).flat();
    expect(offered).not.toContain('diary');
    expect(asked).not.toContain('diary');
    const only = open({ containers: [container('diary', 'diary')] });
    expect(await idsOf(only.workspace)).toEqual([[], []]);
    expect(only.asked).toEqual([]);
  });

  it.each([
    ['a personal space', { info: { id: 'ws', kind: 'personal' } }],
    ['another workspace', { info: { id: 'other', kind: 'shared' } }],
    ['a workspace not entered', { entered: 'locked' }],
  ])('is nowhere in %s', async (_name, change) => {
    const { workspace, asked } = open(change);
    expect(await idsOf(workspace)).toEqual([[], []]);
    expect(asked).toEqual([]);
  });

  it('is not known where the server gives no answer', async () => {
    const down = new BackendError(503, { detail: 'down' });
    await expect(idsOf(open({}, down).workspace)).rejects.toBe(down);
  });
});

describe('a flashcard of a passage', () => {
  const CITED = '— Calm [layouts], Example\nhttps://example.com/a';
  const sections = [
    { start: 0, text: 'Intro' },
    { start: 50, text: 'Grids' },
  ];

  it.each([
    ['by the note', passage('P.', 60, { note: ' Why? ' }), 'Why?'],
    ['by the heading it is under', passage('P.', 60), 'Calm [layouts] — Grids'],
    ['by the article, before any heading', passage('P.', -1), 'Calm [layouts]'],
  ])('asks %s, and answers with the passage and its source', (_name, of, front) => {
    expect(qaCard(ARTICLE, of, sections)).toEqual({ front, back: `P.\n\n${CITED}` });
  });

  it.each([
    ['what is quoted', 'He said “less is more” often', 'He said “{{c1::less is more}}” often'],
    ['the longest word', 'A calm typography wins', 'A calm {{c1::typography}} wins'],
    ['a word of Hangul', '좋은 타이포그래피는 조용하다', '좋은 {{c1::타이포그래피는}} 조용하다'],
    ['all of what has no word', '→ ←', '{{c1::→ ←}}'],
  ])('hides %s, with the source on its back', (_name, text, front) => {
    expect(clozeCard(ARTICLE, passage(text))).toEqual({ front, back: CITED });
  });

  // The cases of `a_passage_cannot_end_or_split_its_deletion` (reader/records.rs).
  it.each([
    ['plain', 'plain'],
    ['{{c2::x}}', '{ {c2: :x} } '],
    ['f(x) = {a}', 'f(x) = {a} '],
    [':x:', ' :x: '],
    ['a}}}b', 'a} } }b'],
    ['a::::b', 'a: : : :b'],
    ['a\\', 'a\\ '],
  ])('hides %j whole, as the server does', (phrase, safe) => {
    expect(clozeSafe(phrase)).toBe(safe);
    const { front } = clozeCard(ARTICLE, passage(phrase));
    expect(clozeIndicesOf(front)).toEqual([1]);
    expect(front.match(/\{\{|\}\}/g)).toEqual(['{{', '}}']);
  });

  it.each([
    [
      'chosen words, in place of those hidden before',
      '{{c1::One}} two three',
      12,
      15,
      'One {{c1::two}} three',
    ],
    ['the words without the blanks around them', 'One two three', 3, 8, 'One {{c1::two}} three'],
    ['a phrase of its own where none is chosen', 'An apple a day', 3, 3, 'An {{c1::apple}} a day'],
    ['words around a hint', '{{c2::One::hint}} two', 0, 21, '{{c1::One two}}'],
    [
      'words after a deletion with braces of its own',
      '{{c1::a {b{c}} d}} tail',
      19,
      23,
      'a {b{c}} d {{c1::tail}}',
    ],
    ['words after an escaped brace', '{{c1::a\\}}} tail', 12, 16, 'a\\} {{c1::tail}}'],
    ['words before braces around nothing', 'One {{}} two', 0, 3, '{{c1::One}} {{}} two'],
  ])('hides %s', (_name, front, start, end, hidden) => {
    expect(hideWords(front, start, end)).toBe(hidden);
  });

  it('leaves the words hidden before where a brace alone is chosen, which none can hide', () => {
    const { front } = clozeCard(ARTICLE, passage('In JavaScript, { opens a block.'));
    expect(front).toBe('In {{c1::JavaScript}}, { opens a block.');
    const brace = front.indexOf(', {') + 2;
    expect(hideWords(front, brace, brace + 1)).toBe(front);
  });

  it.each([
    ['He said "a { b" today'],
    ['It ends with a \\'],
    ['"\\" “{” {a { b}'],
    ['{ } { \\ }'],
    ['a}}b {{c1::'],
  ])('has one phrase of %j hidden, and all of its words', (text) => {
    const { front } = clozeCard(ARTICLE, passage(text));
    const parts = parseClozeSegments(front);
    expect(parts.filter(({ kind }) => kind === 'cloze')).toHaveLength(1);
    expect(clozeIndicesOf(front)).toEqual([1]);
    const letters = (of: string) => of.replace(/\s/g, '');
    const read = parts.map((part) => (part.kind === 'cloze' ? part.answer : part.text)).join('');
    expect(letters(read)).toBe(letters(text));
  });

  it('is no longer than a side of a card holds, its source and its hidden words kept', () => {
    const long = passage(`${'가 '.repeat(FSRS.cardTextMaxChars)}끝`, 0, {
      note: 'n'.repeat(FSRS.cardTextMaxChars + 1),
    });
    const [qa, cloze] = [qaCard(ARTICLE, long), clozeCard(ARTICLE, long)];
    for (const side of [qa.front, qa.back, cloze.front, cloze.back]) {
      expect(side.trim().length).toBeLessThanOrEqual(FSRS.cardTextMaxChars);
    }
    expect(qa.back.endsWith(CITED)).toBe(true);
    expect(clozeIndicesOf(cloze.front)).toEqual([1]);
  });

  it('is anchored to its highlight, with a line of the passage the server takes', () => {
    const source = cardSource('a', { id: 'h', quoteText: `A\nB ${'가'.repeat(600)}` });
    expect(source).toMatchObject({ kind: 'reader', targetId: 'a', sectionAnchor: 'hl-h' });
    expect(source.quote).toBe(`A B ${'가'.repeat(496)}`);
  });
});

describe('narrowing', () => {
  const all = [
    passage('Alpha grid', 1),
    passage('Beta', 2, { color: 'blue', note: 'on GRIDS' }),
    passage('Gamma', 3, { color: 'blue' }),
  ];

  it('counts the colours there are, and no other', () => {
    expect([...countColors(all)]).toEqual([
      ['yellow', 1],
      ['blue', 2],
    ]);
  });

  it.each([
    [undefined, '', [1, 2, 3]],
    ['blue', '', [2, 3]],
    [undefined, ' grid ', [1, 2]],
    ['blue', 'grids on', [2]],
    ['yellow', 'gamma', []],
  ])('keeps the highlights of %s with %j in them', (color, query, kept) => {
    expect(narrowHighlights(all, color, query).map((one) => one.startOffset)).toEqual(kept);
  });

  it.each([
    [false, '', ['x', 'y']],
    [true, '', ['y']],
    [false, 'EXAMPLE.com', ['x']],
    [false, 'kim calm', ['y']],
    [true, 'example', []],
  ])('keeps the articles (highlighted: %s) with %j in them', (highlighted, query, kept) => {
    const listed = [
      item('x'),
      item('y', { url: 'https://b.org/y', title: 'Calm', author: 'Kim', highlightCount: 2 }),
    ];
    expect(narrowArticles(listed, highlighted, query).map(({ id }) => id)).toEqual(kept);
  });
});
