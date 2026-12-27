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
import { targetContainers, targetsIn } from '$lib/features/library/quote-targets.ts';
import { rnrProperties } from '$lib/logic/rnr-schema.ts';
import { HEADINGS_EN } from '$lib/logic/rnr-sections.ts';
import type { BodyDocState } from '$lib/state/backend.ts';
import type { LibraryApi, LibraryItemView } from '$lib/state/library-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';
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
const linesOf = (text: string, count: number): QuoteBlock[] =>
  Array.from({ length: count }, () => ({ quoted: false, text, citation: '' }));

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

/** The world, with another in the page who typed a line, and an empty one, and sent neither yet. */
async function writtenByAnother() {
  const made = await world();
  const { other, wiki, shared, page } = made;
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
  return { ...made, theirs };
}

/** The texts of the blocks of a body, a block's kind before each but a paragraph's. */
const lines = (body: unknown): string[] =>
  ((body as { content?: { type: string }[] } | null)?.content ?? []).map((block) => {
    const text = [...JSON.stringify(block).matchAll(/"text":"((?:[^"\\]|\\.)*)"/g)]
      .map(([, one]) => JSON.parse(`"${one ?? ''}"`) as string)
      .join('');
    return block.type === 'paragraph' ? text : `${block.type}: ${text}`;
  });

/** `named` answers which paper the key asked for names in the workspace. */
async function shown(paper: object = ITEM, named: () => unknown = () => ITEM) {
  const made = await world();
  await made.workspace.enter(made.shared.id);
  const marks = [MARK, { ...MARK, annotationKey: 'B', text: 'wide nets' }];
  const listAnnotations = () => Promise.resolve({ annotations: marks, nextCursor: null });
  const resolveCitekeys = vi.fn((_: string, [key]: readonly string[]) =>
    Promise.resolve().then(() => ({ citations: [{ key, item: named() }] })),
  );
  Object.assign(made.backend, { library: () => Promise.resolve({ resolveCitekeys }) });
  const store = new LibraryStore(made.shared.id, () =>
    Promise.resolve({ listAnnotations } as unknown as LibraryApi),
  );
  render(PaperAnnotationsSection, {
    props: { workspace: made.workspace, store, item: paper as LibraryItemView },
  });
  return { ...made, copy: await buttonOf('copy'), resolveCitekeys };
}
/** The button of the annotation `at` of those shown. */
async function buttonOf(action: 'copy' | 'insert', at = 0): Promise<HTMLElement> {
  const found = (await screen.findAllByTestId(`library-highlight-${action}`))[at];
  if (!found) throw new Error(`no annotation ${String(at)}`);
  return found;
}
const press = async (at = 0) => fireEvent.click(await buttonOf('insert', at));
const submit = () => fireEvent.click(screen.getByTestId('library-insert-submit'));
/** Chooses the page, once the button says that all is known. */
async function chosen(name: string | RegExp = 'Reading'): Promise<void> {
  await fireEvent.click(await screen.findByLabelText(name));
  await waitFor(() => {
    expect(screen.getByTestId('library-insert-submit')).toBeEnabled();
  });
}
/** Has the rooms wait, then tell what the reader `may` there, if given; what is returned lets them go on. */
function heldRooms(workspace: Workspace, may?: { canEdit: boolean }): () => void {
  const { backend } = workspace;
  let letGo = (): void => undefined;
  const held = new Promise<void>((resolve) => (letGo = resolve));
  const ask = backend.myPermissions.bind(backend);
  vi.spyOn(backend, 'myPermissions').mockImplementation((id) =>
    held.then(() => (may ? (may as never) : ask(id))),
  );
  return letGo;
}
const close = () => fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
/** The dialog is open for the second quote, and tells nothing of the first. */
function expectNextOpen(): void {
  expect(screen.getByTestId('library-insert-dialog')).toHaveAttribute('data-state', 'open');
  expect(screen.getByTestId('library-insert-preview')).toHaveTextContent('wide nets');
  expect(screen.getByTestId('library-insert-problem').textContent.trim()).toBe('');
}
const chooseResponse = async () =>
  fireEvent.change(await screen.findByTestId('library-insert-kind'), {
    target: { value: 'response' },
  });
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
    await press();
    await waitFor(() => {
      expect(screen.getByTestId('library-insert-preview')).toHaveTextContent(CITED);
    });
    expect(screen.queryByTestId('library-insert-plain')).toBeNull();
    expect(optionsOf('library-insert-container')).toEqual(['Notes']);
    expect(screen.getByTestId('library-insert-submit')).toBeDisabled();
    await chosen();
    await submit();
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
    await chooseResponse();
    // Of the boards only the one of a revision.
    expect(optionsOf('library-insert-container')).toEqual(['Round 1']);
    await fireEvent.click(await screen.findByLabelText(/^R1\.1 — /));
    await fireEvent.input(screen.getByTestId('library-insert-search'), { target: { value: 'zz' } });
    expect(screen.getByTestId('library-insert-submit')).toBeDisabled();
    await fireEvent.input(screen.getByTestId('library-insert-search'), { target: { value: 'r1' } });
    await submit();
    await waitFor(() => {
      expect(screen.getByTestId('library-highlight-said')).toHaveTextContent(/R1\.1/);
    });
    const card = await backend.card(toCard.containerId, toCard.blockId);
    expect(sectionsOf(card.body).response).toContain(CITED);
    expect(diaryRead).not.toHaveBeenCalled();
  });
});

