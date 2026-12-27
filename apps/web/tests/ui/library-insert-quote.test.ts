/**
 * The quote of an annotation copied, and put into a page of a wiki or the response of an R&R
 * item, over the rooms of the backend in memory: beside what another writes there meanwhile,
 * in its place, and never in a diary.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';

import { sectionsOf } from '$lib/features/academic-rnr/body.ts';
import { cardDraftOf } from '$lib/features/academic-rnr/materialize.ts';
import type { RnrItem } from '$lib/features/academic-rnr/model.ts';
import { insertQuote } from '$lib/features/library/append-to-body.ts';
import type { QuoteBlock } from '$lib/features/library/cited-quote.ts';
import PaperAnnotationsSection from '$lib/features/library/PaperAnnotationsSection.svelte';
import { targetContainers } from '$lib/features/library/quote-targets.ts';
import { HEADINGS_EN } from '$lib/logic/rnr-sections.ts';
import type { BodyDocState } from '$lib/state/backend.ts';
import type { LibraryApi, LibraryItemView } from '$lib/state/library-types.ts';
import { LibraryStore } from '$lib/state/library.svelte.ts';
import { FIELD } from '$lib/state/memory/rooms.ts';
import { newRnrBoard } from '$lib/state/rnr-board.ts';

import { setup } from '../state/support.ts';

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const ITEM = { ownerId: 'o', libraryId: 'l', itemKey: 'K', title: 'Nets', citekey: 'kim2026' };
const MARK = {
  ...ITEM,
  annotationKey: 'A',
  annotationType: 'highlight',
  text: 'deep nets',
  comment: 'use this',
  pageLabel: '7',
  position: { pageIndex: 6 },
};
const QUOTE: QuoteBlock[] = [{ quoted: true, text: '"deep nets" (p. 7)', citation: '[@kim2026]' }];
const CITED = '"deep nets" (p. 7) [@kim2026]';

/** The shared workspace with a wiki of a page and an R&R board of an item; and a personal diary. */
async function world() {
  const made = setup();
  const { backend, workspace } = made;
  const all = await backend.workspaces();
  const shared = all.find((one) => one.kind !== 'personal');
  const own = all.find((one) => one.kind === 'personal');
  if (!shared || !own) throw new Error('no two workspaces');
  const diary = await backend.diary.createDiary(own.id, { title: 'Days' });
  const wiki = await backend.wiki.createWiki(shared.id, { title: 'Notes', visibility: 'open' });
  const page = await backend.wiki.createPage(wiki.id, { title: 'Reading' });
  await workspace.load(shared.id);
  const board = await newRnrBoard(workspace, { title: 'Round 1', visibility: 'open' }, shared);
  if (!board) throw new Error('no R&R board');
  const item: RnrItem = {
    key: '1',
    code: 'R1.1',
    source: 'reviewer1',
    severity: 'major',
    title: 'Identification',
    comment: 'Why?',
  };
  const card = await backend.createCard(
    board.id,
    cardDraftOf(item, board.cardProperties, HEADINGS_EN),
  );
  await workspace.load(shared.id);
  const toPage = { kind: 'page', containerId: wiki.id, blockId: page.id } as const;
  const toCard = { kind: 'response', containerId: board.id, blockId: card.id } as const;
  return { ...made, shared, own, diary, wiki, page, board, card, toPage, toCard };
}

/** The texts of the blocks of a body, a block's kind before each but a paragraph's. */
const lines = (body: unknown): string[] =>
  ((body as { content?: { type: string }[] } | null)?.content ?? []).map((block) => {
    const text = [...JSON.stringify(block).matchAll(/"text":"((?:[^"\\]|\\.)*)"/g)]
      .map(([, one]) => JSON.parse(`"${one ?? ''}"`) as string)
      .join('');
    return block.type === 'paragraph' ? text : `${block.type}: ${text}`;
  });

async function shown(paper: object = ITEM) {
  const made = await world();
  const listAnnotations = () => Promise.resolve({ annotations: [MARK], nextCursor: null });
  const store = new LibraryStore(made.shared.id, () =>
    Promise.resolve({ listAnnotations } as unknown as LibraryApi),
  );
  render(PaperAnnotationsSection, {
    props: { workspace: made.workspace, store, item: paper as LibraryItemView },
  });
  return { ...made, copy: await screen.findByTestId('library-highlight-copy') };
}
const optionsOf = (testId: string) =>
  [...screen.getByTestId<HTMLSelectElement>(testId).options].map((one) => one.text.trim());

