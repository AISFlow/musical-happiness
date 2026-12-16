/**
 * A body as its Markdown and back (editor/markdown-source.ts,
 * MarkdownSourceEditor.svelte), with a real editor in a simulated page:
 * references, transclusions, math and callouts read back as they were, a
 * table stands as a line of its own and is put back whole, what the text
 * changed goes into the body alone, and ⌘⇧M / Ctrl+Shift+M goes from the
 * editor to the text and back.
 */
import { Editor } from '@tiptap/core';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { createRawSnippet, tick } from 'svelte';
import { afterEach, describe, expect, it } from 'vitest';

import { buildAttachmentLookup } from '$lib/editor/attachments-markdown.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import { setFileSource } from '$lib/editor/files.ts';
import {
  changedRange,
  commitMarkdownSource,
  readSource,
  sourceOf,
} from '$lib/editor/markdown-source.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import MarkdownSourceEditor from '$lib/features/card/MarkdownSourceEditor.svelte';

const PLAN = '0190a5b4-4f8b-7c3d-9e2f-0123456789ab';
const OTHER = '0190a5b4-4f8b-7c3d-9e2f-0123456789ac';
const TWIN = '0190a5b4-4f8b-7c3d-9e2f-0123456789ad';
const TITLES: Record<string, string> = { [PLAN]: 'Plan', [OTHER]: 'Other', [TWIN]: 'Plan' };

const editors: Editor[] = [];

function create(content: DocNode): Editor {
  const made = new Editor({
    element: document.createElement('div'),
    extensions: bodyExtensions({ history: true, transclusion: { allowed: true } }),
    content,
  });
  editors.push(made);
  return made;
}

afterEach(() => {
  cleanup();
  for (const made of editors.splice(0)) made.destroy();
});

const text = (value: string, marks?: DocNode['marks']): DocNode =>
  marks ? { type: 'text', text: value, marks } : { type: 'text', text: value };
const paragraph = (...content: DocNode[]): DocNode => ({ type: 'paragraph', content });

const BODY: DocNode = {
  type: 'doc',
  content: [
    { type: 'heading', attrs: { level: 2 }, content: [text('Steps')] },
    paragraph(
      text('See '),
      { type: 'reference', attrs: { id: PLAN } },
      text(' and '),
      text('bold', [{ type: 'bold' }]),
      text(' with '),
      { type: 'inlineMath', attrs: { latex: 'x^2' } },
    ),
    { type: 'callout', attrs: { tone: 'info' }, content: [paragraph(text('Mind it'))] },
    { type: 'transclusion', attrs: { id: PLAN, heading: 'Steps' } },
    { type: 'transclusion', attrs: { id: TWIN } },
    {
      type: 'table',
      content: [
        {
          type: 'tableRow',
          content: [{ type: 'tableCell', content: [paragraph(text('cell'))] }],
        },
      ],
    },
    { type: 'blockMath', attrs: { latex: 'a+b' } },
  ],
};

function namesOf(editor: Editor) {
  return {
    titleOf: (id: string) => TITLES[id],
    canonical: (node: DocNode) => editor.schema.nodeFromJSON(node).toJSON() as DocNode,
  };
}