describe('the source of a quote', () => {
  const refused = () => {
    throw new Error('down');
  };
  it.each<[string, object, () => unknown, number]>([
    ['another paper has the key', ITEM, () => ({ ...ITEM, ownerId: 'x' }), 1],
    ['no paper has the key there', ITEM, () => null, 1],
    ['it cannot be asked', ITEM, refused, 1],
    ['the paper has no key', { ...ITEM, citekey: null }, () => ITEM, 0],
  ])('is its reference written out, and no key, where %s', async (_, paper, named, asked) => {
    const { backend, toPage, resolveCitekeys } = await shown(paper, named);
    await press();
    expect(await screen.findByTestId('library-insert-plain')).toBeInTheDocument();
    await chosen();
    await submit();
    await waitFor(async () => {
      const { body } = await backend.wiki.page(toPage.containerId, toPage.blockId);
      expect(lines(body)[0]).toBe('blockquote: "deep nets" (p. 7) — Nets. (n.d.).');
    });
    expect(resolveCitekeys).toHaveBeenCalledTimes(asked);
  });
});

describe('a quote still on its way', () => {
  it('goes where it was sent as what it was, and leaves the next one its dialog', async () => {
    const { workspace, backend, toPage, toCard } = await shown();
    await press();
    await chosen();
    const letGo = heldRooms(workspace);
    await submit();
    // While its code is fetched and its room asked for: another kind of place, then another quote.
    await chooseResponse();
    await close();
    await press(1);
    letGo();
    await waitFor(() => {
      expect(screen.getByTestId('library-highlight-said')).toHaveTextContent('“Reading”');
    });
    expectNextOpen();
    await waitFor(async () => {
      const { body } = await backend.wiki.page(toPage.containerId, toPage.blockId);
      expect(lines(body)).toEqual([`blockquote: ${CITED}`, 'use this', '']);
    });
    const card = await backend.card(toCard.containerId, toCard.blockId);
    expect(sectionsOf(card.body).response).toBe('');
  });

  it.each([
    ['the paper left, read-only', { canEdit: false }, 1, false],
    ['the paper left, saved', { canEdit: true }, 0, false],
    ['the next one open over it, read-only', { canEdit: false }, 1, true],
  ])('is told by the workspace if it failed: %s', async (_, may, told, isNext) => {
    const { workspace, backend, toPage } = await shown();
    await press();
    await chosen();
    const answer = heldRooms(workspace, may);
    await submit();
    if (isNext) await close().then(() => press(1));
    else cleanup();
    expect(workspace.problems).toEqual([]);
    answer();
    await waitFor(async () => {
      const { body } = await backend.wiki.page(toPage.containerId, toPage.blockId);
      expect(lines(body).includes(`blockquote: ${CITED}`) ? 0 : workspace.problems.length).toBe(
        told,
      );
      expect(lines(body).includes(`blockquote: ${CITED}`)).toBe(told === 0);
    });
    expect(workspace.problems.map(({ action }) => action)).toEqual(Array(told).fill('save'));
    if (isNext) expectNextOpen();
  });
});

