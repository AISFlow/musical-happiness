/**
 * The automations of a board, looked into: rules worth a second look are said
 * over the list, marked on each and said again where one is written, and none
 * is kept from being saved; trying the rules shows what would change by name,
 * on one card or on a few asked of one after another, until another trial is
 * chosen; and the log of a rule narrows by outcome, names its cards and copies
 * as Markdown.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import AutomationsPanel from '$lib/features/automations/AutomationsPanel.svelte';
import { sampleOf } from '$lib/features/automations/sample-run.ts';
import type { PropertyTemplate } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import type {
  Automation,
  AutomationRun,
  BoardAutomations,
  DryRunRule,
} from '$lib/state/board-automation-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

const option = (id: string, label: string) => ({ id, label, color: 'blue' as const });
const PROPERTIES: PropertyTemplate[] = [
  {
    ...{ id: 'status', name: 'Status', type: 'select' },
    options: [option('todo', 'To do'), option('done', 'Done')],
  },
  { id: 'phase', name: 'Phase', type: 'select', options: [option('p1', 'One')] },
  { id: 'owner', name: 'Owner', type: 'person', options: [] },
];

const rule = (id: string, name: string, more: Partial<Automation>): Automation => ({
  ...{ id, name, boardId: 'board-1', enabled: true, conditions: [], timeZone: 'UTC' },
  ...{ ownerId: 'user-1', createdBy: 'user-1', createdAt: 1, updatedAt: 1, paused: null },
  trigger: { type: 'commentAdded' },
  actions: [{ type: 'moveToColumn', propertyId: 'status', optionId: 'done' }],
  ...more,
});
const CLOSE = rule('r1', 'Close', {});
const REOPEN = rule('r2', 'Reopen', {
  actions: [{ type: 'moveToColumn', propertyId: 'status', optionId: 'todo' }],
});
const FOLLOW = rule('r3', 'Follow', {
  trigger: { type: 'propertyChanged', propertyId: 'phase' },
  actions: [{ type: 'addComment', text: 'Hi' }],
});

function shown(calls: Partial<BoardAutomations>, rules = [CLOSE], count = 2) {
  const automations = { list: () => Promise.resolve(rules), ...calls } as BoardAutomations;
  const cards = Array.from({ length: count }, (_, at) => ({
    ...{ id: `card-${String(at + 1)}`, title: `Card ${String(at + 1)}` },
  }));
  const workspace = {
    info: { id: 'ws-1' },
    backend: { boardAutomations: () => Promise.resolve(automations) },
    userName: (id: string) => (id === 'user-1' ? 'Hana' : undefined),
    ...{ locale: 'en', regional: { timeZone: 'Asia/Seoul', hourCycle: undefined } },
  } as unknown as Workspace;
  const board = {
    board: { id: 'board-1', cardProperties: PROPERTIES, isTemplate: false },
    people: [{ id: 'user-1', username: 'hana', displayName: 'Hana' }],
    realCards: cards,
    card: (id: string) => cards.find((one) => one.id === id),
  } as unknown as BoardStore;
  return render(AutomationsPanel, { workspace, board });
}

const answer = (
  automationId: string,
  verdict: DryRunRule['verdict'],
  effects: DryRunRule['effects'] = [],
): DryRunRule => ({ automationId, name: `Rule ${automationId}`, verdict, effects });

const text = (element: Element | null | undefined): string =>
  (element?.textContent ?? '').replace(/\s+/g, ' ').trim();

afterEach(cleanup);

describe('what is worth checking', () => {
  it('is said over the list by name, and marked on each rule it is about', async () => {
    shown({}, [CLOSE, REOPEN, FOLLOW]);
    const notices = await screen.findByTestId('automation-notices');
    const lines = within(notices).getAllByRole('listitem');
    expect(lines.map(text)).toEqual([
      'Overlap “Close” and “Reopen” can run on the same event and write the same property (Status). Where both run on a card, what “Reopen” writes stays, as it runs later.',
    ]);
    const chips = screen
      .getAllByTestId('automation-rule')
      .map((one) => within(one).queryAllByTestId('automation-notice-chip').map(text));
    expect(chips).toEqual([['Overlap'], ['Overlap'], []]);
  });

  it('is said of many rules a few at a time, until all of it is asked for', async () => {
    // Every other rule closes a card and the rest open it again: nine pairs of the six.
    const six = Array.from({ length: 6 }, (_, at) => ({
      ...(at % 2 === 0 ? CLOSE : REOPEN),
      ...{ id: `r${String(at)}`, name: `Rule ${String(at)}` },
    }));
    shown({}, six);
    const notices = within(await screen.findByTestId('automation-notices'));
    expect(notices.getByRole('heading', { level: 3 })).toHaveTextContent('Worth checking');
    expect(notices.getAllByRole('listitem')).toHaveLength(8);
    await fireEvent.click(notices.getByRole('button', { name: 'Show all 9', expanded: false }));
    expect(notices.getAllByRole('listitem')).toHaveLength(9);
    await fireEvent.click(notices.getByRole('button', { name: 'Show fewer', expanded: true }));
    expect(notices.getAllByRole('listitem')).toHaveLength(8);
  });

  it('is said as a rule is written, which is saved all the same', async () => {
    const create = vi.fn<BoardAutomations['create']>((_ws, _board, settings) =>
      Promise.resolve({ ...CLOSE, ...settings, id: 'r9' }),
    );
    shown({ create }, [CLOSE]);
    await fireEvent.click(await screen.findByTestId('automation-new'));
    expect(screen.queryByTestId('automation-notices')).toBeNull();
    await fireEvent.change(screen.getByTestId('automation-trigger'), {
      target: { value: 'commentAdded' },
    });
    await fireEvent.change(screen.getByTestId('automation-action'), {
      target: { value: 'moveToColumn' },
    });
    const once = /^Worth checking \(1\): Overlap$/;
    // It has no name yet, and is called what it is.
    expect(text(screen.getByTestId('automation-notices'))).toContain('“Close” and “New rule”');
    expect(screen.getByTestId('automation-notices-said')).toHaveTextContent(once);
    await fireEvent.input(screen.getByTestId('automation-name'), { target: { value: 'Mine' } });
    expect(text(screen.getByTestId('automation-notices'))).toContain('“Close” and “Mine”');
    // What is announced stays as it was, not said again with every letter of the name.
    expect(screen.getByTestId('automation-notices-said')).toHaveTextContent(once);
    expect(screen.getByTestId('automation-notices').closest('[aria-live]')).toBeNull();
    await fireEvent.click(screen.getByTestId('automation-save'));
    await waitFor(() => {
      expect(create).toHaveBeenCalledOnce();
    });
  });
});

describe('trying the rules', () => {
  const open = async (mode: 'card' | 'sample'): Promise<void> => {
    await fireEvent.click(await screen.findByTestId('automation-try'));
    if (mode === 'sample') await fireEvent.click(screen.getByTestId('automation-try-on-sample'));
  };
  const go = () => fireEvent.click(screen.getByTestId('automation-dry-run-go'));

  it('shows each change as before and after, by name, and what is not there as empty or gone', async () => {
    const effects: DryRunRule['effects'] = [
      { type: 'set', propertyId: 'status', before: 'todo', after: 'done' },
      { type: 'set', propertyId: 'owner', before: null, after: 'user-1' },
      { type: 'set', propertyId: 'phase', before: '01998a7e-gone', after: undefined },
      { type: 'commented', text: 'Closed.' },
      { type: 'notified', userIds: ['user-1'] },
    ];
    shown({ dryRun: () => Promise.resolve([answer('r1', 'fires', effects)]) });
    await open('card');
    await fireEvent.change(screen.getByTestId('automation-dry-run-card'), {
      target: { value: 'card-1' },
    });
    await go();
    const item = await screen.findByRole('listitem');
    const lines = [...item.querySelectorAll('[data-effect]')].map(text);
    expect(lines.slice(0, 3)).toEqual([
      'Status: To do → Done',
      'Owner: (empty) → Hana',
      expect.stringMatching(/^Phase: .+ → \(empty\)$/),
    ]);
    expect(lines[3]).toContain('Closed.');
    expect(lines[4]).toContain('(Hana)');
    expect(text(item)).not.toContain('01998a7e');
    expect(item.querySelectorAll('[data-empty]')).toHaveLength(2);
  });

  it('asks of a sample one card after another, and sums up each rule', async () => {
    const asked: string[] = [];
    const settle: ((answer: DryRunRule[] | Error) => void)[] = [];
    const dryRun = (_ws: string, _board: string, cardId: string) =>
      new Promise<DryRunRule[]>((resolve, reject) => {
        asked.push(cardId);
        settle.push((said) => {
          if (said instanceof Error) reject(said);
          else resolve(said);
        });
      });
    shown({ dryRun }, [CLOSE], 9);
    await open('sample');
    await go();
    const said = () => text(screen.getByTestId('automation-dry-run-said'));
    const moved = answer('r1', 'fires', [
      { type: 'set', propertyId: 'status', before: 'todo', after: 'done' },
    ]);
    const answers = [
      [moved, answer('r2', 'conditionsUnmet')],
      new Error('offline'),
      [answer('r1', 'notTriggered'), answer('r2', 'conditionsUnmet')],
      // The second rule was deleted meanwhile.
      [moved],
      [answer('r1', 'notTriggered')],
    ];
    for (const [at, one] of answers.entries()) {
      await waitFor(() => {
        expect(asked).toHaveLength(at + 1);
      });
      expect(said()).toBe(`Trying card ${String(at + 1)} of 5…`);
      settle[at]?.(one);
    }
    await waitFor(() => {
      expect(said()).toBe('Cards tried: 4. Rules that would run on at least one: 1.');
    });
    expect(asked).toEqual(['card-1', 'card-3', 'card-5', 'card-7', 'card-9']);
    const rows = [
      ...screen.getByTestId('automation-sample-matrix').querySelectorAll('tbody tr'),
    ].map((row) => [
      ...[...row.querySelectorAll('[data-verdict]')].map((cell) =>
        cell.getAttribute('data-verdict'),
      ),
      text(row.querySelector('.count')),
    ]);
    expect(rows).toEqual([
      ['fires', 'failed', 'notTriggered', 'fires', 'notTriggered', '2 of 4'],
      ['conditionsUnmet', 'failed', 'conditionsUnmet', 'absent', 'absent', '0 of 2'],
    ]);
    // What each letter stands for is there to read, with nothing to rest a pointer on.
    const legend = within(screen.getByTestId('automation-sample-legend')).getAllByRole('listitem');
    expect(legend.map(text)).toEqual([
      ...['a. Its conditions are not met', 'b. Could not be tried', 'c. Not fired by this card'],
      'd. No such rule when the card was tried',
    ]);
    const changes = screen.getByTestId('automation-sample-changes');
    expect([...changes.querySelectorAll('p')].map(text)).toEqual([
      'Rule r1',
      ...['Card 1', 'Status: To do → Done'],
      ...['Card 7', 'Status: To do → Done'],
    ]);
  });

  it.each(['one card is chosen', 'it is closed'])('stops asking once %s', async (how) => {
    let settle: (rules: DryRunRule[]) => void = () => undefined;
    const dryRun = vi.fn<BoardAutomations['dryRun']>(
      () => new Promise((resolve) => (settle = resolve)),
    );
    const { unmount } = shown({ dryRun });
    await open('sample');
    await go();
    await waitFor(() => {
      expect(dryRun).toHaveBeenCalledOnce();
    });
    if (how === 'it is closed') unmount();
    else await fireEvent.click(screen.getByTestId('automation-try-on-card'));
    settle([answer('r1', 'fires')]);
    await new Promise((resolve) => setTimeout(resolve));
    expect(dryRun).toHaveBeenCalledOnce();
    if (how === 'it is closed') return;
    expect(text(screen.getByTestId('automation-dry-run-said'))).toBe('');
    expect(screen.queryByTestId('automation-sample-matrix')).toBeNull();
  });

  it('says that none could be tried where every card failed', async () => {
    shown({ dryRun: () => Promise.reject(new Error('offline')) });
    await open('sample');
    await go();
    await waitFor(() => {
      expect(text(screen.getByRole('alert'))).not.toBe('');
    });
    expect(screen.queryByTestId('automation-sample-cards')).toBeNull();
  });

  it('spreads the sample over the board, each card once', () => {
    const upTo = (count: number) => Array.from({ length: count }, (_, at) => at);
    expect(sampleOf(upTo(3))).toEqual([0, 1, 2]);
    expect(sampleOf(upTo(101))).toEqual([0, 25, 50, 75, 100]);
    for (const count of [5, 6, 7, 8]) expect(new Set(sampleOf(upTo(count))).size).toBe(5);
  });
});

describe('the log of a rule', () => {
  const run = (id: string, more: Partial<AutomationRun>): AutomationRun => ({
    ...{ id, automationId: 'r1', cardId: 'card-1', outcome: 'applied', effects: [] },
    createdAt: Date.UTC(2026, 11, 16, 3),
    ...more,
  });
  const MOVED = { type: 'set', propertyId: 'status', before: 'todo', after: 'done' } as const;
  const TOLD = { type: 'notified', userIds: ['user-1'] } satisfies AutomationRun['effects'][0];
  const RUNS = [
    run('a', { effects: [MOVED] }),
    run('b', { outcome: 'skipped', reason: 'cardRefused', cardId: 'card-deleted' }),
    run('c', { effects: [{ type: 'commented', text: 'a | @b' }, MOVED, TOLD], cardId: 'card-2' }),
  ];
  const cardsShown = () => screen.queryAllByTestId('automation-run-card').map(text);
  const filter = (name: string) => screen.getByRole('button', { name });

  it('names each card, narrows by outcome, and copies what it shows', async () => {
    const writeText = vi.fn((_said: string) => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    shown({ runs: () => Promise.resolve(RUNS) });
    await fireEvent.click(await screen.findByTestId('automation-runs-open'));
    expect(await screen.findByRole('button', { name: 'All 3' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    // A card the board no longer has is said by its identifier.
    expect(cardsShown()).toEqual(['Card 1', 'card-deleted', 'Card 2']);

    await fireEvent.click(filter('Skipped / Refused 1'));
    expect(cardsShown()).toEqual(['card-deleted']);
    await fireEvent.click(filter('Acted 2'));
    expect(cardsShown()).toEqual(['Card 1', 'Card 2']);

    await fireEvent.click(screen.getByTestId('automation-runs-copy'));
    const lines = (writeText.mock.calls[0]?.[0] ?? '').split('\n');
    expect(lines[0]).toMatch(/^# .*Close/);
    expect(lines).toContain('- Runs shown: Acted (2)');
    const table = lines.filter((line) => line.startsWith('|'));
    expect(table[0]).toBe('| Time (Asia/Seoul) | Result | Card | What it did |');
    expect(table).toHaveLength(4);
    expect(table[2]).toContain('| Card 1 | Status: To do → Done |');
    // What was typed is text, adds no column and calls nobody; the effects are lines of one row.
    expect(table[3]).toMatch(/a \\\| @\u200bb.*<br>Status: To do → Done<br>.*\(Hana\) \|$/);
  });
});
