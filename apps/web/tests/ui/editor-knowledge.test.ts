/**
 * What the editor of a body and a body that is shown make of a vault's
 * notes: links by title that wait for their page (stub-links.ts), drawn
 * dashed outside code and made a page when pressed; and the questions of the
 * notes (note-query.ts), a code block of their own language drawn with what
 * it finds, kept as the code block it is. Runs a real editor in a simulated
 * page, without layout.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { Editor } from '@tiptap/core';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { bodyExtensions } from '$lib/editor/extensions.ts';
import {
  NOTE_QUERY_LANGUAGE,
  mountNoteQueries,
  noteQueryEntry,
  type NoteQueryHost,
} from '$lib/editor/note-query.ts';
import { renderBody } from '$lib/editor/render.ts';
import { toStoredDoc, validateDoc, type DocNode } from '$lib/editor/schema.ts';
import { STUB_CLASS } from '$lib/editor/stub-links.ts';
import { bodyReferences, type WikiBodiesPlace } from '$lib/features/card/body-references.ts';
import CanvasFiles from '$lib/features/canvas/CanvasFiles.svelte';
import NoteQueryBlock from '$lib/features/card/knowledge/NoteQueryBlock.svelte';
import PagePropertiesBar from '$lib/features/card/knowledge/PagePropertiesBar.svelte';
import UnlinkedMentions from '$lib/features/card/knowledge/UnlinkedMentions.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  noteQueryHost,
  parseNoteQuery,
  type NoteQuestions,
} from '$lib/features/card/knowledge/note-query-host.ts';
import type {
  Knowledge,
  NoteRow,
  PageFrontmatter,
  StubPageMade,
  UnlinkedMention,
} from '$lib/state/knowledge-types.ts';
import { BackendError } from '$lib/state/problems.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { code, doc, paragraph, text } from '../support/body-docs.ts';

let editor: Editor | undefined;

afterEach(() => {
  cleanup();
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

  it('takes no press and omits pointer cursor and hint where the body is only read', () => {
    const make = vi.fn();
    const target = create(body, { reference: { stubs: { maker: () => make, hint: 'Make it' } } });
    target.setEditable(false);
    const [stub] = stubs(target);
    expect(stub).toBeDefined();
    expect(stub?.getAttribute('style')).not.toContain('cursor: pointer');
    expect(stub?.getAttribute('title')).toBeNull();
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
    expect(pre?.hidden).toBe(false);
    await vi.waitFor(
      () => {
        expect(element.querySelector('[data-note="' + ROW.id + '"]')).not.toBeNull();
        expect(pre?.hidden).toBe(true);
      },
      { timeout: 3000 },
    );
    undo?.();
    expect(element.querySelector('[data-note-query]')).toBeNull();
    expect(pre?.hidden).toBe(false);
    expect(mountNoteQueries(element, undefined)).toBeUndefined();
  });

  it('keeps the source pre visible if the lazy query chunk fails to mount', () => {
    const rendered = renderBody(doc(asked));
    if (!rendered.ok) throw new Error('the body does not render');
    const element = document.body.appendChild(document.createElement('div'));
    element.append(rendered.fragment);
    const brokenHost: NoteQueryHost = {
      mount: () => ({ update: vi.fn(), destroy: vi.fn() }),
    };
    const undo = mountNoteQueries(element, brokenHost);
    expect(element.querySelector('pre')?.hidden).toBe(false);
    undo?.();

    const target = create(doc(asked), { notes: () => brokenHost });
    target.setEditable(false);
    expect(target.view.dom.querySelector<HTMLElement>('[data-note-query-block] pre')?.hidden).toBe(
      false,
    );
  });
});

describe('knowledge components and stub handlers', () => {
  function fakeWorkspace(overrides: Partial<Knowledge>): Workspace {
    const knowledge = overrides as Knowledge;
    return {
      info: { id: 'ws-1' },
      containers: [],
      backend: { knowledge },
      activeContainer: undefined,
      report: vi.fn(),
      onClose: () => vi.fn(),
    } as unknown as Workspace;
  }

  it('PagePropertiesBar saves integer and decimal number properties without coercion errors', async () => {
    let saved: PageFrontmatter | undefined;
    const putProperties = vi.fn((_w: string, _p: string, front: PageFrontmatter) => {
      saved = front;
      return Promise.resolve(front);
    });
    const workspace = fakeWorkspace({
      properties: vi.fn(() => Promise.resolve({ aliases: [], tags: [], properties: [] })),
      putProperties,
    });
    const joined = vi.fn();
    render(PagePropertiesBar, {
      props: {
        workspace,
        wikiId: 'wiki-1',
        pageId: 'page-1',
        canEdit: true,
        container: {
          writeJoined: <T>(write: () => Promise<T>) => {
            joined();
            return write();
          },
        },
      },
    });
    await vi.waitFor(() => {
      expect(screen.getByRole('button', { name: /add properties/i })).toBeTruthy();
    });
    await fireEvent.click(screen.getByRole('button', { name: /add properties/i }));
    await fireEvent.click(screen.getByRole('button', { name: /add a property/i }));

    const rows = screen.getAllByTestId('page-property-row');
    expect(rows).toHaveLength(2);
    const setNumberRow = async (row: HTMLElement, key: string, value: string) => {
      const nameInput = row.querySelector<HTMLInputElement>('input:not([type="checkbox"])');
      const kindSelect = row.querySelector<HTMLSelectElement>('select');
      if (!nameInput || !kindSelect) throw new Error('missing row inputs');
      await fireEvent.input(nameInput, { target: { value: key } });
      await fireEvent.change(kindSelect, { target: { value: 'number' } });
      const valInput = row.querySelector<HTMLInputElement>('input[type="number"]');
      expect(valInput?.getAttribute('step')).toBe('any');
      if (!valInput) throw new Error('missing number input');
      await fireEvent.input(valInput, { target: { value } });
    };
    const [firstRow, secondRow] = rows;
    if (!firstRow || !secondRow) throw new Error('missing property rows');
    await setNumberRow(firstRow, 'score', '42');
    await setNumberRow(secondRow, 'weight', '2.5');
    const form = firstRow.closest('form');
    if (!form) throw new Error('missing properties form');
    await fireEvent.submit(form);

    await vi.waitFor(() => {
      expect(putProperties).toHaveBeenCalledTimes(1);
    });
    expect(joined).toHaveBeenCalledTimes(1);
    expect(saved?.properties).toEqual([
      { key: 'score', type: 'number', value: 42 },
      { key: 'weight', type: 'number', value: 2.5 },
    ]);
  });

  it('PagePropertiesBar saves the other names as they were, a comma inside one', async () => {
    const putProperties = vi.fn((_w: string, _p: string, front: PageFrontmatter) =>
      Promise.resolve(front),
    );
    const workspace = fakeWorkspace({
      properties: vi.fn(() =>
        Promise.resolve({ aliases: ['Doe, Jane', 'J. Doe'], tags: ['person'], properties: [] }),
      ),
      putProperties,
    });
    render(PagePropertiesBar, {
      props: { workspace, wikiId: 'wiki-1', pageId: 'page-1', canEdit: true },
    });
    await vi.waitFor(() => {
      expect(screen.getByRole('button', { name: /edit properties/i })).toBeTruthy();
    });
    await fireEvent.click(screen.getByRole('button', { name: /edit properties/i }));
    const names = screen.getByTestId('page-aliases-input');
    expect((names as HTMLTextAreaElement).value).toBe('Doe, Jane\nJ. Doe');
    const form = names.closest('form');
    if (!form) throw new Error('missing properties form');
    await fireEvent.submit(form);

    await vi.waitFor(() => {
      expect(putProperties).toHaveBeenCalledTimes(1);
    });
    expect(putProperties.mock.calls[0]?.[2]).toEqual({
      aliases: ['Doe, Jane', 'J. Doe'],
      tags: ['person'],
      properties: [],
    });
  });

  it('PagePropertiesBar keeps a large save the server did not read, and says so plainly', async () => {
    const putProperties = vi.fn(() =>
      Promise.reject(
        new BackendError(429, {
          reason: 'large_bodies_busy',
          detail: 'Other large bodies hold every permit of the server.',
        }),
      ),
    );
    const workspace = fakeWorkspace({
      properties: vi.fn(() =>
        Promise.resolve({ aliases: ['긴 별칭'], tags: ['person'], properties: [] }),
      ),
      putProperties,
    });
    render(PagePropertiesBar, {
      props: { workspace, wikiId: 'wiki-1', pageId: 'page-1', canEdit: true },
    });
    await vi.waitFor(() => {
      expect(screen.getByRole('button', { name: /edit properties/i })).toBeTruthy();
    });
    await fireEvent.click(screen.getByRole('button', { name: /edit properties/i }));
    const names = screen.getByTestId('page-aliases-input');
    const form = names.closest('form');
    if (!form) throw new Error('missing properties form');
    await fireEvent.submit(form);

    await vi.waitFor(() => {
      expect(screen.getByText(m.app_problem_large_bodies_busy())).toBeTruthy();
    });
    expect(screen.queryByText(/permit|server/i)).toBeNull();
    expect(screen.getByTestId<HTMLTextAreaElement>('page-aliases-input').value).toBe('긴 별칭');
  });

  it('NoteQueryBlock shows property:<key> in the Sort select and allows switching back', async () => {
    const rewrite = vi.fn();
    const { asked: questioned } = questions();
    render(NoteQueryBlock, {
      props: {
        questions: questioned,
        source: JSON.stringify({ sortBy: 'property:score', sortDir: 'asc' }),
        editable: true,
        rewrite,
      },
    });
    const select = screen.getByRole<HTMLSelectElement>('combobox');
    expect(select.value).toBe('property:score');
    expect(
      Array.from(select.options).some(
        (opt) => opt.value === 'property:score' && opt.text === 'score',
      ),
    ).toBe(true);
    await fireEvent.change(select, { target: { value: 'updated_at' } });
    expect(rewrite).toHaveBeenCalledTimes(1);
    const rewritten: unknown = rewrite.mock.calls[0]?.[0];
    expect(typeof rewritten).toBe('string');
    expect(JSON.parse(String(rewritten))).toMatchObject({
      sortBy: 'updated_at',
    });
  });

  it('UnlinkedMentions highlights only whole-word matches and survives Unicode İ', async () => {
    const mentions: UnlinkedMention[] = [
      {
        sourceId: 'src-1',
        sourceKind: 'page',
        sourceTitle: 'Log',
        containerId: 'wiki-1',
        containerTitle: 'Handbook',
        snippet: 'Planet Earth needs a Plan',
        matchedTerm: 'Plan',
      },
      {
        sourceId: 'src-2',
        sourceKind: 'page',
        sourceTitle: 'Istanbul',
        containerId: 'wiki-1',
        containerTitle: 'Handbook',
        snippet: 'İstanbul needs a Plan today',
        matchedTerm: 'Plan',
      },
    ];
    const workspace = fakeWorkspace({
      unlinkedMentions: vi.fn(() => Promise.resolve(mentions)),
    });
    render(UnlinkedMentions, { props: { workspace, blockId: 'target-1' } });
    await fireEvent.click(screen.getByRole('button', { name: /unlinked mentions/i }));
    await vi.waitFor(() => {
      expect(document.querySelectorAll('[data-mention]')).toHaveLength(2);
    });
    const first = document.querySelector('[data-mention="src-1"] strong');
    const second = document.querySelector('[data-mention="src-2"] strong');
    expect(first?.textContent).toBe('Plan');
    expect(first?.previousSibling?.textContent).toBe('Planet Earth needs a ');
    expect(second?.textContent).toBe('Plan');
    expect(second?.previousSibling?.textContent).toBe('İstanbul needs a ');
  });

  it('bodyReferences hides stub for viewers, deduplicates clicks, and skips stale navigation', async () => {
    let resolveStub!: (made: StubPageMade) => void;
    const pageFromStub = vi.fn(
      () =>
        new Promise<StubPageMade>((resolve) => {
          resolveStub = resolve;
        }),
    );
    const workspace = fakeWorkspace({ pageFromStub });
    const open = vi.fn();
    referenceTitles(workspace).places = {
      href: () => undefined,
      open,
      named: () => undefined,
    };
    const viewerWiki: WikiBodiesPlace = { workspace, wikiId: 'wiki-1', canEdit: false };
    expect(bodyReferences(viewerWiki, 'page-1').stub).toBeUndefined();

    const settleBody = vi.fn(() => Promise.resolve());
    const joined = vi.fn();
    const editorWiki: WikiBodiesPlace & { openPage: { pageId: string } | undefined } = {
      workspace,
      wikiId: 'wiki-1',
      canEdit: true,
      openPage: { pageId: 'page-1' },
      settleBody,
      writeJoined: <T>(write: () => Promise<T>) => {
        joined();
        return write();
      },
    };
    const refs = bodyReferences(editorWiki, 'page-1');
    refs.stub?.('Roadmap');
    refs.stub?.('roadmap');
    await vi.waitFor(() => {
      expect(pageFromStub).toHaveBeenCalledTimes(1);
    });
    expect(settleBody).toHaveBeenCalledTimes(1);
    expect(joined).toHaveBeenCalledTimes(1);
    // Navigate to another page before stub finishes: should not hijack navigation.
    editorWiki.openPage = { pageId: 'page-2' };
    resolveStub({
      pageId: 'page-new',
      title: 'Roadmap',
      created: true,
      resolvedStubs: 1,
      linkedSources: 1,
    });
    await Promise.resolve();
    await Promise.resolve();
    expect(open).not.toHaveBeenCalled();
  });

  it('NoteQueryBlock survives malformed JSON fields during live edits and CanvasFiles uses writeJoined', async () => {
    const { asked: questioned } = questions();
    const { rerender } = render(NoteQueryBlock, {
      props: {
        questions: questioned,
        source: '{"sortBy": 1, "tagPrefix": 42}',
        editable: true,
        rewrite: vi.fn(),
      },
    });
    expect(screen.getByTestId('note-query')).toBeTruthy();

    await rerender({
      questions: questioned,
      source: '{"propertyFilters": [{}]}',
      editable: true,
      rewrite: vi.fn(),
    });
    await rerender({
      questions: questioned,
      source: '{"propertyFilters": {}}',
      editable: true,
      rewrite: vi.fn(),
    });
    await rerender({
      questions: questioned,
      source: '{"propertyFilters": [null]}',
      editable: true,
      rewrite: vi.fn(),
    });
    expect(screen.getByTestId('note-query')).toBeTruthy();

    cleanup();
    const importCanvas = vi.fn(() =>
      Promise.resolve({
        createdCardIds: ['c1'],
        placed: true,
        relations: 0,
        skippedNodes: 0,
        skippedEdges: 0,
      }),
    );
    const writeJoined = vi.fn(<T>(write: () => Promise<T>) => write());
    const board = {
      boardId: 'board-1',
      canEdit: true,
      workspace: fakeWorkspace({ importCanvas }),
      writeJoined,
    };
    const view = { id: 'view-1' };
    render(CanvasFiles, { props: { board: board as never, view: view as never } });
    const input = screen.getByTestId<HTMLInputElement>('canvas-import-file');
    const file = new File(['{"nodes":[],"edges":[]}'], 'test.canvas', { type: 'application/json' });
    await fireEvent.change(input, { target: { files: [file] } });
    await vi.waitFor(() => {
      expect(importCanvas).toHaveBeenCalledTimes(1);
    });
    expect(writeJoined).toHaveBeenCalledTimes(1);
  });

  it('PagePropertiesBar renders safe URLs as links and disallowed schemes as plain text', async () => {
    const workspace = fakeWorkspace({
      properties: vi.fn(() =>
        Promise.resolve<PageFrontmatter>({
          aliases: [],
          tags: [],
          properties: [
            { key: 'docs', type: 'url', value: 'https://example.com/docs' },
            { key: 'xss', type: 'url', value: 'javascript:alert(1)' },
            { key: 'data', type: 'url', value: 'data:text/html,<script>alert(1)</script>' },
          ],
        }),
      ),
      putProperties: vi.fn((_w: string, _p: string, front: PageFrontmatter) =>
        Promise.resolve(front),
      ),
    });

    render(PagePropertiesBar, {
      props: { workspace, wikiId: 'wiki-1', pageId: 'page-1', canEdit: false },
    });

    const safeLink = await screen.findByRole('link', { name: 'https://example.com/docs' });
    expect(safeLink).toHaveAttribute('href', 'https://example.com/docs');

    const xssRow = document.querySelector('[data-property="xss"]');
    const dataRow = document.querySelector('[data-property="data"]');
    expect(xssRow).toHaveTextContent('javascript:alert(1)');
    expect(xssRow?.querySelector('a')).toBeNull();
    expect(dataRow).toHaveTextContent('data:text/html,<script>alert(1)</script>');
    expect(dataRow?.querySelector('a')).toBeNull();
  });
});