it('may go to fifty places at a time, of the container chosen last', async () => {
  const { workspace, backend, shared, wiki } = await shown();
  const second = await backend.wiki.createWiki(shared.id, { title: 'Second', visibility: 'open' });
  await workspace.load(shared.id);
  const pages = (of: string) =>
    Array.from({ length: 51 }, (_, at) => ({ id: `${of}${String(at)}`, title: of, updatedAt: at }));
  const late: (() => void)[] = [];
  vi.spyOn(backend.wiki, 'pages').mockImplementation((id) =>
    id === wiki.id
      ? new Promise((resolve) =>
          late.push(() => {
            resolve(pages('First') as never);
          }),
        )
      : Promise.resolve(pages('Other') as never),
  );
  await press();
  await waitFor(() => {
    expect(late).toHaveLength(1);
  });
  await fireEvent.change(screen.getByTestId('library-insert-container'), {
    target: { value: second.id },
  });
  expect(await screen.findAllByLabelText('Other')).toHaveLength(50);
  expect(screen.getByText(/^Showing 50 of 51\./)).toBeInTheDocument();
  for (const answer of late) answer();
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(screen.getAllByLabelText('Other')).toHaveLength(50);
});

it('is no longer looked for a place once its dialog is closed', async () => {
  const { backend } = await shown();
  const cards = vi.spyOn(backend, 'cards').mockReturnValue(new Promise(() => undefined));
  await press();
  await chooseResponse();
  await waitFor(() => {
    expect(cards).toHaveBeenCalledOnce();
  });
  const signal = cards.mock.calls[0]?.[1]?.signal;
  expect(signal?.aborted).toBe(false);
  await close();
  await waitFor(() => {
    expect(signal?.aborted).toBe(true);
  });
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
    const { workspace, backend, wiki, page, toPage, theirs } = await writtenByAnother();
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
    expect(await insertQuote(workspace, toCard, linesOf('next', 1))).toBe('saved');
    expect(await bodyOf(toCard.blockId)).toEqual(
      before.toSpliced(at, 0, `blockquote: ${CITED}`, 'next'),
    );
    const { source } = rnrProperties(board.cardProperties);
    const properties = { [source?.id ?? '']: source?.options[0]?.id ?? '' };
    const bare = await backend.createCard(board.id, { title: 'Bare', properties });
    // One with a source and no code is an item too, as it is in the studio; a card of neither is none.
    await backend.createCard(board.id, { title: 'No item' });
    const container = workspace.containers.find(({ id }) => id === board.id) ?? board;
    const offered = await targetsIn(workspace, container, 'response');
    expect(offered.map(({ label }) => label)).toEqual(['R1.1 — Identification', 'Bare']);
    await insertQuote(workspace, { ...toCard, blockId: bare.id }, QUOTE);
    const body = (await backend.card(board.id, bare.id)).body;
    expect(lines(body).slice(-2)).toEqual(['heading: Author Response', `blockquote: ${CITED}`]);
    expect(sectionsOf(body).response).toContain(CITED);
  });

  it('is under a heading of two lines, which the letter reads as the response', async () => {
    const { workspace, backend, board, toCard } = await world();
    const text = (one: string) => ({ type: 'text', text: one });
    const content = [text('Author'), { type: 'hardBreak' }, text('Response')];
    const heading = { type: 'heading', attrs: { level: 2 }, content };
    const next = { ...heading, content: [text('Manuscript Changes')] };
    const { id } = await backend.createCard(board.id, {
      title: 'Broken',
      body: { type: 'doc', content: [heading, next] },
    });
    expect(await insertQuote(workspace, { ...toCard, blockId: id }, QUOTE)).toBe('saved');
    const { body } = await backend.card(board.id, id);
    expect(lines(body)).toHaveLength(3);
    expect(sectionsOf(body)).toMatchObject({ response: CITED, changes: '' });
  });
});

