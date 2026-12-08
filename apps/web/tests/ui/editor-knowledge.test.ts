/**
 * What the editor of a body and a body that is shown make of a vault's
 * notes: links by title that wait for their page (stub-links.ts), drawn
 * dashed outside code and made a page when pressed; and the questions of the
 * notes (note-query.ts), a code block of their own language drawn with what
 * it finds, kept as the code block it is. Runs a real editor in a simulated
 * page, without layout.
 */
import { Editor } from '@tiptap/core';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { bodyExtensions } from '$lib/editor/extensions.ts';
import { NOTE_QUERY_LANGUAGE, mountNoteQueries, noteQueryEntry } from '$lib/editor/note-query.ts';
import { renderBody } from '$lib/editor/render.ts';
import { toStoredDoc, validateDoc, type DocNode } from '$lib/editor/schema.ts';
import { STUB_CLASS } from '$lib/editor/stub-links.ts';
import {
  noteQueryHost,
  parseNoteQuery,
  type NoteQuestions,
} from '$lib/features/card/knowledge/note-query-host.ts';
import type { NoteRow } from '$lib/state/knowledge-types.ts';

import { code, doc, paragraph, text } from '../support/body-docs.ts';

let editor: Editor | undefined;

afterEach(() => {
  editor?.destroy();
  editor = undefined;
  document.body.replaceChildren();
});

function create(content: DocNode, options: Parameters<typeof bodyExtensions>[0] = {}): Editor {
  const host = document.body.appendChild(document.createElement('div'));
  editor = new Editor({ element: host, extensions: bodyExtensions(options), content });
  return editor;
}

const stubs = (target: Editor): HTMLElement[] =>
  Array.from(target.view.dom.querySelectorAll<HTMLElement>(`.${STUB_CLASS}`));

/** Presses the text at `pos` as a pointer would; whether the editor took the press. */
function press(target: Editor, pos: number): boolean {
  const event = new MouseEvent('click', { button: 0 });
  return Boolean(target.view.someProp('handleClick', (handle) => handle(target.view, pos, event)));
}

const ROW: NoteRow = {
  id: '01930000-0000-7000-8000-0000000c0001',
  title: 'Road plan',
  icon: '',
  containerId: '01930000-0000-7000-8000-0000000c0002',
  containerTitle: 'Handbook',
  createdAt: 1,
  updatedAt: 2,
  aliases: [],
  tags: ['project/road'],
  properties: [{ key: 'status', type: 'select', value: 'doing' }],
};

/** What a question asks of, and how it was asked. */
function questions() {
  const ask = vi.fn(() => Promise.resolve({ notes: [ROW], truncated: false }));
  const asked: NoteQuestions = { ask, href: (row) => `/pages/${row.id}`, open: vi.fn() };
  return { asked, ask };
}

describe('links by title that wait for their page', () => {
  const body = doc(
    paragraph(text('see [[Road plan|the plan]] now')),
    paragraph(text('[[In code]]', 'code')),
    code('text', '[[In a block]]'),
  );

  it('draws each dashed outside code, and makes its page when pressed', () => {
    const make = vi.fn();
    const target = create(body, { reference: { stubs: { maker: () => make, hint: 'Make it' } } });
    const [stub, ...more] = stubs(target);
    expect(more).toEqual([]);
    expect(stub?.textContent).toBe('[[Road plan|the plan]]');
    expect(stub?.getAttribute('style')).toContain('dashed');
    expect(stub?.title).toBe('Make it');
    // Inside the first paragraph, on the link.
    expect(press(target, 1 + 'see [['.length)).toBe(true);
    expect(make).toHaveBeenCalledWith('Road plan');
    // Beside it, a press is the editor's.
    expect(press(target, 2)).toBe(false);
    expect(make).toHaveBeenCalledTimes(1);
  });

  it('takes no press where the body is only read', () => {
    const make = vi.fn();
    const target = create(body, { reference: { stubs: { maker: () => make, hint: '' } } });
    target.setEditable(false);
    expect(stubs(target)).toHaveLength(1);
    expect(press(target, 1 + 'see [['.length)).toBe(false);
    expect(make).not.toHaveBeenCalled();
  });

  it('draws none, and takes no press, where no page can be made', () => {
    const target = create(body, { reference: { stubs: { maker: () => undefined, hint: '' } } });
    expect(stubs(target)).toEqual([]);
    expect(press(target, 1 + 'see [['.length)).toBe(false);
  });

  it('draws one typed as soon as it is closed, and keeps it the text it is', () => {
    const target = create(doc(paragraph()), {
      reference: { stubs: { maker: () => vi.fn(), hint: '' } },
    });
    target.commands.insertContent('[[New page');
    expect(stubs(target)).toEqual([]);
    target.commands.insertContent(']]');
    expect(stubs(target).map((each) => each.textContent)).toEqual(['[[New page]]']);
    expect(toStoredDoc(target.getJSON() as DocNode)).toEqual(doc(paragraph(text('[[New page]]'))));
  });
});