describe('a body as Markdown', () => {
  it('writes what Markdown says and reads it back as it was', () => {
    const editor = create(BODY);
    const blocks = editor.getJSON().content as DocNode[];
    const source = sourceOf(blocks, namesOf(editor));
    expect(source.text).toContain('## Steps');
    expect(source.text).toContain('See [[Plan]] and **bold** with $x^2$');
    expect(source.text).toContain('> [!NOTE]\n> Mind it');
    expect(source.text).toContain('![[Plan#Steps]]');
    // A title another has already is written by the identifier.
    expect(source.text).toContain(`![[${TWIN}]]`);
    expect(source.text).toContain('%%fvoci:5%%');
    expect(source.text).toContain('$$a+b$$');
    const back = readSource(source.text, source);
    const canonical = namesOf(editor).canonical;
    expect(back.map(canonical)).toEqual(blocks.map(canonical));
  });

  it('leaves a name it does not know as text, and reads an identifier', () => {
    const editor = create(BODY);
    const source = sourceOf(editor.getJSON().content as DocNode[], namesOf(editor));
    const [read] = readSource(`[[Nothing]] and [[${OTHER}]]`, source);
    expect(read?.content).toEqual([
      text('[[Nothing]] and '),
      { type: 'reference', attrs: { id: OTHER } },
    ]);
  });

  it('changes only the blocks the text changed', () => {
    const editor = create(BODY);
    const blocks = editor.getJSON().content as DocNode[];
    const names = namesOf(editor);
    const source = sourceOf(blocks, names);
    const edited = source.text.replace('## Steps', '## Next steps');
    const range = changedRange(blocks, readSource(edited, source), blocks, names.canonical);
    expect(range).toEqual({ start: 0, end: 1, blocks: [expect.anything()] });
    expect(changedRange(blocks, readSource(source.text, source), blocks, names.canonical)).toBe(
      undefined,
    );
  });

  it('preserves literal placeholder paragraphs without duplicating block 0 and rejects invalid transclusion headings', () => {
    const editor = create({
      type: 'doc',
      content: [
        {
          type: 'table',
          content: [
            {
              type: 'tableRow',
              content: [{ type: 'tableCell', content: [paragraph(text('cell'))] }],
            },
          ],
        },
        paragraph(text('%%fvoci:0%%')),
        paragraph(text('%%fvoci:0%%', [{ type: 'bold' }])),
      ],
    });
    const blocks = editor.getJSON().content as DocNode[];
    const names = namesOf(editor);
    const source = sourceOf(blocks, names);
    expect(source.text).toContain('%%fvoci:0%%');
    expect(source.text).toContain('%%fvoci:1%%');
    const back = readSource(source.text, source);
    expect(back.map(names.canonical)).toEqual(blocks.map(names.canonical));

    // Over-long (>300 chars) or NUL-containing headings are rejected instead of building invalid transclusion nodes.
    const overlong = `![[Plan#${'a'.repeat(301)}]]`;
    const [rejected] = readSource(overlong, {
      blocks: [],
      labels: new Map([['Plan', PLAN]]),
    });
    expect(rejected?.type).toBe('paragraph');
    const [withNul] = readSource('![[Plan#Bad\0Heading]]', {
      blocks: [],
      labels: new Map([['Plan', PLAN]]),
    });
    expect(withNul?.type).toBe('paragraph');
  });
});

describe('what the text changed, beside what others changed meanwhile', () => {
  const [a, b, c, x] = ['A', 'B', 'C', 'X'].map((word) => paragraph(text(word))) as [
    DocNode,
    DocNode,
    DocNode,
    DocNode,
  ];
  const edited = paragraph(text('B, edited'));

  it('goes in after a block others put before it', () => {
    expect(changedRange([a, b, c], [a, edited, c], [x, a, b, c])).toEqual({
      start: 2,
      end: 3,
      blocks: [edited],
    });
  });

  it('goes in where it was when others deleted a block before it', () => {
    expect(changedRange([a, b, c], [a, edited, c], [b, c])).toEqual({
      start: 0,
      end: 1,
      blocks: [edited],
    });
  });

  it('goes in where it was when others changed what comes after it', () => {
    expect(changedRange([a, b, c], [a, edited, c], [a, b, x])).toEqual({
      start: 1,
      end: 2,
      blocks: [edited],
    });
  });

  it('is a conflict where others changed the same block', () => {
    expect(changedRange([a, b, c], [a, edited, c], [a, x, c])).toBe('conflict');
  });
});

