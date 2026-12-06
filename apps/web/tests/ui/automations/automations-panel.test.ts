/**
 * The automations of a board, as its admin sees them: each rule with its
 * "when … if … then …" and why it is paused; the switch of a rule sends its
 * changes one after another and shows what the server answered; a rule built
 * from kinds and choices is sent as the builder shows it, and what the server
 * refuses is named where it is; a dry run says what each rule would do.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import AutomationsPanel from '$lib/features/automations/AutomationsPanel.svelte';
import type { PropertyTemplate } from '$lib/logic/wire.ts';
import { BackendError } from '$lib/state/backend.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import type { Automation, BoardAutomations } from '$lib/state/board-automation-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(() => {
  cleanup();
});

const PROPERTIES: PropertyTemplate[] = [
  {
    id: 'status',
    name: 'Status',
    type: 'select',
    options: [
      { id: 'todo', label: 'To do', color: 'blue' },
      { id: 'done', label: 'Done', color: 'green' },
    ],
  },
  { id: 'owner', name: 'Owner', type: 'person', options: [] },
];

const RULE: Automation = {
  id: 'rule-1',
  boardId: 'board-1',
  name: 'Close',
  enabled: true,
  trigger: { type: 'commentAdded' },
  conditions: [],
  actions: [{ type: 'moveToColumn', propertyId: 'status', optionId: 'done' }],
  timeZone: 'UTC',
  ownerId: 'user-2',
  createdBy: 'user-2',
  createdAt: 1,
  updatedAt: 1,
  paused: 'ownerLostAccess',
};

function shown(calls: Partial<BoardAutomations>): void {
  const automations = { list: () => Promise.resolve([RULE]), ...calls } as BoardAutomations;
  const workspace = {
    info: { id: 'ws-1' },
    backend: { boardAutomations: () => Promise.resolve(automations) },
    userName: (id: string) => (id === 'user-1' ? 'Hana' : undefined),
    locale: 'en',
    regional: { timeZone: 'Asia/Seoul', hourCycle: undefined },
  } as unknown as Workspace;
  const board = {
    board: { id: 'board-1', cardProperties: PROPERTIES, isTemplate: false },
    people: [{ id: 'user-1', username: 'hana', displayName: 'Hana' }],
    realCards: [{ id: 'card-1', title: 'Crash' }],
    card: (id: string) => (id === 'card-1' ? { id, title: 'Crash' } : undefined),
  } as unknown as BoardStore;
  render(AutomationsPanel, { workspace, board });
}

/** A promise and what settles it. */
function deferred<T>() {
  let resolve: (value: T) => void = () => undefined;
  const promise = new Promise<T>((settle) => {
    resolve = settle;
  });
  return { promise, resolve };
}

describe('the list of rules', () => {
  it('says each rule in words and why one that is on does not run', async () => {
    shown({});
    const rule = await screen.findByTestId('automation-rule');
    expect(rule.textContent).toContain('Close');
    expect(rule.textContent).toContain('Done');
    expect(within(rule).getByTestId('automation-paused').textContent).toContain('Turn it on again');
  });

  it('sends the changes of a switch one after another and shows the last answer', async () => {
    const first = deferred<Automation>();
    const setEnabled = vi
      .fn<BoardAutomations['setEnabled']>()
      .mockReturnValueOnce(first.promise)
      .mockResolvedValueOnce({ ...RULE, enabled: true, paused: null });
    shown({ setEnabled });
    const toggle = await screen.findByRole('switch');
    await fireEvent.click(toggle);
    await fireEvent.click(toggle);
    expect(setEnabled).toHaveBeenCalledTimes(1);
    first.resolve({ ...RULE, enabled: false, paused: null });
    await waitFor(() => {
      expect(setEnabled).toHaveBeenCalledTimes(2);
    });
    await waitFor(() => {
      expect(screen.getByRole('switch').getAttribute('aria-checked')).toBe('true');
    });
    expect(screen.queryByTestId('automation-paused')).toBeNull();
  });
});

