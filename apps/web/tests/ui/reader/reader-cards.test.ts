/**
 * The flashcards drafted of the highlights of an article: made in one go and known by their
 * highlights, with what was written kept wherever a card was not made.
 */
import { cleanup, fireEvent, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { FSRS } from '$lib/api/contract-bounds.ts';
import { wrongOf, type CardKind } from '$lib/features/reader/reader-cards.svelte.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { CreateFsrsCardRequest, FsrsApi } from '$lib/state/fsrs-types.ts';
import { BackendError } from '$lib/state/problems.ts';
import type { ReaderHighlightCard } from '$lib/state/reader-types.ts';

import { HIGHLIGHTS, openArticle, press, second } from './article-fixtures.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

async function openCards(highlights = HIGHLIGHTS, canUseFsrs = true) {
  const made = await openArticle(highlights);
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

describe('the flashcards of an article', () => {
  it('are made in the deck picked; a refused one stays as it was written, to be tried again', async () => {
    const { makeCard, createCard, wiki, store } = await openCards();
    const deck = screen.getByTestId('reader-cards-deck');
    expect(within(deck).queryByText('My diary')).toBeNull();
    await fireEvent.change(deck, { target: { value: wiki.id } });
    await fireEvent.input(fieldOf('reader-card-front', 1), { target: { value: 'Rewritten' } });
    const refusing = makeCard.getMockImplementation();
    makeCard.mockImplementationOnce((...of) => refusing?.(...of) ?? Promise.reject(new Error()));
    makeCard.mockRejectedValueOnce(new BackendError(400));
    await make();
    expect(await screen.findByTestId('reader-card-refused')).toHaveTextContent(
      m.ai_drafts_not_made(),
    );
    expect(makeCard.mock.calls[0]?.slice(1)).toEqual([
      { itemId: 'a', highlightId: 'h1' },
      'qa',
      {
        front: 'Why first?',
        back: 'First here.\n\n— Title a\nhttps://example.com/a',
        deckContainerId: wiki.id,
      },
    ]);
    expect(screen.getAllByTestId('reader-card-draft')).toHaveLength(1);
    expect(fieldOf('reader-card-front', 0)).toHaveValue('Rewritten');
    await make();
    await waitFor(() => {
      expect(screen.queryByTestId('reader-cards-dialog')).toBeNull();
    });
    expect(makeCard).toHaveBeenCalledTimes(3);
    expect(createCard).not.toHaveBeenCalled();
    expect(store.notice).toBe(m.reader_cards_made({ count: 2 }));
    // The highlights are known to have their cards, and are offered none again.
    expect(store.open?.highlights.map(({ fsrsCardId }) => fsrsCardId)).toEqual([
      'card-h1',
      'card-h2',
    ]);
  });

  it('hide the words chosen, and ask before what was written is lost', async () => {
    const { makeCard } = await openCards();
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
      expect(makeCard).toHaveBeenCalledTimes(2);
    });
    expect(makeCard.mock.calls[0]?.slice(2)).toMatchObject([
      'cloze',
      { front: 'First {{c1::here}}.' },
    ]);
  });

  it('are not made on a plan without them, which is said', async () => {
    await openCards(HIGHLIGHTS, false);
    expect(await screen.findByTestId('reader-cards-plan')).toHaveTextContent(
      m.fsrs_plan_readonly(),
    );
    expect(screen.queryByTestId('reader-cards-make')).toBeNull();
  });
});