describe('the switch between rich text and Markdown', () => {
  it('goes to the text and back with the keys, the change put in the body', async () => {
    const editor = create(BODY);
    render(MarkdownSourceEditor, {
      props: {
        editor,
        references: {
          shown: (id: string) => ({ title: TITLES[id] ?? '', icon: '', kind: 'page' as const }),
        },
        enabled: true,
        children: createRawSnippet(() => ({ render: () => '<div data-testid="rich">rich</div>' })),
      },
    });
    const host = screen.getByTestId('rich');
    await fireEvent.keyDown(host, { key: 'M', code: 'KeyM', ctrlKey: true, shiftKey: true });
    await tick();
    const area = await screen.findByTestId<HTMLTextAreaElement>('markdown-source');
    expect(area.value).toContain('![[Plan#Steps]]');
    expect(host.parentElement?.hidden).toBe(true);

    await fireEvent.input(area, {
      target: { value: area.value.replace('Mind it', 'Mind it well') },
    });
    await fireEvent.keyDown(area, { key: 'Tab', code: 'Tab' });
    await fireEvent.keyDown(area, { key: 'M', code: 'KeyM', metaKey: true, shiftKey: true });
    await tick();
    expect(screen.queryByTestId('markdown-source')).toBeNull();
    const json = JSON.stringify(editor.getJSON());
    expect(json).toContain('Mind it well');
    expect(json).toContain('"type":"table"');
    expect(json).toContain(`"id":"${PLAN}","heading":"Steps"`);
  });

  it('puts the text in when the room is about to be left, and only while in the text', async () => {
    const editor = create(BODY);
    let flush: (() => void) | undefined;
    render(MarkdownSourceEditor, {
      props: {
        editor,
        enabled: true,
        leaving: (given: () => void) => {
          flush = given;
          return () => {
            flush = undefined;
          };
        },
        children: createRawSnippet(() => ({ render: () => '<div data-testid="rich">rich</div>' })),
      },
    });
    expect(flush).toBeUndefined();
    await fireEvent.keyDown(screen.getByTestId('rich'), {
      key: 'M',
      code: 'KeyM',
      ctrlKey: true,
      shiftKey: true,
    });
    await tick();
    const area = await screen.findByTestId<HTMLTextAreaElement>('markdown-source');
    await fireEvent.input(area, {
      target: { value: area.value.replace('Mind it', 'Mind it now') },
    });
    flush?.();
    expect(JSON.stringify(editor.getJSON())).toContain('Mind it now');
    // Still in the text, nothing waiting: a second leave puts nothing in twice.
    flush?.();
    expect(JSON.stringify(editor.getJSON()).split('Mind it now')).toHaveLength(2);
    await fireEvent.keyDown(area, { key: 'M', code: 'KeyM', ctrlKey: true, shiftKey: true });
    await tick();
    expect(flush).toBeUndefined();
  });

  it('rejects documents exceeding MAX_TRANSCLUSIONS on commit, exits source when enabled turns false, and scopes first Escape to textarea', async () => {
    const editor = create(BODY);
    const parentEsc = { count: 0 };
    const { rerender } = render(MarkdownSourceEditor, {
      props: {
        editor,
        references: {
          shown: (id: string) => ({ title: TITLES[id] ?? '', icon: '', kind: 'page' as const }),
        },
        enabled: true,
        children: createRawSnippet(() => ({ render: () => '<div data-testid="rich">rich</div>' })),
      },
    });
    const host = screen.getByTestId('rich');
    host.parentElement?.parentElement?.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') parentEsc.count += 1;
    });
    await fireEvent.keyDown(host, { key: 'M', code: 'KeyM', ctrlKey: true, shiftKey: true });
    await tick();
    const area = await screen.findByTestId<HTMLTextAreaElement>('markdown-source');

    // First Escape unlocks Tab without closing an enclosing dialog; second Escape bubbles.
    await fireEvent.keyDown(area, { key: 'Escape', code: 'Escape' });
    expect(parentEsc.count).toBe(0);
    await fireEvent.keyDown(area, { key: 'Escape', code: 'Escape' });
    expect(parentEsc.count).toBe(1);

    // 21 transclusions fail `validateDoc` before dispatching to TipTap/Yjs.
    const tooMany = Array.from({ length: 21 }, () => `![[${PLAN}]]`).join('\n\n');
    await fireEvent.input(area, { target: { value: tooMany } });
    await fireEvent.keyDown(area, { key: 'M', code: 'KeyM', ctrlKey: true, shiftKey: true });
    await tick();
    expect(screen.getByRole('alert')).toBeTruthy();
    expect(screen.getByTestId('markdown-source')).toBeTruthy();

    // Losing edit permission while in source mode returns cleanly to rich view.
    await rerender({ enabled: false });
    await tick();
    expect(screen.queryByTestId('markdown-source')).toBeNull();
    expect(host.parentElement?.hidden).toBe(false);
  });

  it('is not offered while suggesting, and text shown then goes in as its edit', async () => {
    let mode: 'edit' | 'suggest' = 'edit';
    const editor = new Editor({
      element: document.createElement('div'),
      extensions: bodyExtensions({
        suggest: {
          getMode: () => mode,
          getAuthorId: () => '01930000-0000-7000-8000-00000000c001',
        },
      }),
      content: { type: 'doc', content: [paragraph(text('Mind it'))] },
    });
    editors.push(editor);
    const props = {
      editor,
      enabled: true,
      suggesting: false,
      children: createRawSnippet(() => ({ render: () => '<div data-testid="rich">rich</div>' })),
    };
    const { rerender } = render(MarkdownSourceEditor, { props });
    const host = screen.getByTestId('rich');
    await fireEvent.keyDown(host, { key: 'M', code: 'KeyM', ctrlKey: true, shiftKey: true });
    await tick();
    const area = await screen.findByTestId<HTMLTextAreaElement>('markdown-source');
    await fireEvent.input(area, { target: { value: 'Mind it well' } });

    // Suggesting starts with the text shown: it was written while editing.
    mode = 'suggest';
    await rerender({ ...props, suggesting: true });
    await tick();
    expect(screen.queryByTestId('markdown-source')).toBeNull();
    expect(editor.getText()).toBe('Mind it well');
    expect(JSON.stringify(editor.getJSON())).not.toContain('suggestion');

    // While suggesting, neither the keys nor the switch goes to the text.
    expect(screen.queryByTestId('body-mode-source')).toBeNull();
    await fireEvent.keyDown(host, { key: 'M', code: 'KeyM', ctrlKey: true, shiftKey: true });
    await tick();
    expect(screen.queryByTestId('markdown-source')).toBeNull();
  });

  it('keeps text that suggesting cannot take, and says so', async () => {
    let mode: 'edit' | 'suggest' = 'edit';
    const editor = new Editor({
      element: document.createElement('div'),
      extensions: bodyExtensions({
        transclusion: { allowed: true },
        suggest: {
          getMode: () => mode,
          getAuthorId: () => '01930000-0000-7000-8000-00000000c001',
        },
      }),
      content: {
        type: 'doc',
        content: [paragraph(text('Mind it')), { type: 'image', attrs: { fileId: 'photo.png' } }],
      },
    });
    editors.push(editor);
    const props = {
      editor,
      enabled: true,
      suggesting: false,
      children: createRawSnippet(() => ({ render: () => '<div data-testid="rich">rich</div>' })),
    };
    const { rerender } = render(MarkdownSourceEditor, { props });
    await fireEvent.keyDown(screen.getByTestId('rich'), {
      key: 'M',
      code: 'KeyM',
      ctrlKey: true,
      shiftKey: true,
    });
    await tick();
    const area = await screen.findByTestId<HTMLTextAreaElement>('markdown-source');
    // Text that cannot go in (21 transclusions) stays to be fixed when suggesting starts.
    const tooMany = Array.from({ length: 21 }, () => `![[${PLAN}]]`).join('\n\n');
    await fireEvent.input(area, { target: { value: tooMany } });
    mode = 'suggest';
    await rerender({ ...props, suggesting: true });
    await tick();
    expect(screen.getByTestId('markdown-source')).toBe(area);

    // Fixed while suggesting, it would take the image out, which no suggestion can hold.
    await fireEvent.input(area, { target: { value: 'Mind it' } });
    await fireEvent.keyDown(area, { key: 's', code: 'KeyS', ctrlKey: true });
    await tick();
    expect(screen.getByRole('alert')).toBeTruthy();
    expect(area.value).toBe('Mind it');
    expect(editor.state.doc.child(1).type.name).toBe('image');
  });
});