describe('a quote that cannot be put there', () => {
  const state = (over: Partial<BodyDocState>): BodyDocState =>
    ({ status: 'joined', mode: 'write', writable: false, pending: false, ...over }) as BodyDocState;
  const written = { writable: true, doc: new Y.Doc(), pending: true };

  it.each<[string, BodyDocState[], string, string?]>([
    ['read only since', [state({ mode: 'read' })], 'read-only'],
    ['shut out', [state({ status: 'out', retrying: false })], 'unreachable'],
    ['never let in', [state({ status: 'joining' })], 'unreachable'],
    ['written, and never told to be kept', [state(written)], 'unsure'],
    ['written, then shut out', [state(written), state({ status: 'out' })], 'unsure'],
    ['written, and let go with the body', [state(written)], 'unsure', 'document_reset'],
    ['written, and too large to send', [state(written)], 'too-large', 'update_too_large'],
  ])('is told, and its room left: %s', async (_, states, came, why) => {
    const { workspace, backend, toPage } = await world();
    vi.useFakeTimers();
    const room = { close: vi.fn(), retry: vi.fn(), settle: () => Promise.resolve() };
    vi.spyOn(backend, 'openDoc').mockImplementation((_w, _c, _b, hears) => {
      // Before `openDoc` returns, as a room may.
      for (const one of states) hears.state(one);
      if (why) hears.discarded(why);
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
    for (const quote of [linesOf('가'.repeat(21_500), 1), linesOf('ok', 2000)]) {
      expect(await insertQuote(workspace, toPage, quote)).toBe('too-large');
    }
    vi.spyOn(backend, 'myPermissions').mockResolvedValue({ canEdit: false } as never);
    expect(await insertQuote(workspace, toPage, QUOTE)).toBe('read-only');
    expect(openDoc).not.toHaveBeenCalled();
  });

  it('is sent as soon as there is a room, though it was written before', async () => {
    const { workspace, backend, toPage } = await world();
    const settle = vi.fn(() => Promise.resolve());
    vi.spyOn(backend, 'openDoc').mockImplementation((_w, _c, _b, hears) => {
      hears.state(state(written));
      setTimeout(() => {
        hears.state(state({ ...written, pending: settle.mock.calls.length === 0 }));
      });
      return { close: vi.fn(), retry: vi.fn(), settle, state: state(written) };
    });
    expect(await insertQuote(workspace, toPage, QUOTE)).toBe('saved');
    expect(settle).toHaveBeenCalledOnce();
  });

  it.each([
    [1250, 'saved'],
    [1400, 'too-large'],
  ])(
    'is measured as the room is sent it, before what another wrote: %i lines',
    async (count, came) => {
      const { workspace, toPage, theirs } = await writtenByAnother();
      expect(await insertQuote(workspace, toPage, linesOf('ok', count))).toBe(came);
      theirs.close();
    },
  );

  it('joins an open container first, where the reader writes in it once joined', async () => {
    const { workspace, backend, toPage } = await world();
    const join = vi.spyOn(backend, 'joinContainer').mockResolvedValue({} as never);
    const joined = { canEdit: false, joinPermissions: { canEdit: true } };
    vi.spyOn(backend, 'myPermissions').mockResolvedValue(joined as never);
    expect(await insertQuote(workspace, toPage, QUOTE)).toBe('saved');
    expect(join).toHaveBeenCalledWith(toPage.containerId);
  });
});
