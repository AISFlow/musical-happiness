/**
 * What a reader makes of an article on its screen: its highlights and the list narrowed, a
 * page or an entry made where they may write and never in a diary, and flashcards that keep
 * what was written when the server refuses one.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ReaderArticle from '$lib/features/reader/ReaderArticle.svelte';
import { ReaderStore } from '$lib/features/reader/reader-store.svelte.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CreateFsrsCardRequest, FsrsApi } from '$lib/state/fsrs-types.ts';
import { BackendError } from '$lib/state/problems.ts';
import type { ReaderApi, ReaderHighlight, ReaderItem } from '$lib/state/reader-types.ts';

import { item, showReader } from './reader-fixtures.ts';
import { setup } from '../../state/support.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
});

const highlight = (id: string, quoteText: string, startOffset: number, change = {}) =>
  ({
    id,
    itemId: 'a',
    mine: true,
    quoteText,
    note: '',
    color: 'yellow',
    startOffset,
    ...change,
  }) as ReaderHighlight;
const second = highlight('h2', 'Second there.', 12, { color: 'blue', endOffset: 25 });
const HIGHLIGHTS = [
  highlight('h1', 'First here.', 0, { note: 'Why first?', endOffset: 11 }),
  second,
];

/** An article open in a workspace with a wiki, a journal and, in its list, a diary. */
async function openArticle(highlights = HIGHLIGHTS) {
  const made = setup();
  const { backend, workspace, world } = made;
  const ws = world.workspace.id;
  const wiki = await backend.wiki.createWiki(ws, { title: 'Notes', visibility: 'open' });
  const journal = await (await backend.journals()).createJournal(ws, { title: 'Lab' });
  await workspace.load();
  const diary = { ...wiki, id: 'diary', kind: 'diary' as const, title: 'My diary' };
  workspace.containers = [diary, ...workspace.containers];
  // One the reader may write in: nothing but the rule keeps it from being offered.
  const permissionsOf = backend.myPermissions.bind(backend);
  vi.spyOn(backend, 'myPermissions').mockImplementation((id) =>
    permissionsOf(id === 'diary' ? wiki.id : id),
  );
  const store = new ReaderStore(ws, () => Promise.reject(new Error('not asked')));
  const onNavigate = vi.fn();
  const detail = {
    item: item('a', { workspaceId: ws, excerpt: 'In short.' }),
    contentMarkdown: 'First here. Second there.',
    highlights,
  };
  const shownArticle = render(ReaderArticle, {
    store,
    detail,
    onBack: vi.fn(),
    workspace,
    onNavigate,
  });
  const rerender = (left: ReaderHighlight[]) =>
    shownArticle.rerender({ detail: { ...detail, highlights: left } });
  return { ...made, ws, wiki, journal, store, onNavigate, rerender };
}

const press = (testId: string) => fireEvent.click(screen.getByTestId(testId));
const shown = () => screen.queryAllByTestId('reader-highlight').map((one) => one.dataset.color);

describe('the highlights of an article', () => {
  it('are narrowed by colour and words, and still lead to their place', async () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = scrolled;
    const { rerender } = await openArticle();
    expect(screen.queryByTestId('reader-filter-green')).toBeNull();
    await press('reader-filter-blue');
    expect(shown()).toEqual(['blue']);
    await fireEvent.click(screen.getByRole('button', { name: 'Second there.' }));
    expect(scrolled.mock.contexts).toEqual([document.getElementById('hl-h2')]);
    const type = (value: string) =>
      fireEvent.input(screen.getByTestId('reader-filter-words'), { target: { value } });
    await type('WHY');
    expect(screen.getByTestId('reader-filter-none')).toBeInTheDocument();
    expect(screen.queryByTestId('reader-copy-highlights')).toBeNull();
    await press('reader-filter-all');
    expect(shown()).toEqual(['yellow']);
    // The one highlight the words match goes: the other is hidden by them, and they can be cleared.
    await rerender([second]);
    expect(shown()).toEqual([]);
    await type('');
    expect(shown()).toEqual(['blue']);
  });
});

