/**
 * "Copy Markdown": a body as GitHub's Markdown, for another tool. What it
 * says is checked as text, and against the app's own reader, which reads the
 * same Markdown: a body made of what Markdown has comes back the same.
 */
import { Editor, getSchema } from '@tiptap/core';
import fc from 'fast-check';
import { describe, expect, it } from 'vitest';

import {
  buildAttachmentLookup,
  resolveAttachmentTarget,
} from '$lib/editor/attachments-markdown.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import { markdownToBlocks } from '$lib/editor/markdown.ts';
import { markdownCopyOf, type CopyNames } from '$lib/editor/markdown-copy.ts';
import { pastedMarkdown } from '$lib/editor/markdown-paste.ts';
import { toStoredDoc, type DocNode } from '$lib/editor/schema.ts';
import { m } from '$lib/i18n/paraglide/messages.js';

import {
  actionButton,
  boardView,
  bookmarkCard,
  bullets,
  callout,
  cell,
  code,
  column,
  columns,
  doc,
  fileBlock,
  header,
  heading,
  image,
  item,
  lineBreak,
  link,
  math,
  mathBlock,
  mention,
  numbered,
  paragraph,
  PEOPLE,
  quote,
  reference,
  row,
  rule,
  suggestedDelete,
  suggestedInsert,
  syncedBlock,
  table,
  task,
  tasks,
  text,
  toggle,
  transclusion,
} from '../support/body-docs.ts';
import { growthOverLinear } from '../support/growth.ts';
import { templateDocuments } from '../support/templates.ts';

const ID = '01930000-0000-7000-8000-00000000f001';
const SPACED = '01930000-0000-7000-8000-00000000f002';
const PAGE = '01930000-0000-7000-8000-00000000d001';
const HIDDEN = '01930000-0000-7000-8000-00000000d002';
const ADDRESS = 'https://a.test/x';
const [PERSON = ''] = Object.keys(PEOPLE);

const attachments = buildAttachmentLookup([
  { id: ID, name: 'plan.png' },
  { id: SPACED, name: 'the report (1).pdf' },
]);
const NAMES: CopyNames = {
  person: (id) => PEOPLE[id] ?? id,
  page: (id) =>
    id === PAGE ? { title: 'Plan [B]', href: 'https://fvoci.test/w/1/p/2' } : undefined,
  attachments,
};
const copied = (...content: DocNode[]): string => markdownCopyOf(content, NAMES);

/** The body as the editor would store it: attributes at their defaults left out. */
function canonical(content: readonly DocNode[]): DocNode[] {
  const editor = new Editor({
    element: document.createElement('div'),
    extensions: bodyExtensions(),
    content: doc(...content),
  });
  const { content: held } = toStoredDoc(editor.getJSON() as DocNode);
  editor.destroy();
  return held ?? [];
}