describe('the quote of an annotation', () => {
  it('is copied as Markdown, and shown to be selected where the browser refuses', async () => {
    const { copy } = await shown();
    const writeText = vi.fn((_: string) => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    await fireEvent.click(copy);
    const markdown = `> ${CITED}\n\nuse this`;
    expect(writeText).toHaveBeenCalledWith(markdown);
    await waitFor(() => {
      expect(copy).toHaveTextContent('Copied');
    });
    writeText.mockRejectedValueOnce(new Error('refused'));
    await fireEvent.click(copy);
    expect(await screen.findByTestId('library-highlight-by-hand')).toHaveValue(markdown);
  });

  it('is put into the page chosen, and into the response of the item chosen', async () => {
    const { backend, toPage, toCard } = await shown();
    const diaryRead = vi.spyOn(backend.diary, 'days');
    const press = () => fireEvent.click(screen.getByTestId('library-highlight-insert'));
    await press();
    expect(await screen.findByTestId('library-insert-preview')).toHaveTextContent(CITED);
    expect(screen.queryByTestId('library-insert-made')).toBeNull();
    expect(optionsOf('library-insert-container')).toEqual(['Notes']);
    expect(screen.getByTestId('library-insert-submit')).toBeDisabled();
    await fireEvent.click(await screen.findByLabelText('Reading'));
    await fireEvent.click(screen.getByTestId('library-insert-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('library-highlight-said')).toHaveTextContent(
        'Inserted into “Reading”.',
      );
    });
    await waitFor(async () => {
      const { body } = await backend.wiki.page(toPage.containerId, toPage.blockId);
      // Before the empty line the page ends with, which is left to write on.
      expect(lines(body)).toEqual([`blockquote: ${CITED}`, 'use this', '']);
    });

    await press();
    await fireEvent.change(await screen.findByTestId('library-insert-kind'), {
      target: { value: 'response' },
    });
    // Of the boards only the one of a revision.
    expect(optionsOf('library-insert-container')).toEqual(['Round 1']);
    await fireEvent.click(await screen.findByLabelText(/^R1\.1 — /));
    await fireEvent.input(screen.getByTestId('library-insert-search'), { target: { value: 'zz' } });
    expect(screen.getByTestId('library-insert-submit')).toBeDisabled();
    await fireEvent.input(screen.getByTestId('library-insert-search'), { target: { value: 'r1' } });
    await fireEvent.click(screen.getByTestId('library-insert-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('library-highlight-said')).toHaveTextContent(/R1\.1/);
    });
    const card = await backend.card(toCard.containerId, toCard.blockId);
    expect(sectionsOf(card.body).response).toContain(CITED);
    expect(diaryRead).not.toHaveBeenCalled();
  });
});

it('is told to lead nowhere where the paper has no key of its own', async () => {
  await shown({ ...ITEM, citekey: null, year: 2026 });
  await fireEvent.click(screen.getByTestId('library-highlight-insert'));
  expect(await screen.findByTestId('library-insert-made')).toHaveTextContent('[@anon2026nets]');
});

