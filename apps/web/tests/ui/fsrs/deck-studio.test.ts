/**
 * The studio of the deck (`FsrsDeckPanel`): the thirty days ahead, the leeches with their
 * rewording and their own review, the tags, and the sheets to print.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import FsrsDeckPanel from '$lib/features/fsrs/FsrsDeckPanel.svelte';
import { BackendError } from '$lib/state/backend.ts';
import type { FsrsCardView } from '$lib/state/fsrs-types.ts';

import { setup } from '../../state/support.ts';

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
    tags: ['geo', 'a,b'],
    lapses: 4,
    dueAt: Date.now() + DAY * 40,
    source: { kind: 'file', targetId: 'f', containerId: 'c', pageNumber: 3 },
  },
  { ...NEVER, front: 'Slips <b>often</b>', lapses: 2, dueAt: Date.now() - DAY },
  { ...NEVER, front: 'In two days', dueAt: Date.now() + DAY * 2, lastReviewAt: Date.now() },
  { ...NEVER, front: 'With it', dueAt: Date.now() + DAY * 2, tags: ['rust'] },
];

async function studio({ total = DECK.length, canUseFsrs = true } = {}) {
  const { workspace, world } = setup();
  const workspaceId = world.workspace.id;
  const api = await workspace.backend.fsrs?.();
  if (!api) throw new Error('expected a deck');
  const base = await api.createCard(workspaceId, { cardKind: 'qa', front: 'Base', back: 'Answer' });
  let cards = DECK.map((over, at): FsrsCardView => ({
    ...base,
    id: `card-${String(at)}`,
    ...over,
  }));
  vi.spyOn(api, 'listCards').mockImplementation((_, query) => {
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
  return { api, onJumpSource, patch, rerender, workspaceId };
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
  const day = (at: number) => part('fsrs-forecast-day', (one) => one.dataset.day === String(at));
  const detail = () => screen.getByTestId('fsrs-forecast-detail').textContent.trim();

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

  it('tells the day picked, by a press and by the arrows, with one stop for Tab', async () => {
    await studio();
    await readAll();
    await press('fsrs-forecast-toggle');
    expect(day(0)).toHaveAttribute('aria-pressed', 'true');
    expect(detail()).toContain('today and overdue): 2 due');
    expect(screen.getByTestId('fsrs-forecast-detail')).toHaveAttribute('aria-live', 'polite');

    await fireEvent.click(day(1));
    expect(detail()).toContain(': 0 due');
    day(1).focus();
    for (const [key, at] of [
      ['ArrowRight', 2],
      ['End', 30],
      ['ArrowRight', 30],
      ['Home', 0],
      ['ArrowLeft', 0],
    ] as const) {
      await fireEvent.keyDown(document.activeElement as HTMLElement, { key });
      await waitFor(() => {
        expect(day(at)).toHaveFocus();
      });
      const stops = screen
        .getAllByTestId('fsrs-forecast-day')
        .filter((one) => one.getAttribute('aria-pressed') === 'true' && one.tabIndex === 0);
      expect(stops).toEqual([day(at)]);
      expect(day(at)).toHaveAccessibleName(detail());
    }
  });

  it('says that later days may have more where not every card was read', async () => {
    await studio({ total: 900 });
    await readAll();
    await press('fsrs-forecast-toggle');
    expect(screen.getByTestId('fsrs-forecast-scope')).toHaveTextContent('5 of 900');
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
    expect(screen.getByTestId('fsrs-tags-input')).toHaveValue('geo, a,b');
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

  it('refuses what the server would, before it is asked', async () => {
    const { patch } = await editing(1);
    const refused = async (words: string) => {
      await press('fsrs-edit-submit');
      expect(screen.getByTestId('fsrs-edit-error')).toHaveTextContent(words);
    };
    await type('fsrs-front-input', '  ');
    await refused('Enter the front');
    await type('fsrs-front-input', 'Not {{c1::Spain}}');
    await refused('at least one {{c2::…}}');
    await type('fsrs-front-input', '{{c2::France}}');
    await type(
      'fsrs-tags-input',
      Array.from({ length: 21 }, (_, at) => `t${String(at)}`).join(' '),
    );
    await refused('at most 20 tags');
    expect(patch).not.toHaveBeenCalled();
    await type('fsrs-tags-input', '#geo, #geo  europe');
    await press('fsrs-edit-submit');
    await closed();
    expect(patch.mock.calls[0]?.[2]).toEqual({ front: '{{c2::France}}', tags: ['geo', 'europe'] });
  });

  it('keeps what was typed where it was not saved, and says why', async () => {
    const { patch } = await editing(0);
    await type('fsrs-back-input', '');
    await press('fsrs-edit-submit');
    expect(screen.getByTestId('fsrs-edit-error')).toHaveTextContent('require a back');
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

it('shows and saves the cards of one tag, as a sheet with the answers and a quiz without', async () => {
  const saved: { name: string; blob: Blob }[] = [];
  let made = new Blob();
  vi.spyOn(URL, 'createObjectURL').mockImplementation((blob) => {
    if (blob instanceof Blob) made = blob;
    return 'blob:sheet';
  });
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(function (
    this: HTMLAnchorElement,
  ) {
    saved.push({ name: this.download, blob: made });
  });
  await studio();
  await readAll();
  const chip = (tag: string) => part('fsrs-tag-chip', (one) => one.dataset.tag === tag);
  expect(chip('geo')).toHaveTextContent(/#geo\s*2/);
  await fireEvent.click(chip('geo'));
  expect(chip('geo')).toHaveAttribute('aria-pressed', 'true');
  expect(fronts()).toEqual(['Due now', 'Capital of {{c2::France}}, not {{c1::Spain}}']);

  await press('fsrs-export-sheet-study');
  await press('fsrs-export-sheet-quiz');
  expect(saved.map(({ name }) => name)).toEqual([
    expect.stringMatching(/^FVOCI study sheet \d{4}-\d\d-\d\d\.html$/),
    expect.stringMatching(/^FVOCI quiz sheet \d{4}-\d\d-\d\d\.html$/),
  ]);
  const [study, quiz] = await Promise.all(
    saved.map(async ({ blob }) => new DOMParser().parseFromString(await blob.text(), 'text/html')),
  );
  expect(study?.querySelector('header')?.textContent).toContain('Tags: geo');
  expect(study?.querySelector('mark')?.textContent).toBe('France');
  expect(quiz?.querySelector('main > ol')?.textContent).toContain('Capital of _____, not Spain');
  expect(quiz?.querySelectorAll('main > ol > li')).toHaveLength(2);
  expect(screen.getByTestId('fsrs-export-notice')).toHaveTextContent(saved[1]?.name ?? 'none');

  await fireEvent.click(chip('geo'));
  expect(fronts()).toHaveLength(DECK.length);
});
