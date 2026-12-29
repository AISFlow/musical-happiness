/**
 * The studio of the deck (`FsrsDeckPanel`): the thirty days ahead, the leeches with their
 * rewording and their own review, the tags, and the sheets to print.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import FsrsDeckPanel from '$lib/features/fsrs/FsrsDeckPanel.svelte';
import { BackendError } from '$lib/state/backend.ts';
import type { FsrsCardView, FsrsSourceJump } from '$lib/state/fsrs-types.ts';

import { settle, setup } from '../../state/support.ts';
import { held, holdNext } from '../../support/held.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const DAY = 86_400_000;
const NEVER = { lapses: 0, difficulty: 5, stability: 10, state: 'review' } as const;

/** What each card of the deck is, over a card made new: one due, two leeches, two later. */
const DECK: readonly Partial<FsrsCardView>[] = [
  { ...NEVER, front: 'Due now', tags: ['geo'] },
  {
    ...NEVER,
    cardKind: 'cloze',
    front: 'Capital of {{c2::France}}, not {{c1::Spain}}',
    clozeIndex: 2,
    back: 'Imported ',
    // As an import may leave them: with a comma, a `#`, and one twice.
    tags: ['geo', 'a,b', '#exam', 'geo'],
    lapses: 4,
    dueAt: Date.now() + DAY * 40,
    source: { kind: 'file', targetId: 'f', containerId: 'c', pageNumber: 3 },
  },
  { ...NEVER, front: 'Slips <b>often</b>', lapses: 2, dueAt: Date.now() - DAY },
  { ...NEVER, front: 'In two days', dueAt: Date.now() + DAY * 2, lastReviewAt: Date.now() },
  { ...NEVER, front: 'With it', dueAt: Date.now() + DAY * 2, tags: ['rust'] },
];

async function studio(over: { deck?: typeof DECK; total?: number; canUseFsrs?: boolean } = {}) {
  const { deck = DECK, total = deck.length, canUseFsrs = true } = over;
  const { workspace, world } = setup();
  const workspaceId = world.workspace.id;
  const api = await workspace.backend.fsrs?.();
  if (!api) throw new Error('expected a deck');
  const base = await api.createCard(workspaceId, { cardKind: 'qa', front: 'Base', back: 'Answer' });
  let cards = deck.map((over, at): FsrsCardView => ({
    ...base,
    id: `card-${String(at)}`,
    ...over,
  }));
  const list = vi.spyOn(api, 'listCards').mockImplementation((_, query) => {
    const due = cards.filter((card) => card.dueAt <= Date.now());
    const listed = query?.dueOnly ? due : cards;
    return Promise.resolve({ cards: listed, dueCount: due.length, totalCount: total, canUseFsrs });
  });
  const patch = vi.spyOn(api, 'patchCard').mockImplementation((_, id, request) => {
    const changed = Object.fromEntries(
      Object.entries(request).filter(([, value]) => value !== null),
    );
    cards = cards.map((card) => (card.id === id ? { ...card, ...changed } : card));
    const [card] = cards.filter((one) => one.id === id);
    return card ? Promise.resolve(card) : Promise.reject(new Error('no such card'));
  });
  const onJumpSource = vi.fn();
  const { rerender } = render(FsrsDeckPanel, { props: { workspace, workspaceId, onJumpSource } });
  await screen.findByTestId('fsrs-card-list');
  return { api, list, onJumpSource, patch, rerender, workspaceId };
}

/** The first of the parts named `id` that `is` it. */
function part(id: string, is: (one: HTMLElement) => boolean = () => true): HTMLElement {
  const found = screen.getAllByTestId(id).find(is);
  if (!found) throw new Error(`no such ${id}`);
  return found;
}
const press = (id: string) => fireEvent.click(screen.getByTestId(id));
const fronts = () => screen.getAllByTestId('fsrs-card-front').map((one) => one.textContent.trim());

/** The whole deck, read. */
async function readAll(): Promise<void> {
  await press('fsrs-filter-all');
  await waitFor(() => {
    expect(fronts()).toHaveLength(DECK.length);
  });
}

