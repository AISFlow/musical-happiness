/**
 * "Copy Markdown": a body as GitHub's Markdown, for another tool. What it
 * says is checked as text, and against the app's own reader, which reads the
 * same Markdown: a body made of what Markdown has comes back the same.
 */
import { Editor } from '@tiptap/core';
import { describe, expect, it } from 'vitest';

import {
  buildAttachmentLookup,
  resolveAttachmentTarget,
} from '$lib/editor/attachments-markdown.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import { markdownToBlocks } from '$lib/editor/markdown.ts';
import { markdownCopyOf, type CopyNames } from '$lib/editor/markdown-copy.ts';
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
import { templateDocuments } from '../support/templates.ts';

const ID = '01930000-0000-7000-8000-00000000f001';
const SPACED = '01930000-0000-7000-8000-00000000f002';
const PAGE = '01930000-0000-7000-8000-00000000d001';
const HIDDEN = '01930000-0000-7000-8000-00000000d002';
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
