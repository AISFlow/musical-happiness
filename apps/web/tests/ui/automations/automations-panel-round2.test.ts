/**
 * Round-2 regression coverage for `AutomationsPanel` and `AutomationsSheet`:
 * resetting `DaysField` across date properties, displaying unlisted notify
 * recipients and enforcing `NOTIFY_MAX`, scoping `assigneeIncludes` by person
 * property, dry-run request sequencing, late-save refresh on reopen, initial
 * load retry, untitled card fallback in runs, and nested confirm focus return.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import AutomationsPanel from '$lib/features/automations/AutomationsPanel.svelte';
import AutomationsSheet from '$lib/features/automations/AutomationsSheet.svelte';
import { NOTIFY_MAX } from '$lib/features/automations/rule-draft.ts';
import { withDialogOpener } from '$lib/focus.ts';
import type { PropertyTemplate } from '$lib/logic/wire.ts';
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
  { id: 'due', name: 'Due', type: 'date', options: [] },
  { id: 'start', name: 'Start', type: 'date', options: [] },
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
  paused: null,
};

function deferred<T>() {
  let resolve: (value: T) => void = () => undefined;
  let reject: (error: unknown) => void = () => undefined;
  const promise = new Promise<T>((settle, fail) => {
    resolve = settle;
    reject = fail;
  });
  return { promise, resolve, reject };
}

function makeFixture(
  calls: Partial<BoardAutomations>,
  more: {
    people?: { id: string; username: string; displayName: string }[];
    realCards?: { id: string; title: string }[];
    userName?: (id: string) => string | undefined;
  } = {},
) {
  const people = more.people ?? [{ id: 'user-1', username: 'hana', displayName: 'Hana' }];
  const realCards = more.realCards ?? [{ id: 'card-1', title: 'Crash' }];
  const automations = { list: () => Promise.resolve([RULE]), ...calls } as BoardAutomations;
  const workspace = {
    info: { id: 'ws-1' },
    backend: { boardAutomations: () => Promise.resolve(automations) },
    userName: more.userName ?? ((id: string) => (id === 'user-1' ? 'Hana' : undefined)),
    locale: 'en',
    regional: { timeZone: 'UTC', hourCycle: undefined },
  } as unknown as Workspace;
  const board = {
    board: { id: 'board-1', cardProperties: PROPERTIES, isTemplate: false },
    people,
    realCards,
    card: (id: string) => realCards.find((card) => card.id === id),
  } as unknown as BoardStore;
  return { workspace, board, automations };
}

describe('automations UI regressions', () => {
  it('resets the days field and clears errors when switching between two date properties', async () => {
    const create = vi.fn<BoardAutomations['create']>((_ws, boardId, settings) =>
      Promise.resolve({ ...RULE, ...settings, id: 'rule-2', boardId, paused: null }),
    );
    const { workspace, board } = makeFixture({ create });
    render(AutomationsPanel, { workspace, board });
    await fireEvent.click(await screen.findByTestId('automation-new'));
    await fireEvent.input(screen.getByTestId('automation-name'), { target: { value: 'Dates' } });
    await fireEvent.change(screen.getByTestId('automation-action'), {
      target: { value: 'setProperty' },
    });
    await fireEvent.change(screen.getByTestId('automation-action-property'), {
      target: { value: 'due' },
    });
    await fireEvent.input(screen.getByTestId('automation-action-days'), {
      target: { value: '5' },
    });
    expect(screen.getByTestId<HTMLInputElement>('automation-action-days').value).toBe('5');

    await fireEvent.change(screen.getByTestId('automation-action-property'), {
      target: { value: 'start' },
    });
    expect(screen.getByTestId<HTMLInputElement>('automation-action-days').value).toBe('0');
    expect(screen.queryByTestId('automation-action-days-wrong')).toBeNull();
  });

  it('lists stored unlisted recipients in notifyUsers so they can be seen and unchecked', async () => {
    const withGone: Automation = {
      ...RULE,
      actions: [{ type: 'notifyUsers', assignees: false, userIds: ['user-gone'] }],
    };
    const { workspace, board } = makeFixture({ list: () => Promise.resolve([withGone]) });
    render(AutomationsPanel, { workspace, board });
    await fireEvent.click(await screen.findByTestId('automation-edit'));
    const gone = screen.getByLabelText<HTMLInputElement>('Unknown user');
    expect(gone.checked).toBe(true);
    await fireEvent.click(gone);
    expect(screen.getByTestId<HTMLButtonElement>('automation-save').disabled).toBe(true);
  });

  it('disables unchecked recipients once NOTIFY_MAX is reached and shows the limit', async () => {
    const people = Array.from({ length: NOTIFY_MAX + 1 }, (_, i) => ({
      id: `user-${i}`,
      username: `u${i}`,
      displayName: `User ${i}`,
    }));
    const full: Automation = {
      ...RULE,
      actions: [
        {
          type: 'notifyUsers',
          assignees: false,
          userIds: people.slice(0, NOTIFY_MAX).map((u) => u.id),
        },
      ],
    };
    const { workspace, board } = makeFixture(
      { list: () => Promise.resolve([full]) },
      { people, userName: (id) => people.find((u) => u.id === id)?.displayName },
    );
    render(AutomationsPanel, { workspace, board });
    await fireEvent.click(await screen.findByTestId('automation-edit'));
    const extra = screen.getByLabelText<HTMLInputElement>(`User ${NOTIFY_MAX} (@u${NOTIFY_MAX})`);
    expect(extra.disabled).toBe(true);
    expect(screen.getByTestId('automation-notify-limit')).toBeInTheDocument();
  });

  it('lets assigneeIncludes choose a specific person property or any person property', async () => {
    const create = vi.fn<BoardAutomations['create']>((_ws, boardId, settings) =>
      Promise.resolve({ ...RULE, ...settings, id: 'rule-2', boardId, paused: null }),
    );
    const { workspace, board } = makeFixture({ create });
    render(AutomationsPanel, { workspace, board });
    await fireEvent.click(await screen.findByTestId('automation-new'));
    await fireEvent.input(screen.getByTestId('automation-name'), { target: { value: 'Who' } });
    await fireEvent.change(screen.getByTestId('automation-add-condition-kind'), {
      target: { value: 'assigneeIncludes' },
    });
    await fireEvent.click(screen.getByTestId('automation-add-condition'));
    await fireEvent.change(screen.getByTestId('automation-condition-property'), {
      target: { value: 'owner' },
    });
    await fireEvent.input(screen.getByTestId('automation-action-comment'), {
      target: { value: 'Hi' },
    });
    await fireEvent.click(screen.getByTestId('automation-save'));
    await waitFor(() => {
      expect(create).toHaveBeenCalledOnce();
    });
    expect(create.mock.calls[0]?.[2].conditions).toEqual([
      { type: 'assigneeIncludes', propertyId: 'owner', userId: 'user-1' },
    ]);
  });

  it('drops stale A->B->A dry-run answers and clears busy state when switching cards', async () => {
    const first = deferred<Awaited<ReturnType<BoardAutomations['dryRun']>>>();
    const second = deferred<Awaited<ReturnType<BoardAutomations['dryRun']>>>();
    const dryRun = vi
      .fn<BoardAutomations['dryRun']>()
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise);
    const { workspace, board } = makeFixture(
      { dryRun },
      {
        realCards: [
          { id: 'card-1', title: 'Card A' },
          { id: 'card-2', title: 'Card B' },
        ],
      },
    );
    render(AutomationsPanel, { workspace, board });
    await fireEvent.click(await screen.findByTestId('automation-try'));
    const picker = screen.getByTestId<HTMLSelectElement>('automation-dry-run-card');
    const go = screen.getByTestId<HTMLButtonElement>('automation-dry-run-go');

    await fireEvent.change(picker, { target: { value: 'card-1' } });
    await fireEvent.click(go);
    await fireEvent.change(picker, { target: { value: 'card-2' } });
    expect(go.disabled).toBe(false);
    await fireEvent.change(picker, { target: { value: 'card-1' } });
    await fireEvent.click(go);
    expect(dryRun).toHaveBeenCalledTimes(2);

    second.resolve([{ automationId: 'rule-1', name: 'Fresh', verdict: 'fires', effects: [] }]);
    await screen.findByText('Fresh');
    first.resolve([
      { automationId: 'rule-1', name: 'Stale', verdict: 'notTriggered', effects: [] },
    ]);
    await Promise.resolve();
    expect(screen.getByText('Fresh')).toBeInTheDocument();
    expect(screen.queryByText('Stale')).toBeNull();
  });

  it('disables New rule on initial load failure and enables it after retry', async () => {
    const list = vi
      .fn<BoardAutomations['list']>()
      .mockRejectedValueOnce(new Error('offline'))
      .mockResolvedValueOnce([RULE]);
    const { workspace, board } = makeFixture({ list });
    render(AutomationsPanel, { workspace, board });
    const alert = await screen.findByRole('alert');
    await waitFor(() => {
      expect(alert.textContent).not.toBe('');
    });
    expect(screen.getByTestId<HTMLButtonElement>('automation-new').disabled).toBe(true);
    await fireEvent.click(screen.getByTestId('automation-retry'));
    expect(await screen.findByTestId('automation-rule')).toBeInTheDocument();
    expect(screen.getByTestId<HTMLButtonElement>('automation-new').disabled).toBe(false);
  });

  it('refreshes reopened panel when a previous save resolves late', async () => {
    const saved = deferred<Automation>();
    const serverRules: Automation[] = [];
    const create = vi.fn<BoardAutomations['create']>(() => saved.promise);
    const { workspace, board } = makeFixture({
      list: vi.fn<BoardAutomations['list']>(() => Promise.resolve([...serverRules])),
      create,
    });

    const firstMount = render(AutomationsPanel, { workspace, board });
    await waitFor(() => {
      expect(screen.getByTestId<HTMLButtonElement>('automation-new').disabled).toBe(false);
    });
    await fireEvent.click(screen.getByTestId('automation-new'));
    await fireEvent.input(screen.getByTestId('automation-name'), { target: { value: 'Late' } });
    await fireEvent.input(screen.getByTestId('automation-action-comment'), {
      target: { value: 'Hi' },
    });
    await fireEvent.click(screen.getByTestId('automation-save'));
    await waitFor(() => {
      expect(create).toHaveBeenCalledOnce();
    });

    firstMount.unmount();
    render(AutomationsPanel, { workspace, board });
    await screen.findByText(/No rules yet/);

    const made: Automation = { ...RULE, id: 'rule-late', name: 'Late', paused: null };
    serverRules.push(made);
    saved.resolve(made);
    expect((await screen.findByTestId('automation-rule')).textContent).toContain('Late');
  });

  it('falls back to Untitled instead of blank in RuleRuns for an untitled live card', async () => {
    const { workspace, board } = makeFixture(
      {
        runs: () =>
          Promise.resolve([
            {
              id: 'run-u',
              automationId: 'rule-1',
              cardId: 'card-untitled',
              outcome: 'applied' as const,
              effects: [],
              createdAt: 1,
            },
          ]),
      },
      { realCards: [{ id: 'card-untitled', title: '' }] },
    );
    render(AutomationsPanel, { workspace, board });
    await fireEvent.click(await screen.findByTestId('automation-runs-open'));
    const item = await screen.findByRole('listitem');
    expect(item.textContent).toContain('Untitled');
  });

  it('returns focus to Delete on nested confirm cancel and to View menu when AutomationsSheet closes', async () => {
    const { workspace, board } = makeFixture({});
    const opener = document.createElement('button');
    opener.textContent = 'View menu';
    document.body.appendChild(opener);
    opener.focus();
    withDialogOpener(opener, () => {
      render(AutomationsSheet, { open: true, workspace, board });
    });
    const del = await screen.findByTestId('automation-delete');
    del.focus();
    await fireEvent.click(del);
    const cancel = await screen.findByRole('button', { name: 'Cancel' });
    await waitFor(() => {
      expect(screen.getByRole('alertdialog').contains(document.activeElement)).toBe(true);
    });
    await fireEvent.click(cancel);
    await waitFor(() => {
      expect(screen.queryByRole('alertdialog')).toBeNull();
    });
    await waitFor(() => {
      expect(document.activeElement).toBe(del);
    });

    // Closing the sheet restores focus to the View menu opener captured via withDialogOpener.
    await fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    await waitFor(() => {
      expect(screen.queryByTestId('automations')).toBeNull();
    });
    await waitFor(() => {
      expect(document.activeElement).toBe(opener);
    });
    opener.remove();
  });
});