describe('the days ahead', () => {
  it('counts nothing ahead from the due cards alone, and reads the deck where it is asked to', async () => {
    await studio();
    expect(screen.queryByTestId('fsrs-forecast-body')).toBeNull();
    await press('fsrs-forecast-toggle');
    expect(screen.getByTestId('fsrs-forecast-due-only')).toHaveTextContent(
      'Showing due cards only',
    );
    expect(screen.queryByTestId('fsrs-forecast-day')).toBeNull();

    await press('fsrs-forecast-read-all');
    expect(await screen.findAllByTestId('fsrs-forecast-day')).toHaveLength(31);
    expect(screen.getByTestId('fsrs-filter-all')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByTestId('fsrs-forecast-toggle')).toHaveFocus();
    expect(screen.getByTestId('fsrs-forecast-scope')).toHaveTextContent('All 5 cards');
    for (const [figure, value] of [
      ['backlog', '2'],
      ['scheduled', '2'],
      ['average', '0.1'],
      ['later', '1'],
      ['recall', '100%'],
      ['stage-young', '5'],
      ['stage-leeches', '2'],
    ] as const) {
      expect(screen.getByTestId(`fsrs-forecast-${figure}`)).toHaveTextContent(value);
    }
    expect(screen.getByTestId('fsrs-forecast-peak')).toHaveTextContent('2 due');
    expect(screen.getByTestId('fsrs-forecast-recall-note')).toHaveTextContent('local estimate');
  });

  it('are of a clock read only while it is open, and of the cards that were read', async () => {
    const [set, clear] = [vi.spyOn(window, 'setInterval'), vi.spyOn(window, 'clearInterval')];
    const ticks = () => set.mock.results.filter((_, at) => set.mock.calls[at]?.[1] === 60_000);
    await studio({ deck: [...DECK.slice(0, 1), ...DECK.slice(-1)], total: 900 });
    await press('fsrs-filter-all');
    expect(ticks()).toEqual([]);
    await press('fsrs-forecast-toggle');
    expect(await screen.findByTestId('fsrs-forecast-average')).toHaveTextContent(/^< 0\.1$/);
    expect(screen.getByRole('heading', { name: 'Deck by maturity', level: 3 })).toBeVisible();
    expect(screen.getByTestId('fsrs-forecast-scope')).toHaveTextContent('2 of 900');
    const [tick] = ticks();
    await press('fsrs-forecast-toggle');
    expect(ticks()).toHaveLength(1);
    expect(clear).toHaveBeenCalledWith(tick?.value);
  });
});