describe('CommonMark image and file attachments in Markdown source', () => {
  const PHOTO_1 = '0190a5b4-4f8b-7c3d-9e2f-000000000001';
  const PHOTO_2 = '0190a5b4-4f8b-7c3d-9e2f-000000000002';
  const OSAKA = '0190a5b4-4f8b-7c3d-9e2f-000000000003';
  const SPEC = '0190a5b4-4f8b-7c3d-9e2f-000000000004';
  const UNKNOWN = '0190a5b4-4f8b-7c3d-9e2f-000000000099';

  const lookup = buildAttachmentLookup([
    { id: PHOTO_1, name: 'photo.jpg' },
    { id: PHOTO_2, name: 'photo.jpg' },
    { id: OSAKA, name: '오사카 첫날.jpg' },
    { id: SPEC, name: 'spec_v1.pdf' },
  ]);

  it('round-trips images and files without %%fvoci:N%% and supports editing alt, reordering, deleting, and bare inputs', () => {
    const editor = create({
      type: 'doc',
      content: [
        { type: 'image', attrs: { fileId: PHOTO_1, alt: 'First *shot*' } },
        { type: 'image', attrs: { fileId: PHOTO_2 } },
        { type: 'image', attrs: { fileId: OSAKA, alt: '도톤보리' } },
        { type: 'file', attrs: { fileId: SPEC } },
        { type: 'image', attrs: { fileId: UNKNOWN } },
      ],
    });
    const names = { ...namesOf(editor), attachments: lookup };
    const blocks = editor.getJSON().content as DocNode[];
    const source = sourceOf(blocks, names);

    expect(source.text).toContain('![First \\*shot\\*](attachments/photo.jpg)');
    expect(source.text).toContain('![](<attachments/photo (2).jpg>)');
    expect(source.text).toContain('![도톤보리](<attachments/오사카 첫날.jpg>)');
    expect(source.text).toContain('[spec\\_v1.pdf](attachments/spec_v1.pdf)');
    // Known attachments emit zero tokens; only the unknown fileId falls back.
    expect(source.text).not.toContain('%%fvoci:0%%');
    expect(source.text).not.toContain('%%fvoci:1%%');
    expect(source.text).not.toContain('%%fvoci:2%%');
    expect(source.text).not.toContain('%%fvoci:3%%');
    expect(source.text).toContain('%%fvoci:4%%');

    expect(readSource(source.text, source).map(names.canonical)).toEqual(
      blocks.map(names.canonical),
    );

    // Edit alt, delete the second photo, reorder spec above osaka, and add a bare filename image.
    const edited = [
      '[spec_v1.pdf](attachments/spec_v1.pdf)',
      '![오사카](<attachments/오사카 첫날.jpg>)',
      '![짧은 입력](photo.jpg)',
    ].join('\n\n');
    const committed = commitMarkdownSource(editor, source, edited, names);
    expect(committed.ok).toBe(true);
    const nextBlocks = editor.getJSON().content as DocNode[];
    expect(nextBlocks).toEqual([
      { type: 'file', attrs: { fileId: SPEC } },
      { type: 'image', attrs: { fileId: OSAKA, alt: '오사카' } },
      { type: 'image', attrs: { fileId: PHOTO_1, alt: '짧은 입력' } },
    ]);
  });

  it('loads attachments via loadAttachments and fileDetails fallback in MarkdownSourceEditor', async () => {
    const previous = setFileSource({
      url: (id) => `/files/${id}`,
      details: (id) => Promise.resolve(id === SPEC ? { name: 'spec_v1.pdf', size: 128 } : null),
    });
    try {
      const editor = create({
        type: 'doc',
        content: [
          { type: 'image', attrs: { fileId: OSAKA, alt: '오사카' } },
          { type: 'file', attrs: { fileId: SPEC } },
        ],
      });
      render(MarkdownSourceEditor, {
        props: {
          editor,
          enabled: true,
          loadAttachments: () =>
            Promise.resolve([
              { id: PHOTO_1, name: 'photo.jpg' },
              { id: OSAKA, name: '오사카 첫날.jpg' },
            ]),
          children: createRawSnippet(() => ({
            render: () => '<div data-testid="rich">rich</div>',
          })),
        },
      });

      await fireEvent.click(screen.getByTestId('body-mode-source'));
      const area = await screen.findByTestId<HTMLTextAreaElement>('markdown-source');
      expect(area.value).toBe(
        '![오사카](<attachments/오사카 첫날.jpg>)\n\n[spec\\_v1.pdf](attachments/spec_v1.pdf)',
      );
      expect(area.value).not.toContain('%%fvoci:');

      await fireEvent.input(area, {
        target: {
          value: [
            '![야경](<attachments/오사카 첫날.jpg>)',
            '[spec_v1.pdf](attachments/spec_v1.pdf)',
            '![짧은 입력](photo.jpg)',
          ].join('\n\n'),
        },
      });
      await fireEvent.click(screen.getByTestId('body-mode-rich'));
      await tick();

      expect(screen.queryByTestId('markdown-source')).toBeNull();
      expect(editor.getJSON().content).toEqual([
        { type: 'image', attrs: { fileId: OSAKA, alt: '야경' } },
        { type: 'file', attrs: { fileId: SPEC } },
        { type: 'image', attrs: { fileId: PHOTO_1, alt: '짧은 입력' } },
      ]);
    } finally {
      setFileSource(previous);
    }
  });

  it('round-trips tricky filenames with spaces, %XX, HTML entities, and backslashes without %%fvoci:N%%', () => {
    const names = [
      { id: '0190a5b4-4f8b-7c3d-9e2f-000000000010', name: 'photo.jpg' },
      { id: '0190a5b4-4f8b-7c3d-9e2f-000000000011', name: 'photo.jpg ' },
      { id: '0190a5b4-4f8b-7c3d-9e2f-000000000012', name: 'a b.png' },
      { id: '0190a5b4-4f8b-7c3d-9e2f-000000000013', name: 'a%20b.png' },
      { id: '0190a5b4-4f8b-7c3d-9e2f-000000000014', name: 'a%2Fb.png' },
      { id: '0190a5b4-4f8b-7c3d-9e2f-000000000015', name: 'a&b.pdf' },
      { id: '0190a5b4-4f8b-7c3d-9e2f-000000000016', name: 'a&amp;b.pdf' },
      { id: '0190a5b4-4f8b-7c3d-9e2f-000000000017', name: 'foo\\bar.png' },
      { id: '0190a5b4-4f8b-7c3d-9e2f-000000000018', name: 'foo bar\\' },
    ];
    const editor = create({
      type: 'doc',
      content: names.map((f) =>
        f.name.endsWith('.pdf')
          ? { type: 'file', attrs: { fileId: f.id } }
          : { type: 'image', attrs: { fileId: f.id } },
      ),
    });
    const sourceNames = { ...namesOf(editor), attachments: buildAttachmentLookup(names) };
    const blocks = editor.getJSON().content as DocNode[];
    const source = sourceOf(blocks, sourceNames);
    expect(source.text).not.toContain('%%fvoci:');
    expect(readSource(source.text, source).map(sourceNames.canonical)).toEqual(
      blocks.map(sourceNames.canonical),
    );
  });

  it('preserves dirty edits when clicking body-mode-source while already in source mode', async () => {
    const editor = create({ type: 'doc', content: [paragraph(text('Initial'))] });
    render(MarkdownSourceEditor, {
      props: {
        editor,
        enabled: true,
        loadAttachments: () => Promise.resolve([{ id: PHOTO_1, name: 'photo.jpg' }]),
        children: createRawSnippet(() => ({ render: () => '<div data-testid="rich">rich</div>' })),
      },
    });
    await fireEvent.click(screen.getByTestId('body-mode-source'));
    const area = await screen.findByTestId<HTMLTextAreaElement>('markdown-source');
    await fireEvent.input(area, { target: { value: 'Unsaved local draft' } });

    await fireEvent.click(screen.getByTestId('body-mode-source'));
    await tick();
    expect(area.value).toBe('Unsaved local draft');
  });

  it('refreshes attachments on conflict reread and Ctrl+S when a collaborator adds a new file, and cancels pending open when disabled', async () => {
    const REMOTE = '0190a5b4-4f8b-7c3d-9e2f-000000000055';
    let files = [{ id: PHOTO_1, name: 'photo.jpg' }];
    const editor = create({
      type: 'doc',
      content: [paragraph(text('Line one')), paragraph(text('Line two'))],
    });
    render(MarkdownSourceEditor, {
      props: {
        editor,
        enabled: true,
        loadAttachments: () => Promise.resolve([...files]),
        children: createRawSnippet(() => ({ render: () => '<div data-testid="rich">rich</div>' })),
      },
    });

    await fireEvent.click(screen.getByTestId('body-mode-source'));
    const area = await screen.findByTestId<HTMLTextAreaElement>('markdown-source');

    // Collaborator uploads a new file and appends it while we edit the first paragraph (non-conflicting).
    files = [...files, { id: REMOTE, name: 'collab.png' }];
    editor.commands.setContent({
      type: 'doc',
      content: [
        paragraph(text('Line one')),
        paragraph(text('Line two')),
        { type: 'image', attrs: { fileId: REMOTE } },
      ],
    });
    await fireEvent.input(area, { target: { value: 'Line one edited\n\nLine two' } });
    await fireEvent.keyDown(area, { key: 's', code: 'KeyS', ctrlKey: true });
    await waitFor(() => {
      expect(area.value).toContain('![](attachments/collab.png)');
    });
    expect(area.value).not.toContain('%%fvoci:');

    // Now simulate a conflict with another collaborator upload and verify reread refreshes attachments.
    const REMOTE_2 = '0190a5b4-4f8b-7c3d-9e2f-000000000056';
    files = [...files, { id: REMOTE_2, name: 'conflict.pdf' }];
    editor.commands.setContent({
      type: 'doc',
      content: [paragraph(text('Remote rewrite')), { type: 'file', attrs: { fileId: REMOTE_2 } }],
    });
    await fireEvent.input(area, { target: { value: 'My conflicting edit' } });
    await fireEvent.keyDown(area, { key: 's', code: 'KeyS', ctrlKey: true });
    const rereadBtn = await screen.findByTestId('markdown-source-reread');
    await fireEvent.click(rereadBtn);
    await waitFor(() => {
      expect(area.value).toContain('[conflict.pdf](attachments/conflict.pdf)');
    });
    expect(area.value).not.toContain('%%fvoci:');

    // Transient disconnect while toSource() awaits loadAttachments cancels the stale open.
    cleanup();
    let releaseList: ((rows: { id: string; name: string }[]) => void) | undefined;
    const editor2 = create({ type: 'doc', content: [paragraph(text('Stale check'))] });
    const props2 = {
      editor: editor2,
      enabled: true,
      loadAttachments: () =>
        new Promise<{ id: string; name: string }[]>((resolve) => {
          releaseList = resolve;
        }),
      children: createRawSnippet(() => ({ render: () => '<div data-testid="rich2">rich</div>' })),
    };
    const { rerender } = render(MarkdownSourceEditor, { props: props2 });
    await fireEvent.click(screen.getByTestId('body-mode-source'));
    await waitFor(() => {
      expect(releaseList).toBeDefined();
    });
    await rerender({ ...props2, enabled: false });
    await rerender({ ...props2, enabled: true });
    releaseList?.([]);
    await tick();
    expect(screen.queryByTestId('markdown-source')).toBeNull();
  });
});