describe('the list of articles', () => {
  it('is narrowed as words are typed, and the keys go through what is shown', async () => {
    const pages: ReaderItem[][] = [
      [item('a', { highlightCount: 1 }), item('b'), item('c', { author: 'Kim' })],
      [item('d'), item('e', { highlightCount: 1 })],
    ];
    const items = vi.fn((_ws: string, { cursor }: { cursor?: string }) =>
      Promise.resolve({ items: pages[cursor ? 1 : 0], nextCursor: cursor ? null : 'next' }),
    );
    const api = {
      feeds: () => Promise.reject(new Error('none')),
      items,
      item: (_ws: string, id: string) =>
        Promise.resolve({ item: item(id), contentMarkdown: 'Body.', highlights: [] }),
    } as unknown as ReaderApi;
    const { onOpen } = await showReader(api, 'a');
    const cards = () => screen.queryAllByTestId('reader-card').map((card) => card.textContent);
    const search = screen.getByTestId('reader-search');
    await fireEvent.input(search, { target: { value: 'kim' } });
    expect(cards()).toEqual([expect.stringContaining('Title c')]);
    expect(items).toHaveBeenCalledOnce();
    await fireEvent.input(search, { target: { value: '' } });
    await press('reader-with-highlights');
    expect(cards()).toHaveLength(1);
    // None after it on this page: the next one is read, and gone through as it is shown.
    await fireEvent.keyDown(document.body, { key: 'j', code: 'KeyJ' });
    await waitFor(() => {
      expect(onOpen.mock.calls).toEqual([['e']]);
    });
  });
});

describe('sending an article', () => {
  async function openSend(made: Awaited<ReturnType<typeof openArticle>>) {
    await press('reader-send-open');
    const into = await screen.findByTestId('reader-send-into');
    const offered = () => within(into).getAllByRole<HTMLOptionElement>('option');
    return { ...made, offered: () => offered().map(({ value }) => value) };
  }

  it('makes a page of what is picked, never in a diary, and leads to it', async () => {
    const { offered, wiki, backend, onNavigate, ws } = await openSend(await openArticle());
    expect(offered()).toContain(wiki.id);
    expect(offered()).not.toContain('diary');
    await fireEvent.change(screen.getByTestId('reader-send-into'), { target: { value: wiki.id } });
    await fireEvent.input(screen.getByTestId('reader-send-title'), { target: { value: 'Mine' } });
    const [, other] = within(screen.getByTestId('reader-send-passages')).getAllByRole('checkbox');
    if (other) await fireEvent.click(other);
    screen.getByTestId('reader-send-submit').focus();
    await press('reader-send-submit');
    const go = await screen.findByTestId('reader-send-go');
    // The button pressed is gone: the way on has the focus in its place.
    await waitFor(() => {
      expect(go).toHaveFocus();
    });
    await fireEvent.click(go);
    const [page] = await backend.wiki.pages(wiki.id);
    expect(page?.title).toBe('Mine');
    const body = JSON.stringify((await backend.wiki.page(wiki.id, page?.id ?? '')).body);
    expect(body).toContain('First here.');
    expect(body).toContain('Why first?');
    expect(body).not.toContain('Second there.');
    await waitFor(() => {
      expect(onNavigate).toHaveBeenCalledWith({
        workspaceId: ws,
        wikiId: wiki.id,
        pageId: page?.id,
      });
    });
  });

  it('makes an entry of the summary where nothing is highlighted, and starts anew each time', async () => {
    const { offered, journal, backend } = await openSend(await openArticle([]));
    await press('reader-send-kind-journal_entry');
    expect(offered()).toEqual([journal.id]);
    expect(screen.getByTestId('reader-send-summary')).toHaveTextContent(m.reader_send_summary());
    await fireEvent.input(screen.getByTestId('reader-send-title'), { target: { value: 'X' } });
    await press('reader-send-submit');
    await screen.findByTestId('reader-send-done');
    const { entries } = await (await backend.journals()).listEntries(journal.id);
    expect(entries.map(({ title }) => title)).toEqual(['X']);
    await fireEvent.keyDown(screen.getByTestId('reader-send-dialog'), { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('reader-send-dialog')).toBeNull();
    });
    await press('reader-send-open');
    expect(await screen.findByTestId('reader-send-title')).toHaveValue('Title a');
  });

  it('offers nothing to a reader who may write nowhere, and says so', async () => {
    const { backend } = await openArticle();
    vi.spyOn(backend, 'myPermissions').mockRejectedValue(new BackendError(403));
    await press('reader-send-open');
    expect(await screen.findByTestId('reader-send-none')).toHaveTextContent(
      m.reader_send_no_wiki(),
    );
    expect(screen.getByTestId('reader-send-submit')).toBeDisabled();
  });

  it('says a page may have been made where no answer came, and keeps the form', async () => {
    const { backend } = await openSend(await openArticle());
    vi.spyOn(backend.wiki, 'createPage').mockRejectedValue(new BackendError(0));
    await press('reader-send-submit');
    const said = await screen.findByTestId('reader-send-problem');
    const into = screen.getByTestId<HTMLSelectElement>('reader-send-into');
    const title = into.selectedOptions[0]?.textContent ?? '';
    expect(said).toHaveTextContent(m.reader_send_unsure({ title }));
    expect(screen.getByTestId('reader-send-title')).toHaveValue('Title a');
  });
});