describe('the leeches', () => {
  it('are those read, each with how it stands, its source and its refusal in its own place', async () => {
    const { api, onJumpSource } = await studio();
    expect(screen.getByTestId('fsrs-leech-toggle')).toHaveTextContent('Leeches (1)');
    await press('fsrs-leech-toggle');
    expect(screen.getByTestId('fsrs-leech-due-only')).toBeVisible();
    await readAll();
    const [first, second] = screen.getAllByTestId('fsrs-leech-item');
    expect(screen.getAllByTestId('fsrs-leech-item')).toHaveLength(2);
    expect(first).toHaveTextContent('Capital of France, not Spain');
    expect(first).toHaveTextContent('Forgotten 4× · Difficulty 5 of 10 · Stability 10 days');
    expect(second).toHaveTextContent('Slips <b>often</b>');
    expect(screen.getByTestId('fsrs-leech-jump')).toHaveTextContent('File · p. 3');

    const jump = { available: false, reason: 'unavailable' };
    const resolve = vi.spyOn(api, 'resolveSource').mockResolvedValue(jump as never);
    await press('fsrs-leech-jump');
    expect(await screen.findByTestId('fsrs-leech-unavailable')).toBeVisible();
    expect(screen.queryByTestId('fsrs-source-unavailable')).toBeNull();
    resolve.mockResolvedValue({ ...jump, available: true } as never);
    await press('fsrs-leech-jump');
    await waitFor(() => {
      expect(onJumpSource).toHaveBeenCalledOnce();
    });
    expect(screen.queryByTestId('fsrs-leech-unavailable')).toBeNull();
  });

  it('are drilled alone, and the review of the due cards stays what it was', async () => {
    await studio();
    await readAll();
    expect(screen.getByTestId('fsrs-start-review')).toHaveTextContent('(2)');
    await press('fsrs-leech-drill');
    expect(screen.getByTestId('fsrs-review-progress')).toHaveTextContent('Card 1 of 2');
    expect(screen.getByTestId('fsrs-review-front')).toHaveTextContent('Capital of […], not Spain');
    await press('fsrs-review-back');
    await press('fsrs-start-review');
    expect(screen.getByTestId('fsrs-review-front')).toHaveTextContent('Due now');
  });

  it('are not drilled while another filter is read', async () => {
    const { list } = await studio();
    await readAll();
    holdNext(list);
    await press('fsrs-filter-due');
    expect(screen.getByTestId('fsrs-leech-drill')).toBeDisabled();
    await readAll();
    await waitFor(() => {
      expect(screen.getByTestId('fsrs-leech-drill')).toBeEnabled();
    });
  });

  it.each([
    ['drill', 'review-session'],
    ['edit', 'edit-dialog'],
  ])('are not left in their %s for a source asked for before', async (act, opened) => {
    const { api, onJumpSource } = await studio();
    await readAll();
    await press('fsrs-leech-toggle');
    const jump = held<FsrsSourceJump>();
    vi.spyOn(api, 'resolveSource').mockReturnValue(jump.promise);
    await press('fsrs-leech-jump');
    await fireEvent.click(part(`fsrs-leech-${act}`));
    jump.answer({ available: true } as FsrsSourceJump);
    await settle();
    expect(onJumpSource).not.toHaveBeenCalled();
    expect(screen.getByTestId(`fsrs-${opened}`)).toBeVisible();
  });

  it('are shown twenty at a time, and said to be of a part where the deck was cut', async () => {
    const deck = Array.from({ length: 45 }, () => ({ ...NEVER, lapses: 2 }));
    await studio({ deck, total: 900 });
    await press('fsrs-leech-toggle');
    expect(screen.queryByTestId('fsrs-leech-cut')).toBeNull();
    await press('fsrs-filter-all');
    expect(await screen.findByTestId('fsrs-leech-cut')).toHaveTextContent('45 of 900');
    for (const most of [20, 40]) {
      expect(screen.getAllByTestId('fsrs-leech-item')).toHaveLength(most);
      await press('fsrs-leech-more');
    }
    expect(screen.getAllByTestId('fsrs-leech-item')).toHaveLength(45);
    expect(screen.queryByTestId('fsrs-leech-more')).toBeNull();
  });

  it('and the deck are read and exported, not changed, on a plan without FSRS', async () => {
    await studio({ canUseFsrs: false });
    await press('fsrs-leech-toggle');
    expect(screen.getByTestId('fsrs-leech-item')).toBeVisible();
    expect(screen.getByTestId('fsrs-leech-drill')).toBeDisabled();
    expect(screen.queryByTestId('fsrs-leech-edit')).toBeNull();
    expect(screen.queryByTestId('fsrs-card-edit')).toBeNull();
    expect(screen.getByTestId('fsrs-export-sheet-quiz')).toBeEnabled();
  });
});

