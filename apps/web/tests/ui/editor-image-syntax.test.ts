/**
 * An image written as Markdown writes one, in the body itself: typed to its
 * last `)`, or pasted, it becomes the image (or file block) of the uploaded
 * file it names; what names none, and any address the page draws no image
 * from, stays the text it is.
 */
import { Editor } from '@tiptap/core';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { buildAttachmentLookup, type AttachmentInput } from '$lib/editor/attachments-markdown.ts';
import { bodyExtensions, type BodyExtensionOptions } from '$lib/editor/extensions.ts';
import { setFileSource, type FileSource } from '$lib/editor/files.ts';
import { markdownToBlocks } from '$lib/editor/markdown.ts';
import { sourceOf } from '$lib/editor/markdown-source.ts';
import { toStoredDoc, validateDoc, type DocNode } from '$lib/editor/schema.ts';

import {
  bullets,
  cell,
  code,
  doc,
  fileBlock,
  header,
  heading,
  image,
  item,
  paragraph,
  quote,
  row,
  table,
  text,
} from '../support/body-docs.ts';
import { chooseIn, pasteInto, typeInto } from '../support/editor-input.ts';

const PLAN = '01930000-0000-7000-8000-00000000f001';
const SPACED = '01930000-0000-7000-8000-00000000f002';
const REPORT = '01930000-0000-7000-8000-00000000f003';
const FILES: AttachmentInput[] = [
  { id: PLAN, name: 'plan.png' },
  { id: SPACED, name: '회의 화면 (1).png' },
  { id: REPORT, name: 'report.pdf' },
];

const loadAttachments = vi.fn(() => Promise.resolve(FILES));
let previous: FileSource;
let editor: Editor | undefined;

function create(content: DocNode[], options: BodyExtensionOptions = {}): Editor {
  editor?.destroy();
  editor = new Editor({
    element: document.createElement('div'),
    extensions: bodyExtensions({ loadAttachments, ...options }),
    content: doc(...content),
  });
  return editor;
}
/** An editor of an empty line with the caret in it. */
function line(options?: BodyExtensionOptions): Editor {
  const made = create([paragraph()], options);
  chooseIn(made, 1);
  return made;
}

beforeEach(() => {
  loadAttachments.mockClear();
  previous = setFileSource({
    url: (fileId) => `/api/v1/containers/board-1/files/${fileId}?t=1`,
    details: (fileId) => {
      const file = FILES.find(({ id }) => id === fileId);
      return Promise.resolve(file ? { name: file.name, size: 10 } : null);
    },
  });
});
afterEach(() => {
  editor?.destroy();
  editor = undefined;
  setFileSource(previous);
});

const stored = (target: Editor): DocNode => toStoredDoc(target.getJSON() as DocNode);
/** What the body is once every file asked for has been told. */
async function settled(target: Editor): Promise<DocNode> {
  await new Promise((resolve) => setTimeout(resolve, 5));
  expect(validateDoc(stored(target))).toEqual([]);
  return stored(target);
}