it('says in the reader’s words why a run did nothing', async () => {
  const runs = vi.fn<BoardAutomations['runs']>(() =>
    Promise.resolve([
      {
        id: 'run-2',
        automationId: 'rule-1',
        cardId: 'card-1',
        outcome: 'skipped',
        reason: 'cardRefused',
        effects: [],
        createdAt: 2,
      },
      {
        id: 'run-1',
        automationId: 'rule-1',
        cardId: 'card-1',
        outcome: 'applied',
        effects: [{ type: 'commented', text: 'Closed.' }],
        createdAt: 1,
      },
    ]),
  );
  shown({ runs });
  await fireEvent.click(await screen.findByTestId('automation-runs-open'));
  const lines = await screen.findAllByRole('listitem');
  expect(lines[0]?.textContent).toContain('The card could not take what it writes');
  expect(lines[0]?.querySelector('[data-reason]')?.getAttribute('data-reason')).toBe('cardRefused');
  expect(lines[1]?.querySelector('[data-reason]')).toBeNull();
});

describe('the builder', () => {
  it('sends the rule as it shows it, with the reader’s time zone', async () => {
    const create = vi.fn<BoardAutomations['create']>((_ws, boardId, settings) =>
      Promise.resolve({ ...RULE, ...settings, id: 'rule-2', boardId, paused: null }),
    );
    shown({ create });
    await fireEvent.click(await screen.findByTestId('automation-new'));
    await fireEvent.input(screen.getByTestId('automation-name'), { target: { value: ' Triage ' } });
    await fireEvent.change(screen.getByTestId('automation-trigger'), {
      target: { value: 'propertyChanged' },
    });
    await fireEvent.change(screen.getByTestId('automation-trigger-to'), {
      target: { value: 'done' },
    });
    await fireEvent.change(screen.getByTestId('automation-add-condition'), {
      target: { value: 'isTopLevel' },
    });
    await fireEvent.input(screen.getByTestId('automation-action-comment'), {
      target: { value: 'Closed.' },
    });
    await fireEvent.change(screen.getByTestId('automation-add-action'), {
      target: { value: 'moveToColumn' },
    });
    expect(screen.getByTestId<HTMLSelectElement>('automation-add-action').value).toBe('');
    await fireEvent.click(screen.getByTestId('automation-save'));
    await waitFor(() => {
      expect(create).toHaveBeenCalledOnce();
    });
    expect(create.mock.calls[0]?.[2]).toEqual({
      name: 'Triage',
      enabled: true,
      trigger: { type: 'propertyChanged', propertyId: 'status', to: 'done' },
      conditions: [{ type: 'isTopLevel' }],
      actions: [
        { type: 'addComment', text: 'Closed.' },
        { type: 'moveToColumn', propertyId: 'status', optionId: 'todo' },
      ],
      timeZone: 'Asia/Seoul',
    });
    expect(await screen.findAllByTestId('automation-rule')).toHaveLength(2);
  });

  it('names where the server refused the rule, and stays', async () => {
    const create = vi.fn<BoardAutomations['create']>(() =>
      Promise.reject(
        new BackendError(400, {
          errors: [{ pointer: '/actions/0/text', detail: 'too long', reason: 'too_long' }],
        }),
      ),
    );
    shown({ create });
    await fireEvent.click(await screen.findByTestId('automation-new'));
    await fireEvent.input(screen.getByTestId('automation-name'), { target: { value: 'Long' } });
    await fireEvent.input(screen.getByTestId('automation-action-comment'), {
      target: { value: 'x' },
    });
    await fireEvent.click(screen.getByTestId('automation-save'));
    const said = await screen.findByRole('alert');
    await waitFor(() => {
      expect(said.textContent).toContain('Then 1');
    });
    expect(screen.getByTestId('automation-editor')).toBeTruthy();
  });
});

it('says what each rule would do to a card, and writes nothing', async () => {
  const dryRun = vi.fn<BoardAutomations['dryRun']>(() =>
    Promise.resolve([
      {
        automationId: 'rule-1',
        name: 'Close',
        verdict: 'fires',
        effects: [{ type: 'set', propertyId: 'status', before: 'todo', after: 'done' }],
      },
    ]),
  );
  shown({ dryRun });
  await fireEvent.click(await screen.findByTestId('automation-try'));
  await fireEvent.change(screen.getByTestId('automation-dry-run-card'), {
    target: { value: 'card-1' },
  });
  await fireEvent.click(screen.getByTestId('automation-dry-run-go'));
  await waitFor(() => {
    expect(dryRun).toHaveBeenCalledWith('ws-1', 'board-1', 'card-1');
  });
  const verdict = await screen.findByText('Would run');
  expect(verdict.closest('li')?.textContent).toContain('To do → Done');
});