describe('the rewording of a card', () => {
  const type = (id: string, value: string) =>
    fireEvent.input(screen.getByTestId(id), { target: { value } });

  /** The editor of the card at `at` of the whole deck. */
  async function editing(at: number) {
    const made = await studio();
    await readAll();
    const row = part('fsrs-card-item', (one) => one.dataset.cardId === `card-${String(at)}`);
    await fireEvent.click(within(row).getByTestId('fsrs-card-edit'));
    await screen.findByTestId('fsrs-edit-dialog');
    return made;
  }
  const closed = () =>
    waitFor(() => {
      expect(screen.queryByTestId('fsrs-edit-dialog')).toBeNull();
    });

  it('sends what was changed alone, and nothing where nothing was', async () => {
    const { patch, workspaceId } = await editing(1);
    await press('fsrs-edit-submit');
    await closed();
    expect(patch).not.toHaveBeenCalled();

    await press('fsrs-leech-toggle');
    await fireEvent.click(part('fsrs-leech-edit'));
    await type('fsrs-front-input', ' Paris is in {{c2::France}} ');
    await press('fsrs-edit-submit');
    await closed();
    expect(patch).toHaveBeenLastCalledWith(workspaceId, 'card-1', {
      front: 'Paris is in {{c2::France}}',
    });
    expect(screen.getAllByTestId('fsrs-leech-front')[0]).toHaveTextContent('Paris is in France');
    expect(fronts()[1]).toBe('Paris is in {{c2::France}}');
  });

  it('adds a tag to those there are and takes one off, each of them whole', async () => {
    const { patch } = await editing(1);
    await type('fsrs-tags-input', 'rivers');
    await press('fsrs-edit-submit');
    await closed();
    expect(patch.mock.lastCall?.[2]).toEqual({ tags: ['geo', 'a,b', '#exam', 'rivers'] });

    await press('fsrs-leech-toggle');
    await fireEvent.click(part('fsrs-leech-edit'));
    await fireEvent.click(await screen.findByRole('button', { name: 'Remove tag a,b' }));
    expect(screen.getByTestId('fsrs-tags-input')).toHaveFocus();
    await press('fsrs-edit-submit');
    await closed();
    expect(patch.mock.lastCall?.[2]).toEqual({ tags: ['geo', '#exam', 'rivers'] });
  });

  it('is locked while its card is saved, and not let go of by the save of another', async () => {
    const { patch } = await editing(0);
    const save = async (words: string) => {
      expect(screen.getByTestId('fsrs-back-input')).toBeEnabled();
      await type('fsrs-back-input', words);
      const answer = holdNext(patch);
      await press('fsrs-edit-submit');
      for (const id of ['front-input', 'back-input', 'tags-input', 'edit-submit']) {
        expect(screen.getByTestId(`fsrs-${id}`)).toBeDisabled();
      }
      return answer;
    };
    const first = await save('One');
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await closed();
    await fireEvent.click(part('fsrs-card-edit', (one) => !one.hasAttribute('disabled')));
    const second = await save('Two');
    first.refuse(new Error('offline'));
    await settle();
    expect(screen.getByTestId('fsrs-back-input')).toBeDisabled();
    expect(screen.queryByTestId('fsrs-edit-error')).toBeNull();
    second.refuse(new Error('offline'));
    expect(await screen.findByTestId('fsrs-edit-error')).toBeVisible();
    expect(screen.getByTestId('fsrs-back-input')).toBeEnabled();
  });

  it('and the making of one refuse what the server would, before it is asked', async () => {
    const { patch } = await editing(1);
    await type('fsrs-front-input', 'Not {{c1::Spain}}');
    await press('fsrs-edit-submit');
    expect(screen.getByTestId('fsrs-edit-error')).toHaveTextContent('at least one {{c2::…}}');
    expect(patch).not.toHaveBeenCalled();
    await type('fsrs-front-input', '{{c2::France}}');
    await type('fsrs-tags-input', '#geo, #geo  europe');
    await press('fsrs-edit-submit');
    await closed();
    const tags = ['geo', 'a,b', '#exam', 'europe'];
    expect(patch.mock.calls[0]?.[2]).toEqual({ front: '{{c2::France}}', tags });

    await press('fsrs-open-create');
    await type('fsrs-front-input', 'Of {{c2::France}}');
    await press('fsrs-create-submit');
    expect(screen.getByTestId('fsrs-create-error')).toHaveTextContent('at least one {{c1::…}}');
    await type('fsrs-front-input', 'Of {{c1::France}}');
    await type('fsrs-tags-input', 'x'.repeat(65));
    await press('fsrs-create-submit');
    expect(screen.getByTestId('fsrs-create-error')).toHaveTextContent('64 characters each');
  });

  it('keeps what was typed where it was not saved, and says why', async () => {
    const { patch } = await editing(0);
    await type('fsrs-back-input', 'Better');
    patch.mockRejectedValueOnce(new Error('offline'));
    await press('fsrs-edit-submit');
    await waitFor(() => {
      expect(screen.getByTestId('fsrs-edit-error')).toHaveTextContent('was not saved');
    });
    patch.mockRejectedValueOnce(new BackendError(403, { reason: 'plan_limit' }));
    await press('fsrs-edit-submit');
    await waitFor(() => {
      expect(screen.getByTestId('fsrs-edit-error')).toHaveTextContent('plan does not include');
    });
    expect(screen.getByTestId('fsrs-back-input')).toHaveValue('Better');
    expect(screen.getByTestId('fsrs-edit-submit')).toBeDisabled();
  });
});

it('leaves the tag and the editor of one workspace behind on the way to another', async () => {
  const { rerender } = await studio();
  await readAll();
  await fireEvent.click(part('fsrs-tag-chip', (one) => one.dataset.tag === 'rust'));
  await press('fsrs-card-edit');
  await screen.findByTestId('fsrs-edit-dialog');
  await rerender({ workspaceId: 'another' });
  await waitFor(() => {
    expect(screen.queryByTestId('fsrs-edit-dialog')).toBeNull();
  });
  await waitFor(() => {
    expect(fronts()).toHaveLength(DECK.length);
  });
  for (const chip of screen.getAllByTestId('fsrs-tag-chip')) {
    expect(chip).toHaveAttribute('aria-pressed', 'false');
  }
});