describe('questions of the notes', () => {
  const asked = code(NOTE_QUERY_LANGUAGE, '{"tagPrefix": "project"}');

  it('reads a question, an empty one as every page, and says what is not one', () => {
    expect(parseNoteQuery('')).toEqual({ ok: true, query: {} });
    expect(parseNoteQuery('{"limit": 5}')).toEqual({ ok: true, query: { limit: 5 } });
    expect(parseNoteQuery('[1]').ok).toBe(false);
    expect(parseNoteQuery('{').ok).toBe(false);
  });

  it('draws what one finds in the editor, and keeps the block a code block', async () => {
    const { asked: questioned, ask } = questions();
    const host = noteQueryHost(questioned);
    const target = create(doc(asked), { notes: () => host });
    expect(target.view.dom.querySelector('[data-note-query-block]')).not.toBeNull();
    await vi.waitFor(
      () => {
        expect(target.view.dom.querySelector('[data-note="' + ROW.id + '"]')).not.toBeNull();
      },
      { timeout: 3000 },
    );
    expect(ask).toHaveBeenCalledWith({ tagPrefix: 'project' }, expect.any(AbortSignal));
    expect(target.view.dom.textContent).toContain('doing');
    const stored = toStoredDoc(target.getJSON() as DocNode);
    expect(stored).toEqual(doc(asked));
    expect(validateDoc(stored)).toEqual([]);
  });

  it('shows its text and its fields once an editor that was read is written', async () => {
    const { asked: questioned } = questions();
    const host = noteQueryHost(questioned);
    const target = create(doc(asked), { notes: () => host });
    target.setEditable(false);
    const pre = (): HTMLElement | null =>
      target.view.dom.querySelector<HTMLElement>('[data-note-query-block] pre');
    await vi.waitFor(() => {
      expect(pre()?.hidden).toBe(true);
    });
    target.setEditable(true);
    await vi.waitFor(
      () => {
        expect(pre()?.hidden).toBe(false);
        expect(target.view.dom.querySelector('[data-testid="note-query-tag"]')).not.toBeNull();
      },
      { timeout: 3000 },
    );
  });

  it('is its text alone where nothing can ask, and other code is code', () => {
    const target = create(doc(asked, code('json', '{}')));
    expect(target.view.dom.querySelector('[data-testid="note-query"]')).toBeNull();
    expect(target.view.dom.querySelectorAll('pre:not([hidden])')).toHaveLength(2);
  });

  it('is put by the slash menu as a question of the pages changed last', () => {
    const target = create(doc(paragraph()));
    const entry = noteQueryEntry();
    expect(entry.words).toEqual(expect.arrayContaining(['bases', '노트 쿼리']));
    entry.run(target);
    const block = (target.getJSON() as DocNode).content?.find((node) => node.type === 'codeBlock');
    expect(block?.attrs?.language).toBe(NOTE_QUERY_LANGUAGE);
    const written = parseNoteQuery(block?.content?.[0]?.text ?? '');
    expect(written.ok && written.query.sortBy).toBe('updated_at');
  });

  it('draws what one finds where a body is shown, and gives its text back when gone', async () => {
    const rendered = renderBody(doc(asked));
    if (!rendered.ok) throw new Error('the body does not render');
    const element = document.body.appendChild(document.createElement('div'));
    element.append(rendered.fragment);
    const { asked: questioned } = questions();
    const undo = mountNoteQueries(element, noteQueryHost(questioned));
    const pre = element.querySelector('pre');
    expect(pre?.hidden).toBe(true);
    await vi.waitFor(
      () => {
        expect(element.querySelector('[data-note="' + ROW.id + '"]')).not.toBeNull();
      },
      { timeout: 3000 },
    );
    undo?.();
    expect(element.querySelector('[data-note-query]')).toBeNull();
    expect(pre?.hidden).toBe(false);
    expect(mountNoteQueries(element, undefined)).toBeUndefined();
  });
});