describe('the flashcards of an article that are not all made', () => {
  const rows = () => screen.getAllByTestId('reader-card-draft');
  const pickOf = (at: number) => {
    const row = rows()[at];
    if (!row) throw new Error(`no card at ${at}`);
    return within(row).getByRole('checkbox');
  };

  it('stay while one no answer came to is left, with what was written of it', async () => {
    const { makeCard, store } = await openCards();
    await fireEvent.input(fieldOf('reader-card-front', 0), { target: { value: 'Rewritten' } });
    makeCard.mockRejectedValueOnce(new BackendError(0));
    await make();
    const lost = await screen.findByTestId('reader-card-refused');
    expect(lost).toHaveTextContent(m.ai_drafts_answer_lost());
    // The other was not sent after it, and this one is not sent again unasked.
    expect(makeCard).toHaveBeenCalledOnce();
    expect(pickOf(0)).toHaveAttribute('aria-checked', 'false');
    expect(pickOf(1)).toHaveAttribute('aria-checked', 'true');
    await make();
    expect(await screen.findByText(m.reader_cards_made({ count: 1 }))).toBeInTheDocument();
    expect(makeCard.mock.calls.map(([, { highlightId }]) => highlightId)).toEqual(['h1', 'h2']);
    await waitFor(() => {
      expect(pickOf(0)).toBeEnabled();
    });
    // Closing, it would still be in the page for a while.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.getByTestId('reader-cards-dialog')).toHaveAttribute('data-state', 'open');
    expect(store.notice).toBe('');
    expect(rows()).toHaveLength(1);
    expect(fieldOf('reader-card-front', 0)).toHaveValue('Rewritten');
    expect(screen.getByTestId('reader-card-refused')).toHaveTextContent(m.ai_drafts_answer_lost());
  });

  it.each([
    ['one is gone, which leaves the others to be made', 404, m.problem_gone, false, 2],
    ['the deck picked may be what is gone', 404, m.problem_gone, true, 1],
    ['the place refuses them, and no more are sent', 403, m.problem_forbidden, false, 1],
  ] as const)('say so where %s', async (_name, status, said, inDeck, sent) => {
    const { makeCard, wiki } = await openCards();
    const value = inDeck ? wiki.id : '';
    await fireEvent.change(screen.getByTestId('reader-cards-deck'), { target: { value } });
    makeCard.mockRejectedValueOnce(new BackendError(status));
    await make();
    expect(await screen.findByTestId('reader-card-refused')).toHaveTextContent(said());
    await waitFor(() => {
      expect(pickOf(0)).toBeEnabled();
    });
    // What is gone is not tried again unasked: the next press goes on to the rest.
    expect(pickOf(0)).toHaveAttribute('aria-checked', String(status !== 404));
    expect(makeCard).toHaveBeenCalledTimes(sent);
  });

  it('leave out a highlight that has its card, picked by hand alone', async () => {
    const had = { ...second, fsrsCardId: 'card' };
    const { makeCard } = await openCards([...HIGHLIGHTS.slice(0, 1), had]);
    expect(pickOf(1)).toHaveAttribute('aria-checked', 'false');
    expect(screen.getByTestId('reader-card-had')).toHaveTextContent(m.reader_card_exists());
    const all = screen.getByRole('checkbox', { name: m.ai_drafts_all() });
    await fireEvent.click(all);
    await fireEvent.click(all);
    expect(pickOf(0)).toHaveAttribute('aria-checked', 'true');
    expect(pickOf(1)).toHaveAttribute('aria-checked', 'false');
    await make();
    await waitFor(() => {
      expect(screen.queryByTestId('reader-cards-dialog')).toBeNull();
    });
    expect(makeCard).toHaveBeenCalledOnce();
  });

  it('keep what was written where the highlight turns out to have its card, and count none', async () => {
    const { makeCard, store } = await openCards([second]);
    await fireEvent.input(fieldOf('reader-card-front', 0), { target: { value: 'Rewritten' } });
    makeCard.mockResolvedValueOnce({
      highlight: { ...second, fsrsCardId: 'card' },
      created: false,
    } as ReaderHighlightCard);
    await make();
    expect(await screen.findByTestId('reader-card-had')).toHaveTextContent(
      m.reader_notice_card_kept(),
    );
    expect(fieldOf('reader-card-front', 0)).toHaveValue('Rewritten');
    expect(pickOf(0)).toHaveAttribute('aria-checked', 'false');
    expect(screen.queryByText(m.reader_cards_made({ count: 1 }))).toBeNull();
    expect(store.open?.highlights[0]?.fsrsCardId).toBe('card');
  });

  it('are cards of their own where the highlight is another reader’s', async () => {
    const { makeCard, createCard } = await openCards([{ ...second, mine: false }]);
    await make();
    await waitFor(() => {
      expect(createCard).toHaveBeenCalledOnce();
    });
    expect(createCard.mock.calls[0]?.[1]).toMatchObject({
      cardKind: 'qa',
      source: { kind: 'reader', targetId: 'a', sectionAnchor: 'hl-h2', quote: 'Second there.' },
    });
    expect(makeCard).not.toHaveBeenCalled();
  });
});

describe('a card as it is written', () => {
  const full = '가'.repeat(FSRS.cardTextMaxChars);

  it.each<[string, CardKind, string, string, ReturnType<typeof wrongOf>]>([
    ['with both its sides', 'qa', 'Q', 'A', undefined],
    ['as long as may be, blanks around it aside', 'qa', ` ${full} `, 'A', undefined],
    ['with a question too long', 'qa', `${full}가`, 'A', 'long'],
    ['with an answer too long', 'cloze', '{{c1::a}}', `${full}가`, 'long'],
    ['with no question', 'qa', ' ', 'A', 'front'],
    ['with no answer', 'qa', 'Q', ' ', 'back'],
    ['with words hidden', 'cloze', 'A {{c1::b}} {{c2::c}}', '', undefined],
    ['with nothing hidden', 'cloze', 'A b', '', 'cloze'],
    // The server makes the card of a highlight of its first deletion.
    ['with no first deletion', 'cloze', 'A {{c2::b}}', '', 'cloze'],
  ])('is checked %s', (_name, kind, front, back, wrong) => {
    expect(wrongOf(kind, { front, back })).toBe(wrong);
  });
});