describe('where a quote may be put', () => {
  it('is never a diary, nor a container that is no such place', async () => {
    const { workspace, backend, own, diary, wiki, board } = await world();
    const openDoc = vi.spyOn(backend, 'openDoc');
    for (const id of [workspace.info?.id, own.id]) {
      await workspace.load(id);
      const offered = [
        ...targetContainers(workspace, 'page'),
        ...targetContainers(workspace, 'response'),
      ];
      expect(offered.map((one) => one.id)).toEqual(id === own.id ? [] : [wiki.id, board.id]);
    }
    expect(workspace.containers.map((one) => one.id)).toContain(diary.id);
    for (const kind of ['page', 'response'] as const) {
      const target = { kind, containerId: diary.id, blockId: 'day' };
      expect(await insertQuote(workspace, target, QUOTE)).toBe('read-only');
    }
    expect(openDoc).not.toHaveBeenCalled();
  });

  it('is beside what another writes in the page at that time', async () => {
    const { workspace, backend, other, wiki, shared, page, toPage } = await world();
    await other.joinContainer(wiki.id);
    const theirs = other.openDoc(shared.id, wiki.id, page.id, {
      state: () => undefined,
      discarded: () => undefined,
    });
    await waitFor(() => {
      expect(theirs.state.writable).toBe(true);
    });
    const body = theirs.state.doc?.getXmlFragment(FIELD);
    const typed = new Y.XmlElement('paragraph');
    typed.insert(0, [new Y.XmlText('typed, and not sent yet')]);
    body?.insert(0, [typed, new Y.XmlElement('paragraph')]);
    expect(await insertQuote(workspace, toPage, QUOTE)).toBe('saved');
    await theirs.settle();
    theirs.close();
    await waitFor(async () => {
      const kept = lines((await backend.wiki.page(wiki.id, page.id)).body);
      expect(kept.filter(Boolean).sort()).toEqual([
        `blockquote: ${CITED}`,
        'typed, and not sent yet',
      ]);
    });
  });

  it('is the end of the response, whose empty line stays; or a response of its own', async () => {
    const { workspace, backend, board, toCard } = await world();
    const bodyOf = async (id: string) => lines((await backend.card(board.id, id)).body);
    const before = await bodyOf(toCard.blockId);
    const at = before.indexOf('heading: Author Response') + 1;
    expect(await insertQuote(workspace, toCard, QUOTE)).toBe('saved');
    expect(
      await insertQuote(workspace, toCard, [{ quoted: false, text: 'next', citation: '' }]),
    ).toBe('saved');
    expect(await bodyOf(toCard.blockId)).toEqual(
      before.toSpliced(at, 0, `blockquote: ${CITED}`, 'next'),
    );
    const bare = await backend.createCard(board.id, { title: 'Bare' });
    await insertQuote(workspace, { ...toCard, blockId: bare.id }, QUOTE);
    const body = (await backend.card(board.id, bare.id)).body;
    expect(lines(body).slice(-2)).toEqual(['heading: Author Response', `blockquote: ${CITED}`]);
    expect(sectionsOf(body).response).toContain(CITED);
  });
});

describe('a quote that cannot be put there', () => {
  const state = (over: Partial<BodyDocState>): BodyDocState =>
    ({ status: 'joined', mode: 'write', writable: false, pending: false, ...over }) as BodyDocState;
  const written = { writable: true, doc: new Y.Doc(), pending: true };

  it.each([
    ['read only since', [state({ mode: 'read' })], 'read-only'],
    ['shut out', [state({ status: 'out', retrying: false })], 'unreachable'],
    ['never let in', [state({ status: 'joining' })], 'unreachable'],
    ['written, and never told to be kept', [state(written)], 'unsure'],
    ['written, then shut out', [state(written), state({ status: 'out' })], 'unsure'],
  ])('is told, and its room left: %s', async (_, states, came) => {
    const { workspace, backend, toPage } = await world();
    vi.useFakeTimers();
    const room = { close: vi.fn(), retry: vi.fn(), settle: () => Promise.resolve() };
    vi.spyOn(backend, 'openDoc').mockImplementation((_w, _c, _b, hears) => {
      // Before `openDoc` returns, as a room may.
      for (const one of states) hears.state(one);
      return { ...room, state: states.at(-1) ?? state({}) };
    });
    const putting = insertQuote(workspace, toPage, QUOTE);
    await vi.advanceTimersByTimeAsync(20_000);
    expect(await putting).toBe(came);
    expect(room.close).toHaveBeenCalledOnce();
  });

  it('is told where it is too long, or the container is only read', async () => {
    const { workspace, backend, toPage } = await world();
    const openDoc = vi.spyOn(backend, 'openDoc');
    const long = [{ quoted: true, text: '가'.repeat(20_000), citation: '' }];
    expect(await insertQuote(workspace, toPage, long)).toBe('too-large');
    vi.spyOn(backend, 'myPermissions').mockResolvedValue({ canEdit: false } as never);
    expect(await insertQuote(workspace, toPage, QUOTE)).toBe('read-only');
    expect(openDoc).not.toHaveBeenCalled();
  });

  it('joins an open container first, where the reader writes in it once joined', async () => {
    const { workspace, backend, toPage } = await world();
    const join = vi.spyOn(backend, 'joinContainer').mockResolvedValue({} as never);
    const joined = { canEdit: false, joinPermissions: { canEdit: true } };
    vi.spyOn(backend, 'myPermissions').mockResolvedValue(joined as never);
    expect(await insertQuote(workspace, toPage, QUOTE)).toBe('saved');
    expect(join).toHaveBeenCalledWith(toPage.containerId);
  });
});