describe('the flashcards of an article', () => {
  async function openCards(canUseFsrs = true) {
    const made = await openArticle();
    const createCard = vi.fn((_ws: string, _card: CreateFsrsCardRequest) => Promise.resolve({}));
    const api = { listCards: () => Promise.resolve({ canUseFsrs }), createCard };
    vi.spyOn(made.backend, 'fsrs').mockResolvedValue(api as unknown as FsrsApi);
    await press('reader-cards-open');
    await screen.findByTestId('reader-cards-dialog');
    return { ...made, createCard };
  }
  const make = async () => {
    await waitFor(() => {
      expect(screen.getByTestId('reader-cards-make')).toBeEnabled();
    });
    await press('reader-cards-make');
  };
  const fieldOf = (name: string, at: number) => {
    const field = screen.getAllByTestId<HTMLTextAreaElement>(name)[at];
    if (!field) throw new Error(`no ${name} at ${at}`);
    return field;
  };

  it('are made in the deck picked; a refused one stays as it was written, to be tried again', async () => {
    const { createCard, wiki, store } = await openCards();
    const deck = screen.getByTestId('reader-cards-deck');
    expect(within(deck).queryByText('My diary')).toBeNull();
    await fireEvent.change(deck, { target: { value: wiki.id } });
    await fireEvent.input(fieldOf('reader-card-front', 1), { target: { value: 'Rewritten' } });
    createCard.mockResolvedValueOnce({}).mockRejectedValueOnce(new BackendError(400));
    await make();
    expect(await screen.findByTestId('reader-card-refused')).toHaveTextContent(
      m.ai_drafts_not_made(),
    );
    expect(createCard.mock.calls[0]?.[1]).toMatchObject({
      cardKind: 'qa',
      front: 'Why first?',
      deckContainerId: wiki.id,
      source: { kind: 'reader', targetId: 'a', sectionAnchor: 'hl-h1', quote: 'First here.' },
    });
    expect(screen.getAllByTestId('reader-card-draft')).toHaveLength(1);
    expect(fieldOf('reader-card-front', 0)).toHaveValue('Rewritten');
    await make();
    await waitFor(() => {
      expect(screen.queryByTestId('reader-cards-dialog')).toBeNull();
    });
    expect(createCard).toHaveBeenCalledTimes(3);
    expect(store.notice).toBe(m.reader_cards_made({ count: 2 }));
  });

  it('hide the words chosen, and ask before what was written is lost', async () => {
    const { createCard } = await openCards();
    await press('reader-cards-kind-cloze');
    const front = fieldOf('reader-card-front', 0);
    expect(front).toHaveValue('{{c1::First}} here.');
    front.setSelectionRange(14, 18);
    const [hide] = screen.getAllByTestId('reader-card-hide');
    if (hide) await fireEvent.click(hide);
    expect(front).toHaveValue('First {{c1::here}}.');
    await fireEvent.keyDown(screen.getByTestId('reader-cards-dialog'), { key: 'Escape' });
    expect(await screen.findByText(m.ui_close_guard_unsaved())).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: m.shared_cancel() }));
    await make();
    await waitFor(() => {
      expect(createCard).toHaveBeenCalledTimes(2);
    });
    expect(createCard.mock.calls[0]?.[1]).toMatchObject({
      cardKind: 'cloze',
      clozeIndex: 1,
      front: 'First {{c1::here}}.',
    });
  });

  it('are not made on a plan without them, which is said', async () => {
    await openCards(false);
    expect(await screen.findByTestId('reader-cards-plan')).toHaveTextContent(
      m.fsrs_plan_readonly(),
    );
    expect(screen.queryByTestId('reader-cards-make')).toBeNull();
  });
});