/** The addresses GitHub links in text: each up to a `<` or a space of ASCII, less the signs at its end. */
const linkedByGitHub = (markdown: string): string[] =>
  Array.from(markdown.matchAll(/(?:https?:\/\/|www\.)[^\t-\r <]*/gi), ([address]) =>
    address.replace(/[?!.,:*_~'"]+$/, ''),
  );

function readBack(markdown: string): DocNode[] {
  const { content } = markdownToBlocks(markdown, {
    resolveAttachment: (href, kind) => {
      // A file of a template is known by its name alone, which is its identifier there.
      const fileId = resolveAttachmentTarget(href, attachments) ?? href.split('attachments/')[1];
      return fileId === undefined
        ? undefined
        : { kind: kind === 'image' ? 'image' : 'file', fileId };
    },
  });
  return canonical(content);
}

describe('a body copied as Markdown', () => {
  it('is what a person would write', () => {
    expect(
      copied(
        heading(1, text('Release '), text('1.2', 'code')),
        paragraph(
          text('Ship it '),
          text('today', 'bold'),
          text(', see '),
          text('the plan', link('https://a.test/x')),
          text('.'),
        ),
        tasks(
          task(true, paragraph(text('Write'))),
          task(
            false,
            paragraph(text('Test')),
            bullets(item(paragraph(text('unit'))), item(paragraph(text('e2e')))),
          ),
        ),
        numbered(3, item(paragraph(text('three'))), item(paragraph(text('four')))),
        quote(paragraph(text('said'))),
        code('ts', 'const a = 1;'),
        rule(),
        table(
          row(header({}, paragraph(text('Name'))), header({}, paragraph(text('Value')))),
          row(cell({}, paragraph(text('a|b'))), cell({}, paragraph(text('x', 'code')))),
        ),
      ),
    ).toBe(
      [
        '# Release `1.2`',
        '',
        'Ship it **today**, see [the plan](https://a.test/x).',
        '',
        '- [x] Write',
        '- [ ] Test',
        '  - unit',
        '  - e2e',
        '',
        '3. three',
        '4. four',
        '',
        '> said',
        '',
        '```ts',
        'const a = 1;',
        '```',
        '',
        '---',
        '',
        '| Name | Value |',
        '| --- | --- |',
        '| a\\|b | `x` |',
        '',
      ].join('\n'),
    );
  });

  it('names what Markdown has no words for, and leaves no mark of this app', () => {
    const markdown = copied(
      paragraph(
        text('Ask '),
        mention(PERSON),
        text(' about '),
        reference(PAGE),
        text(' and '),
        reference(HIDDEN),
      ),
      transclusion(PAGE, 'Goals'),
      columns(column(paragraph(text('left'))), column(paragraph(text('right')))),
      callout('warn', paragraph(text('careful'))),
      toggle([text('More & <less>', 'bold')], paragraph(text('hidden'))),
      boardView(HIDDEN),
      syncedBlock(HIDDEN),
      actionButton('Start', '[]'),
      bookmarkCard({ url: 'https://a.test/(x)', domain: 'a.test', title: 'A *site*' }),
      mathBlock('a^2'),
    );
    expect(markdown).toBe(
      [
        'Ask @김하늘 about [Plan \\[B\\]](https://fvoci.test/w/1/p/2) and ' +
          m.editor_reference_unseen(),
        '[Plan \\[B\\] › Goals](https://fvoci.test/w/1/p/2)',
        'left',
        'right',
        '> [!WARNING]\n> careful',
        '<details>\n<summary>More &amp; &lt;less&gt;</summary>\n\nhidden\n\n</details>',
        `*${m.editor_slash_board_view()}*`,
        `*${m.editor_slash_synced_block()}*`,
        '*Start*',
        '[A \\*site\\*](<https://a.test/(x)>)',
        '$$a^2$$\n',
      ].join('\n\n'),
    );
    expect(markdown).not.toMatch(/%%fvoci|:::|\[\[|fvoci:\/\//);
    expect(markdown).not.toContain(HIDDEN);
  });

  it('writes the files by their names under attachments/, and they come back', () => {
    const body = [
      image(ID, 'the [first] plan'),
      fileBlock(SPACED),
      image(ID),
      paragraph(text('end')),
    ];
    expect(copied(...body)).toBe(
      '![the \\[first\\] plan](attachments/plan.png)\n\n' +
        '[the report (1).pdf](<attachments/the report (1).pdf>)\n\n' +
        '![](attachments/plan.png)\n\nend\n',
    );
    expect(readBack(copied(...body))).toEqual(canonical(body));
  });

  it('leaves a suggested insertion out and keeps what is suggested to go', () => {
    expect(
      copied(
        paragraph(text('stays '), text('added', suggestedInsert), text('goes', suggestedDelete)),
        paragraph(text('all new', suggestedInsert)),
      ),
    ).toBe('stays goes\n');
  });

  it('writes an address that is its own words bare, where Markdown reads it so', () => {
    const address = 'https://a.test/x';
    const bare = text(address, link(address));
    expect(copied(paragraph(text('see '), bare, text(' now')))).toBe(`see ${address} now\n`);
    expect(copied(paragraph(bare, text('에서')))).toBe(`[${address}](${address})에서\n`);
  });

  it('gives every column of a table with merged cells its place', () => {
    expect(
      copied(
        table(
          row(header({ colspan: 2 }, paragraph(text('wide'))), header({}, paragraph(text('c')))),
          row(
            cell({ rowspan: 2 }, paragraph(text('tall'))),
            cell({}, paragraph(text('1'))),
            cell({}, paragraph(text('2'))),
          ),
          row(
            cell({}, bullets(item(paragraph(text('3'))), item(paragraph(text('4'))))),
            cell({}, code('js', 'a |\n b')),
          ),
        ),
      ),
    ).toBe(
      [
        '| wide |  | c |',
        '| --- | --- | --- |',
        '| tall | 1 | 2 |',
        '|  | 3 4 | `a \\| b` |',
        '',
      ].join('\n'),
    );
  });

  it.each<[string, DocNode[], string]>([
    ['bold that ends in a sign', [text('중요!', 'bold'), text('는')], '<strong>중요!</strong>는'],
    ['bold that ends in a bracket', [text('A(1)', 'bold'), text('을')], '<strong>A(1)</strong>을'],
    ['italics that end in a sign', [text('확인?', 'italic'), text('이')], '<em>확인?</em>이'],
    ['bold in quotation marks', [text('"단어"', 'bold'), text('는')], '<strong>"단어"</strong>는'],
    ['a letter before it', [text('그는'), text('"예"', 'italic')], '그는<em>"예"</em>'],
    ['struck text', [text('“값”', 'strike'), text('이')], '<del>“값”</del>이'],
    ['bold italics', [text('네!', 'bold', 'italic'), text('를')], '<strong>*네!*</strong>를'],
    ['English', [text('really?', 'bold'), text('s')], '<strong>really?</strong>s'],
    ['a backslash before it', [text('\\는'), text('(a)', 'bold')], '\\는<strong>(a)</strong>'],
    [
      'a mark inside that is a tag itself',
      [text('가'), text('(나)', 'bold', 'strike'), text('다', 'bold'), text('라')],
      '가<strong><del>(나)</del>다</strong>라',
    ],
    [
      'bold that touches italics',
      [text('가', 'italic'), text('(나)', 'bold', 'italic'), text('다', 'bold')],
      '_가_**<em>(나)</em>다**',
    ],
    [
      'one letter between two marks',
      [text('는'), text('가', 'bold'), text('(b)', 'strike', 'bold')],
      '는**가<del>(b)</del>**',
    ],
    // GitHub looks past the `~` for the letter; `marked` does, too.
    [
      'a mark right before struck text',
      [text('중요!', 'bold'), text('취소', 'strike')],
      '<strong>중요!</strong>~~취소~~',
    ],
    [
      'a mark right after struck text',
      [text('취소', 'strike'), text('(중요)', 'bold')],
      '~~취소~~<strong>(중요)</strong>',
    ],
  ])('writes a mark in HTML where Markdown has none: %s', (_kind, line, written) => {
    expect(copied(paragraph(...line))).toBe(`${written}\n`);
    expect(readBack(written)).toEqual(canonical([paragraph(...line)]));
  });

  it.each<[string, DocNode[], string]>([
    ['letters on both sides', [text('가'), text('나', 'bold'), text('다')], '가**나**다'],
    ['a letter at its end', [text('중요', 'bold'), text('는')], '**중요**는'],
    ['a space after it', [text('중요!', 'bold'), text(' 는')], '**중요!** 는'],
    ['a sign after it', [text('중요!', 'bold'), text(', 꼭')], '**중요!**, 꼭'],
    ['the end of the line', [text('꼭 '), text('확인?', 'italic')], '꼭 *확인?*'],
    ['spaces around', [text('a '), text('"b"', 'bold'), text(' c')], 'a **"b"** c'],
    ['a sign before a letter in ASCII', [text('(a', 'bold'), text('b')], '**(a**b'],
  ])('writes a mark in its signs where Markdown reads them: %s', (_kind, line, written) => {
    expect(copied(paragraph(...line))).toBe(`${written}\n`);
    expect(readBack(written)).toEqual(canonical([paragraph(...line)]));
  });

  it('has a reason for the tags: Markdown reads the signs there as letters', () => {
    for (const letters of [
      '**중요!**는',
      '**A(1)**을',
      '*확인?*이',
      '그는*"예"*',
      '**중요!**~~취소~~',
    ]) {
      expect(JSON.stringify(readBack(letters)), letters).not.toMatch(/bold|italic/);
    }
  });

  it.each<[string, DocNode[], string]>([
    [
      'a link after it',
      [text('중요!', 'bold'), text('https://b.test'), text('manual', link(ADDRESS))],
      `<strong>중요!</strong>https\\://b.test[manual](${ADDRESS})`,
    ],
    ['a mark it ends in', [text('https://b.test', 'bold'), text('는')], '**https\\://b.test**는'],
    ['a mark after it', [text('www.b.test'), text('굵게', 'bold')], 'www\\.b.test**굵게**'],
    ['code after it', [text('http://b.test'), text('x', 'code')], 'http\\://b.test`x`'],
    ['a sign escaped in it', [text('https://b.test/~user')], 'https\\://b.test/\\~user'],
    // Neither space ends an address to GitHub.
    [
      'a mark after a no-break space',
      [text('https://b.test/a\u00A0'), text('굵게', 'bold')],
      'https\\://b.test/a\u00A0**굵게**',
    ],
    [
      'a mark after an ideographic space',
      [text('https://b.test/a\u3000'), text('굵게', 'bold')],
      'https\\://b.test/a\u3000**굵게**',
    ],
  ])('makes no link of an address in the text that would take %s', (_kind, line, written) => {
    expect(copied(paragraph(...line))).toBe(`${written}\n`);
    expect(readBack(written)).toEqual(canonical([paragraph(...line)]));
  });

  it('leaves an address as it is where nothing would be taken', () => {
    for (const line of [
      [text('see https://b.test now')],
      [text('https://b.test', 'bold'), text(' 는')],
      [text('https://b.test', 'bold'), text(', 꼭')],
      // A tag ends an address.
      [text('https://b.test'), text('(a)', 'bold')],
    ]) {
      expect(copied(paragraph(...line))).toContain('https://b.test');
    }
  });

  it.each<[string, DocNode, string]>([
    ['text', text('\u00A0뒤'), '\u00A0뒤'],
    ['code', text(' x', 'code'), '` x`'],
    ['another link', text(' x', link(ADDRESS)), `[ x](${ADDRESS})`],
  ])(
    'writes a link in brackets where a space does not end its address: %s',
    (_kind, next, written) => {
      const address = 'https://b.test/a';
      const line = paragraph(text(address, link(address)), next);
      expect(copied(line)).toBe(`[${address}](${address})${written}\n`);
      expect(readBack(copied(line))).toEqual(canonical([line]));
    },
  );

  describe('a line break', () => {
    const address = 'https://b.test/a';
    const next = [lineBreak(), text('next')];

    it.each<[string, DocNode[], DocNode[], string]>([
      ['plain', [text(address)], [text(address, link(address))], address],
      ['linked', [text(address, link(address))], [text(address, link(address))], address],
      ['bold', [text(address, 'bold')], [text(address, 'bold', link(address))], `**${address}**`],
    ])('leaves the address before it alone: %s', (_kind, line, pasted, written) => {
      const title = heading(2, text('Links'));
      const markdown = copied(title, paragraph(text('see '), ...line, ...next));
      // Two spaces: a backslash would be the end of the address, and hide the signs of the mark.
      expect(markdown).toBe(`## Links\n\nsee ${written}  \nnext\n`);
      expect(linkedByGitHub(markdown)).toEqual([address]);
      const schema = getSchema(bodyExtensions());
      expect(pastedMarkdown(markdown, schema)?.map((node) => node.toJSON() as DocNode)).toEqual(
        canonical([title, paragraph(text('see '), ...pasted, ...next)]).map(
          (node) => schema.nodeFromJSON(node).toJSON() as DocNode,
        ),
      );
    });

    it.each<[string, DocNode[], string]>([
      ['an address and a space', [text(`${address} `)], `${address}  `],
      ['an address and signs', [text(`(${address}).`)], `(${address}).  `],
      [
        'an address with a no-break space in it',
        [text(`${address}\u00A0x`)],
        `${address}\u00A0x  `,
      ],
      ['words after an address', [text(`${address} x`)], `${address} x\\`],
      ['a link', [text('plan', link(address), 'bold')], `[**plan**](${address})\\`],
      ['code', [text(address, 'code')], `\`${address}\`\\`],
      ['words', [text('a')], 'a\\'],
    ])('is a backslash but after an address: %s', (_kind, line, written) => {
      expect(copied(paragraph(...line, ...next))).toBe(`${written}\nnext\n`);
    });

    it('is not written where only spaces are after it', () => {
      expect(copied(paragraph(text('a'), lineBreak(), text(' '), lineBreak(), text(' ')))).toBe(
        'a\n',
      );
      expect(copied(paragraph(lineBreak(), text(' ')), paragraph(text('b')))).toBe('b\n');
    });
  });

  it('closes every mark, whatever letters, signs and addresses stand around it', () => {
    const letters = fc.constantFrom(
      ...Array.from('가는a1!?.,"()“”、€*_~<&\\ '),
      ...['https://b.test', 'www.b.test', 'http://b.test/a_b'],
    );
    const run = fc.record({
      words: fc.string({ unit: letters, minLength: 1, maxLength: 4 }),
      marks: fc.subarray(['bold', 'italic', 'strike']),
      linked: fc.boolean(),
      broken: fc.boolean(),
    });
    /**
     * Each letter of a paragraph with its marks. A space has none, and none is kept at the ends
     * of a line, nor a break at the end. An address in the text may come back as a link to itself.
     */
    const lettersOf = (nodes: readonly DocNode[] = []): string =>
      nodes
        .flatMap(({ type: kind, text: words = '', marks = [] }) => {
          if (kind === 'hardBreak') return ['\n'];
          const names = marks
            .filter(({ type, attrs }) => type !== 'link' || attrs?.href === ADDRESS)
            .map(({ type }) => type)
            .sort();
          return Array.from(words, (letter) =>
            letter === ' ' ? ' ' : `${letter}${names.join('+')};`,
          );
        })
        .join('')
        .replace(/ *\n */g, '\n')
        .replace(/^ +|[ \n]+$/g, '');
    fc.assert(
      fc.property(fc.array(run, { minLength: 1, maxLength: 5 }), (runs) => {
        const line = runs.flatMap(({ words, marks, linked, broken }) => [
          text(words, ...marks, ...(linked ? [link(ADDRESS)] : [])),
          ...(broken ? [lineBreak()] : []),
        ]);
        const written = copied(paragraph(...line));
        expect(written).not.toMatch(/&#/);
        const { content } = markdownToBlocks(written);
        expect(lettersOf(content[0]?.content), written).toBe(lettersOf(line));
      }),
      { numRuns: 1_000 },
    );
  });

  it('is pasted back as it was, its marks before a particle too', () => {
    const body = [
      heading(2, text('"공지"', 'bold'), text('는 여기')),
      paragraph(text('중요!', 'bold'), text('는 '), text('확인?', 'italic'), text('이')),
      bullets(
        item(paragraph(text('A(1)', 'bold'), text('을'))),
        item(paragraph(text('“값”', 'strike'), text('이'))),
      ),
      table(
        row(header({}, paragraph(text('이름'))), header({}, paragraph(text('값')))),
        row(
          cell({}, paragraph(text('네!', 'bold', 'italic'), text('를'))),
          cell({}, paragraph(text('a|b)', 'bold'), text('도'))),
        ),
      ),
    ];
    const schema = getSchema(bodyExtensions());
    const pasted = pastedMarkdown(copied(...body), schema);
    expect(pasted?.map((node) => node.toJSON() as DocNode)).toEqual(
      canonical(body).map((node) => schema.nodeFromJSON(node).toJSON() as DocNode),
    );
  });

  it.each<[string, DocNode[], string]>([
    ['a link', [text('hey!'), text('x', link(ADDRESS))], `hey\\![x](${ADDRESS})`],
    ['a page', [text('see!'), reference(PAGE)], 'see\\![Plan \\[B\\]](https://fvoci.test/w/1/p/2)'],
    ['no link', [text('hey!'), text('x', 'bold')], 'hey!**x**'],
  ])('makes no image of a `!` right before %s', (_kind, line, written) => {
    expect(copied(paragraph(...line))).toBe(`${written}\n`);
    expect(JSON.stringify(readBack(written))).not.toContain('"image"');
    expect(JSON.stringify(readBack(written))).toContain(`${line[0]?.text ?? ''}"`);
  });

  it('reads text as one that only a comment or a suggested deletion parts', () => {
    const parted = (first: string, second: string): string =>
      copied(paragraph(text(first), text(second, suggestedDelete)));
    expect(parted('a <', 'b> c')).toBe('a \\<b> c\n');
    expect(parted('&', 'amp;')).toBe('\\&amp;\n');
    expect(parted('snake_', 'case')).toBe('snake_case\n');
    expect(copied(paragraph(text('a', 'code'), text('b', 'code', suggestedDelete)))).toBe('`ab`\n');
    // Right before what is not text a `<` is escaped too.
    expect(copied(paragraph(text('<'), text('b', 'bold')))).toBe('\\<**b**\n');
    expect(copied(paragraph(text('1 < 2')))).toBe('1 \\< 2\n');
  });

  it('writes formulas with every backslash of theirs', () => {
    const line = [
      math('\\int f\\,dx'),
      text(' and '),
      math('\\{1,2\\}'),
      text(', '),
      math('a*b*c_1_'),
    ];
    const written = '$\\int f\\,dx$ and $\\{1,2\\}$, $a*b*c_1_$';
    expect(copied(paragraph(...line))).toBe(`${written}\n`);
    expect(readBack(written)).toEqual(canonical([paragraph(...line)]));
  });

  it('writes a block of code of any length', () => {
    const long = '` a '.repeat(160_000);
    expect(copied(code('md', long))).toBe(`\`\`\`md\n${long}\n\`\`\`\n`);
  });

  it('copies any number of links and of lines in one pass', () => {
    const times = (count: number, ...nodes: DocNode[]): DocNode[] =>
      Array.from({ length: count }, () => nodes).flat();
    const links = (count: number): DocNode =>
      paragraph(...times(count, text('a '), text('b', link(ADDRESS))));
    const lines = (count: number): DocNode =>
      paragraph(...times(count, text(ADDRESS), lineBreak()), text('end'));
    expect(copied(links(2))).toBe(`a [b](${ADDRESS})a [b](${ADDRESS})\n`);
    for (const make of [links, lines]) {
      expect(growthOverLinear(make, 16_000, copied), make.name).toBeLessThan(4);
    }
  }, 30_000);

  it.each<[string, DocNode[], string]>([
    [
      'without words, the box alone',
      [task(true, paragraph()), task(false, paragraph(text('b')))],
      '- [x] &nbsp;\n- [ ] b',
    ],
    [
      'that starts with code',
      [task(true, paragraph(), code('js', 'x\n\ny')), task(false, paragraph(text('b')))],
      '- [x] &nbsp;\n\n  ```js\n  x\n\n  y\n  ```\n- [ ] b',
    ],
    [
      'that starts with a list',
      [task(false, paragraph(), bullets(item(paragraph(text('a')))))],
      '- [ ] &nbsp;\n\n  - a',
    ],
  ])('keeps the box of a task %s', (_kind, entries, written) => {
    expect(copied(tasks(...entries))).toBe(`${written}\n`);
    expect(readBack(written)).toEqual(canonical([tasks(...entries)]));
  });

  it('keeps an entry that starts with a rule or with code an entry', () => {
    const body = [
      bullets(item(paragraph(), rule()), item(paragraph(), code('js', 'x')), item(paragraph())),
    ];
    expect(readBack(copied(...body))).toEqual(canonical(body));
  });

  describe('a bar in a cell', () => {
    const inCells = (...line: DocNode[]): DocNode =>
      table(
        row(header({}, paragraph(text('a'))), header({}, paragraph(text('b')))),
        row(cell({}, paragraph(...line)), cell({}, paragraph(text('next')))),
      );

    it.each<[string, DocNode[], string]>([
      ['of text', [text('a|b')], 'a\\|b'],
      ['of text behind a backslash', [text('a\\|b')], 'a\\\\\\|b'],
      ['of text behind two', [text('a\\\\|b')], 'a\\\\\\\\\\|b'],
      ['of code', [text('a|b', 'code')], '`a\\|b`'],
      ['of a formula', [math('|x|')], '$\\|x\\|$'],
      ['of a formula behind a break', [math('a\\\\|x')], '$a\\\\\\|x$'],
    ])('parts no cell: %s', (_kind, line, written) => {
      expect(copied(inCells(...line)).split('\n')[2]).toBe(`| ${written} | next |`);
      expect(readBack(copied(inCells(...line)))).toEqual(canonical([inCells(...line)]));
    });

    it('is written another way where Markdown has none for it', () => {
      // `\|` is a double bar in a formula, and so is `\Vert`.
      const norm = inCells(math('\\|x\\|'));
      expect(copied(norm).split('\n')[2]).toBe('| $\\Vert x\\Vert$ | next |');
      // No code in a cell holds a backslash and a bar: the letters stay, the mark does not.
      expect(readBack(copied(inCells(text('a\\|b', 'code'))))).toEqual(
        canonical([inCells(text('a\\|b'))]),
      );
    });
  });

  it('is empty for an empty body', () => {
    expect(copied(paragraph())).toBe('');
    expect(copied()).toBe('');
  });

  it.each<[string, DocNode[]]>([
    [
      'letters Markdown reads as marks',
      [
        paragraph(
          text(
            'a * b * c _d_ snake_case `x` ~~y~~ 3~5 [z](q) ![i](j) <b> a < b & &amp; $1 $2 C:\\dir \\* end\\',
          ),
        ),
      ],
    ],
    [
      'lines that start as other blocks do',
      [
        paragraph(text('# no heading')),
        paragraph(text('- no list')),
        paragraph(text('+ none')),
        paragraph(text('12. none')),
        paragraph(text('1) none')),
        paragraph(text('> no quote')),
        paragraph(text('---')),
        paragraph(text('| a |'), lineBreak(), text('| --- |')),
        paragraph(text('a'), lineBreak(), text('===')),
        paragraph(text('a'), lineBreak(), text('---')),
        paragraph(text(':::columns')),
        paragraph(text('```')),
        paragraph(text('-5 degrees #tag')),
      ],
    ],
    [
      'marks over one another',
      [
        paragraph(
          text('one', 'bold'),
          text(' '),
          text('two', 'bold', 'italic'),
          text(' '),
          text('three', 'italic'),
          text(' and '),
          text('four', 'strike'),
          text(' five ', link('https://a.test/?a=1&b=(2)')),
          text('six', link('https://a.test/?a=1&b=(2)'), 'bold'),
        ),
      ],
    ],
    [
      'code with backticks',
      [
        paragraph(text('a `b` c', 'code'), text(' '), text('`', 'code')),
        code('md', '```\nx\n```'),
        code(undefined),
      ],
    ],
    [
      'lists in a row and in one another',
      [
        bullets(
          item(
            paragraph(text('a')),
            numbered(undefined, item(paragraph(text('b')))),
            paragraph(text('c')),
          ),
        ),
        bullets(item(paragraph(text('d')), code('js', 'x\n\ny'))),
        tasks(task(false, paragraph(text('e')), numbered(4, item(paragraph(text('f')))))),
        numbered(1, item(paragraph(text('g')))),
        numbered(1, item(paragraph(text('h')))),
      ],
    ],
    ['a heading that ends in its mark', [heading(2, text('C #')), heading(3, text('# x'))]],
    [
      'quotes, callouts and a toggle',
      [
        quote(
          paragraph(text('a')),
          quote(paragraph(text('b'))),
          bullets(item(paragraph(text('c')))),
        ),
        callout('tip', paragraph(text('d')), paragraph(text('e'))),
        toggle([text('f')], heading(2, text('g')), paragraph(text('h'))),
      ],
    ],
    ['formulas', [paragraph(text('so '), math('E = mc^2'), text(' holds')), mathBlock('x^2')]],
  ])('comes back the same: %s', (_kind, body) => {
    expect(readBack(copied(...body))).toEqual(canonical(body));
  });

  it('says every word of the built-in templates, and comes to rest', () => {
    // A formula right before a letter (`$c^2$과`) is read back as text, so its marks are escaped then.
    const words = (markdown: string): string => markdown.replace(/\\(?=[$[\]])/g, '');
    for (const { card, doc: body } of templateDocuments()) {
      const once = copied(...(body.content ?? []));
      expect(words(copied(...readBack(once))), card).toBe(words(once));
    }
  });
});