describe('typing an image as Markdown', () => {
  it('is the image once the last `)` is typed, and the writing goes on under it', async () => {
    const target = line();
    typeInto(target, '![the plan](attachments/plan.png');
    expect(loadAttachments).not.toHaveBeenCalled();
    typeInto(target, ')');
    expect(await settled(target)).toEqual(doc(image(PLAN, 'the plan'), paragraph()));
    typeInto(target, 'next');
    expect(stored(target)).toEqual(doc(image(PLAN, 'the plan'), paragraph(text('next'))));
  });

  it.each([
    ['a name with spaces and brackets', '![화면](<attachments/회의 화면 (1).png>)', SPACED, '화면'],
    ['a name with its spaces encoded', '![a](attachments/회의%20화면%20(1).png)', SPACED, 'a'],
    ['a path from here', '![a](./attachments/plan.png)', PLAN, 'a'],
    [
      'brackets in what it shows',
      '![the [first] plan](attachments/plan.png)',
      PLAN,
      'the [first] plan',
    ],
    ['a bracket behind a backslash', '![a \\] b](attachments/plan.png)', PLAN, 'a ] b'],
    ['a title', '![a](attachments/plan.png "Title")', PLAN, 'a'],
    ['nothing it shows', '![](attachments/plan.png)', PLAN, undefined],
    ['the address of a file here', `![a](/api/v1/containers/board-1/files/${PLAN})`, PLAN, 'a'],
  ])('takes %s', async (_kind, written, id, alt) => {
    const target = line();
    typeInto(target, written);
    expect(await settled(target)).toEqual(doc(image(id, alt), paragraph()));
  });

  it('is a file block for a file that is no picture', async () => {
    const target = line();
    typeInto(target, '![report](attachments/report.pdf)');
    expect(await settled(target)).toEqual(doc(fileBlock(REPORT), paragraph()));
  });

  it.each([
    ['a script', '![a](javascript:alert(1))'],
    ['data', '![a](data:image/png;base64,iVBORw0KGgo=)'],
    ['an image of another site', '![a](https://example.com/plan.png)'],
    ['a file of another board', `![a](/api/v1/containers/board-2/files/${PLAN})`],
    ['a file that is not here', '![a](attachments/gone.png)'],
    [
      'an address of a file there is none of',
      `![a](/api/v1/containers/board-1/files/${PLAN.replace('f001', 'f009')})`,
    ],
    ['a path out of the files', '![a](attachments/../plan.png)'],
    ['no address', '![a]()'],
    ['an image behind a backslash', '\\![a](attachments/plan.png)'],
  ])('leaves %s as it is written', async (_kind, written) => {
    const target = line();
    typeInto(target, written);
    expect((await settled(target)).content?.map(({ type }) => type)).toEqual(['paragraph']);
    expect(target.getText()).toBe(written);
  });

  it('is one step of the undo: the text again, which then stays', async () => {
    const target = line();
    typeInto(target, '![a](attachments/plan.png)');
    await settled(target);
    target.commands.undo();
    expect(await settled(target)).toEqual(doc(paragraph(text('![a](attachments/plan.png)'))));
    target.commands.redo();
    expect(stored(target)).toEqual(doc(image(PLAN, 'a'), paragraph()));
  });

  it('parts the line it is written in, and follows what is written meanwhile', async () => {
    let tell: (files: AttachmentInput[]) => void = () => undefined;
    const asked = new Promise<AttachmentInput[]>((resolve) => (tell = resolve));
    const target = create([paragraph(text('before  after'))], { loadAttachments: () => asked });
    chooseIn(target, 8);
    typeInto(target, '![a](attachments/plan.png)');
    await Promise.resolve();
    chooseIn(target, 1);
    typeInto(target, 'now, ');
    tell(FILES);
    expect(await settled(target)).toEqual(
      doc(paragraph(text('now, before')), image(PLAN, 'a'), paragraph(text('after'))),
    );
    // The caret stays where the reader is writing.
    typeInto(target, 'and ');
    expect(target.getText()).toContain('now, and before');
  });

  it('leaves it when it is written on in before the file is found', async () => {
    const target = line();
    typeInto(target, '![a](attachments/plan.png)');
    await Promise.resolve();
    chooseIn(target, 3);
    typeInto(target, 'x');
    expect(await settled(target)).toEqual(doc(paragraph(text('![xa](attachments/plan.png)'))));
  });

  it('stands under the first line of a list entry, in a quote and in a cell of a table', async () => {
    const listed = create([bullets(item(paragraph()))]);
    chooseIn(listed, 3);
    typeInto(listed, '![a](attachments/plan.png)');
    expect(await settled(listed)).toEqual(
      doc(bullets(item(paragraph(), image(PLAN, 'a'), paragraph()))),
    );

    const quoted = create([quote(paragraph())]);
    chooseIn(quoted, 2);
    typeInto(quoted, '![a](attachments/plan.png)');
    expect((await settled(quoted)).content?.[0]).toEqual(quote(image(PLAN, 'a'), paragraph()));

    const tabled = create([table(row(header({}, paragraph())), row(cell({}, paragraph())))]);
    chooseIn(tabled, 4);
    typeInto(tabled, '![a](attachments/plan.png)');
    expect(JSON.stringify(await settled(tabled))).toContain(PLAN);
  });

  it('is text in code and in a heading', async () => {
    const written = '![a](attachments/plan.png)';
    const block = create([code('md')]);
    chooseIn(block, 1);
    typeInto(block, written);
    expect(await settled(block)).toEqual(doc(code('md', written)));

    const mark = create([paragraph(text('x', 'code'))]);
    chooseIn(mark, 2);
    typeInto(mark, written);
    expect(await settled(mark)).toEqual(doc(paragraph(text(`x${written}`, 'code'))));

    const title = create([heading(2, text('x '))]);
    chooseIn(title, 3);
    typeInto(title, written);
    expect((await settled(title)).content?.[0]?.type).toBe('heading');
  });

  it('is text while suggesting: an image takes no suggestion mark', async () => {
    const target = line({
      suggest: { getMode: () => 'suggest', getAuthorId: () => PLAN, onRefused: () => undefined },
    });
    typeInto(target, '![a](attachments/plan.png)');
    await settled(target);
    expect(target.getText()).toBe('![a](attachments/plan.png)');
    expect(loadAttachments).not.toHaveBeenCalled();
  });

  it('is slow for no text', () => {
    const target = line();
    const long = '!['.repeat(2_000) + 'a'.repeat(4_000) + '![a](attachments/'.repeat(500);
    target.view.dispatch(target.state.tr.insertText(long));
    const from = performance.now();
    pasteInto(target, { 'text/plain': `${long})` });
    typeInto(target, ')');
    expect(performance.now() - from).toBeLessThan(1_000);
  });
});

describe('pasting an image as Markdown', () => {
  it('is the image, alone in a line', async () => {
    const target = line();
    pasteInto(target, { 'text/plain': '![the plan](attachments/plan.png)' });
    expect(await settled(target)).toEqual(doc(image(PLAN, 'the plan'), paragraph()));
  });

  it('is the images of a text that is Markdown, all in one step of the undo', async () => {
    const target = line();
    const pasted = [
      '# Title',
      '',
      'See ![one](attachments/plan.png) and ![two](<attachments/회의 화면 (1).png>).',
      '',
      '![gone](attachments/gone.png)',
    ].join('\n');
    pasteInto(target, { 'text/plain': pasted });
    expect(await settled(target)).toEqual(
      doc(
        heading(1, text('Title')),
        paragraph(text('See')),
        image(PLAN, 'one'),
        paragraph(text('and')),
        image(SPACED, 'two'),
        paragraph(text('.')),
        paragraph(text('![gone](attachments/gone.png)')),
      ),
    );
    expect(loadAttachments).toHaveBeenCalledTimes(1);
    target.commands.undo();
    expect(target.getText()).toContain('![one](attachments/plan.png)');
    expect(target.getText()).toContain('![two](<attachments/회의 화면 (1).png>)');
  });

  it('is the image when the text is dropped', async () => {
    const target = line();
    const written = '![a](attachments/plan.png)';
    target.view.dispatch(target.state.tr.insertText(written).setMeta('uiEvent', 'drop'));
    expect((await settled(target)).content?.[0]).toEqual(image(PLAN, 'a'));
  });

  it('is text when it is pasted as plain text', async () => {
    const target = line();
    const written = '![a](attachments/plan.png)';
    // As ProseMirror reads a paste with Shift held (`doPaste`).
    target.view.someProp('clipboardTextParser', (parse) =>
      parse(written, target.state.selection.$from, true, target.view),
    );
    target.view.dispatch(target.state.tr.insertText(written).setMeta('uiEvent', 'paste'));
    expect(await settled(target)).toEqual(doc(paragraph(text(written))));
  });
});

describe('an image there and back', () => {
  it.each([
    ['a plain name', PLAN, 'the plan'],
    ['a name with spaces and brackets', SPACED, '화면 [둘째] * 별'],
    ['nothing it shows', PLAN, undefined],
  ])('%s: written as Markdown and pasted, it is the same image', async (_kind, id, alt) => {
    const written = sourceOf([image(id, alt), paragraph(text('end'))], {
      titleOf: () => undefined,
      attachments: buildAttachmentLookup(FILES),
    }).text;
    expect(written).toContain('attachments/');
    const target = line();
    pasteInto(target, { 'text/plain': written });
    expect(await settled(target)).toEqual(doc(image(id, alt), paragraph(text('end'))));
  });

  it('a link around an image keeps its words and its address', () => {
    const { content } = markdownToBlocks('[![a](attachments/plan.png)](https://example.com/)', {
      keepImage: () => true,
    });
    expect(JSON.stringify(content)).toContain('https://example.com/');
  });
});
