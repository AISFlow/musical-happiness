/**
 * Regression tests for Wave 29H R1 fixes across GoalsStore, GoalsWorkspace,
 * GoalFormDialog, KeyResultFormDialog, GoalDetailPane, KeyResultRow, and
 * TodayGoalCheckins, and for the review after it: the progress a check-in sets,
 * dropped goals, removals that ask first, and the store's writes and queries.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CheckinComposer from '$lib/features/goals/CheckinComposer.svelte';
import GoalDetailPane from '$lib/features/goals/GoalDetailPane.svelte';
import GoalFormDialog from '$lib/features/goals/GoalFormDialog.svelte';
import GoalsWorkspace from '$lib/features/goals/GoalsWorkspace.svelte';
import KeyResultFormDialog from '$lib/features/goals/KeyResultFormDialog.svelte';
import KeyResultRow from '$lib/features/goals/KeyResultRow.svelte';
import TodayGoalCheckins from '$lib/features/today/TodayGoalCheckins.svelte';
import { statusCounts } from '$lib/logic/goal-view.ts';
import type { TodayGoalCheckin, TodayWorkspaceMeta } from '$lib/state/backend.ts';
import type {
  CreateGoalCheckinRequest,
  Goal,
  GoalCheckin,
  GoalDetail,
  GoalList,
  GoalsApi,
  GoalView,
  KeyResultView,
  ListGoalsQuery,
  PatchGoalRequest,
} from '$lib/state/goal-types.ts';
import { GoalsStore } from '$lib/state/goals.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(cleanup);

function makeGoal(overrides: Partial<Goal> = {}): Goal {
  return {
    id: 'g-1',
    workspaceId: 'w-1',
    parentGoalId: null,
    ownerUserId: 'u-alice',
    createdBy: 'u-alice',
    title: 'Grow the product',
    description: '',
    periodLabel: '2026',
    startDate: null,
    dueDate: null,
    status: 'on_track',
    sortOrder: 0,
    archivedAt: null,
    createdAt: 1_000,
    updatedAt: 1_000,
    ...overrides,
  };
}

function makeView(overrides: Partial<Goal> = {}): GoalView {
  return {
    goal: makeGoal(overrides),
    progressPercent: 0,
    keyResults: [],
    latestCheckin: null,
    needsCheckin: true,
  };
}

function makeKr(overrides: Partial<KeyResultView> = {}): KeyResultView {
  return {
    id: 'kr-1',
    goalId: 'g-1',
    title: 'Pages written',
    unit: 'pages',
    startValue: 0,
    currentValue: 0,
    targetValue: 100,
    weight: 1,
    sourceKind: 'manual',
    sourceContainerId: null,
    sourceTitle: null,
    sourceReadable: true,
    live: false,
    syncedAt: null,
    progressPercent: 0,
    sortOrder: 0,
    createdAt: 1_000,
    updatedAt: 1_000,
    ...overrides,
  };
}

function makeCheckin(overrides: Partial<GoalCheckin> = {}): GoalCheckin {
  return {
    id: 'c-1',
    goalId: 'g-1',
    authorId: 'u-bob',
    status: 'at_risk',
    progressPercent: 40,
    progressNote: 'Halfway',
    blockersNote: '',
    nextFocusNote: 'Ship',
    createdAt: 2_000,
    ...overrides,
  };
}

function makeWorkspace(api: GoalsApi, meId = 'u-alice') {
  const learnUsers = vi.fn(async () => undefined);
  const report = vi.fn();
  const names = new Map<string, string>([
    ['u-alice', 'Alice'],
    ['u-bob', 'Bob'],
  ]);
  const workspace = {
    me: { id: meId, username: 'alice', displayName: 'Alice' },
    info: { id: 'w-1', name: 'Product', role: 'member' },
    containers: [],
    backend: { goals: async () => api },
    learnUsers,
    report,
    userName: (id: string) => names.get(id),
  } as unknown as Workspace;
  return { workspace, learnUsers, report };
}

function makeList(goals: GoalView[]): GoalList {
  return {
    goals,
    periods: [...new Set(goals.map((g) => g.goal.periodLabel).filter(Boolean))],
    activeCount: goals.filter((g) => g.goal.archivedAt === null).length,
    activeLimit: 200,
  };
}

function makeApi(overrides: Partial<GoalsApi> = {}): GoalsApi {
  return {
    list: vi.fn(async () => makeList([])),
    get: vi.fn(async () => ({ view: makeView(), childGoalIds: [], history: [] })),
    create: vi.fn(async () => makeView()),
    patch: vi.fn(async () => makeView()),
    remove: vi.fn(async () => undefined),
    createKeyResult: vi.fn(async () => makeKr()),
    patchKeyResult: vi.fn(async () => makeKr()),
    removeKeyResult: vi.fn(async () => undefined),
    checkins: vi.fn(async () => ({ checkins: [], nextCursor: null })),
    postCheckin: vi.fn(async () => ({ checkin: makeCheckin(), goal: makeView() })),
    removeCheckin: vi.fn(async () => undefined),
    ...overrides,
  };
}

describe('GoalsStore R1 regressions', () => {
  it('learns teammate check-in authors, preserves catalog/status counts, and avoids 404 on remove', async () => {
    const year = makeView({ id: 'g-year', title: 'Grow', periodLabel: '2026', status: 'on_track' });
    const quarter = makeView({
      id: 'g-q4',
      title: 'Ship beta',
      periodLabel: '2026 Q4',
      parentGoalId: 'g-year',
      status: 'at_risk',
    });
    const all = [year, quarter];
    const list = vi.fn(async (_ws: string, query: ListGoalsQuery) => {
      const filtered = all.filter((v) => {
        if (!query.includeArchived && v.goal.archivedAt !== null) return false;
        if (query.period && v.goal.periodLabel !== query.period) return false;
        if (query.status && v.goal.status !== query.status) return false;
        return true;
      });
      return makeList(filtered);
    });
    const get = vi.fn(async (_ws: string, id: string): Promise<GoalDetail> => {
      const view = all.find((v) => v.goal.id === id) ?? quarter;
      return { view, childGoalIds: id === 'g-year' ? ['g-q4'] : [], history: [] };
    });
    const patch = vi.fn(async () => makeView());
    const checkins = vi.fn(async () => ({
      checkins: [makeCheckin({ goalId: 'g-q4', authorId: 'u-bob' })],
      nextCursor: null,
    }));
    const api = makeApi({ list, get, patch, checkins });
    const { workspace, learnUsers } = makeWorkspace(api);
    const store = new GoalsStore(workspace, 'w-1');

    await store.load({});
    await store.select('g-q4');
    expect(learnUsers).toHaveBeenCalledWith(['u-bob']);

    // Filtering by status keeps all status counts in statusPool and full catalog.
    await store.load({ status: 'at_risk' });
    expect(store.list?.goals.map((g) => g.goal.id)).toEqual(['g-q4']);
    expect(statusCounts(store.statusPool)).toEqual({
      on_track: 1,
      at_risk: 1,
      off_track: 0,
      achieved: 0,
    });
    expect(store.catalog.map((g) => g.goal.id)).toEqual(['g-year', 'g-q4']);

    // Failed patch does not trigger a refresh that would wipe open form drafts.
    const listCallsBefore = list.mock.calls.length;
    patch.mockRejectedValueOnce(new Error('due before start'));
    await expect(store.patch('g-q4', { dueDate: '2025-01-01' })).rejects.toThrow(
      'due before start',
    );
    expect(list.mock.calls.length).toBe(listCallsBefore);

    // Removing the selected goal clears selection before refreshing (no 404 detail/checkins calls).
    get.mockClear();
    checkins.mockClear();
    await store.remove('g-q4');
    expect(store.selectedId).toBeUndefined();
    expect(get).not.toHaveBeenCalled();
    expect(checkins).not.toHaveBeenCalled();
  });
});

describe('Goal UI R1 regressions', () => {
  it('preserves GoalFormDialog edits on failed save/refresh and omits dangling aria-describedby', async () => {
    const goal = makeGoal({ id: 'g-1', title: 'Original title', description: 'Original note' });
    const onSave = vi.fn(async () => false);
    const { rerender } = render(GoalFormDialog, {
      props: {
        open: true,
        goal,
        hasChildren: false,
        goals: [makeView(goal)],
        saving: false,
        onSave,
      },
    });
    const titleInput = screen.getByTestId('goal-form-title');
    const select = screen.getByRole('combobox');
    expect(select).not.toHaveAttribute('aria-describedby');

    await fireEvent.input(titleInput, { target: { value: 'Edited title' } });
    await fireEvent.click(screen.getByTestId('goal-form-save'));
    await waitFor(() => {
      expect(screen.getByRole('alert')).toBeInTheDocument();
    });
    // Replacing `goal` with a fresh object identity must not overwrite user edits.
    await rerender({
      open: true,
      goal: { ...goal },
      hasChildren: false,
      goals: [makeView(goal)],
      saving: false,
      onSave,
    });
    expect(titleInput).toHaveValue('Edited title');
  });

  it('commits reverting KeyResultRow slider during in-flight save and uses SPA navigation on source links', async () => {
    const onValue = vi.fn();
    const onOpenContainer = vi.fn();
    const manual = makeKr({ id: 'kr-m', currentValue: 0, targetValue: 100 });
    render(KeyResultRow, {
      props: {
        kr: manual,
        containerHref: (id: string) => `/w/w-1/courses/${id}`,
        onOpenContainer,
        onValue,
        onRemove: vi.fn(),
      },
    });
    const slider = screen.getByTestId('key-result-slider');
    await fireEvent.change(slider, { target: { value: '50' } });
    // Before server updates kr.currentValue from 0, user reverts slider back to 0.
    await fireEvent.change(slider, { target: { value: '0' } });
    expect(onValue.mock.calls).toEqual([[50], [0]]);

    cleanup();
    const live = makeKr({
      id: 'kr-c',
      sourceKind: 'time_hours',
      sourceContainerId: 'c-42',
      sourceTitle: 'Rust Course',
      live: true,
    });
    render(KeyResultRow, {
      props: {
        kr: live,
        containerHref: (id: string) => `/w/w-1/courses/${id}`,
        onOpenContainer,
        onValue,
        onRemove: vi.fn(),
      },
    });
    const link = screen.getByRole('link', { name: 'Rust Course' });
    expect(link).toHaveAttribute('href', '/w/w-1/courses/c-42');
    const click = new MouseEvent('click', { bubbles: true, cancelable: true, button: 0 });
    link.dispatchEvent(click);
    expect(click.defaultPrevented).toBe(true);
    expect(onOpenContainer).toHaveBeenCalledWith('c-42');
  });

  it('resets KeyResultFormDialog on reopen and blocks invalid weight/start==target', async () => {
    const onSave = vi.fn(async () => false);
    const { rerender } = render(KeyResultFormDialog, {
      props: { open: true, boards: [], saving: false, onSave },
    });
    const titleInput = screen.getByTestId('key-result-form-title');
    const targetInput = screen.getByTestId('key-result-form-target');
    await fireEvent.input(titleInput, { target: { value: 'Draft KR' } });
    await fireEvent.input(targetInput, { target: { value: '0' } });
    expect(screen.getByTestId('key-result-form-save')).toBeDisabled();

    await fireEvent.input(targetInput, { target: { value: '10' } });
    expect(screen.getByTestId('key-result-form-save')).toBeEnabled();
    await fireEvent.click(screen.getByTestId('key-result-form-save'));
    await waitFor(() => {
      expect(screen.getByRole('alert')).toBeInTheDocument();
    });

    await rerender({ open: false, boards: [], saving: false, onSave });
    await rerender({ open: true, boards: [], saving: false, onSave });
    expect(screen.getByTestId('key-result-form-title')).toHaveValue('');
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('hides Delete in GoalDetailPane when caller lacks permission', async () => {
    const detail: GoalDetail = { view: makeView(), childGoalIds: [], history: [] };
    const { rerender } = render(GoalDetailPane, {
      props: {
        detail,
        goals: [detail.view],
        canDelete: false,
        goalHref: (id: string) => `/w/w-1/goals/${id}`,
        containerHref: (id: string) => `/w/w-1/b/${id}`,
        onGoal: vi.fn(),
        onOpenContainer: vi.fn(),
        onEdit: vi.fn(),
        onArchive: vi.fn(),
        onDelete: vi.fn(),
        onAddKeyResult: vi.fn(),
        onValue: vi.fn(),
        onRemoveKeyResult: vi.fn(),
      },
    });
    expect(screen.queryByRole('button', { name: 'Delete' })).not.toBeInTheDocument();

    await rerender({
      detail,
      goals: [detail.view],
      canDelete: true,
      goalHref: (id: string) => `/w/w-1/goals/${id}`,
      containerHref: (id: string) => `/w/w-1/b/${id}`,
      onGoal: vi.fn(),
      onOpenContainer: vi.fn(),
      onEdit: vi.fn(),
      onArchive: vi.fn(),
      onDelete: vi.fn(),
      onAddKeyResult: vi.fn(),
      onValue: vi.fn(),
      onRemoveKeyResult: vi.fn(),
    });
    expect(screen.getByRole('button', { name: 'Delete' })).toBeInTheDocument();
  });

  it('shows archived toggle, blocks check-in composer on archived goals, and shows initial load error', async () => {
    const archived = makeView({ id: 'g-arch', title: 'Done last year', archivedAt: 5_000 });
    const api = makeApi({
      list: vi.fn(async (_ws: string, q: ListGoalsQuery) =>
        makeList(q.includeArchived ? [archived] : []),
      ),
      get: vi.fn(async () => ({ view: archived, childGoalIds: [], history: [] })),
    });
    const { workspace } = makeWorkspace(api);
    render(GoalsWorkspace, {
      props: {
        workspace,
        workspaceId: 'w-1',
        goalId: 'g-arch',
        goalHref: (id: string | undefined) => `/w/w-1/goals${id ? `/${id}` : ''}`,
        containerHref: (id: string) => `/w/w-1/b/${id}`,
        onGoal: vi.fn(),
        onOpenContainer: vi.fn(),
      },
    });
    await waitFor(() => {
      expect(screen.getByTestId('checkin-archived-notice')).toBeInTheDocument();
    });
    expect(screen.queryByTestId('checkin-composer')).not.toBeInTheDocument();
    await fireEvent.click(screen.getByTestId('goals-include-archived'));
    await waitFor(() => {
      expect(screen.getByTestId('goal-card')).toHaveTextContent('Done last year');
    });

    cleanup();
    const failingApi = makeApi({
      list: vi.fn(async () => {
        throw new Error('offline');
      }),
    });
    const { workspace: failingWs } = makeWorkspace(failingApi);
    render(GoalsWorkspace, {
      props: {
        workspace: failingWs,
        workspaceId: 'w-1',
        goalId: undefined,
        goalHref: () => '/w/w-1/goals',
        containerHref: () => '/w/w-1/b/1',
        onGoal: vi.fn(),
        onOpenContainer: vi.fn(),
      },
    });
    await waitFor(() => {
      expect(screen.getByTestId('goals-load-error')).toBeInTheDocument();
    });
    expect(screen.queryByTestId('goals-empty')).not.toBeInTheDocument();
  });

  it('renders per-workspace chips on TodayGoalCheckins when multiple workspaces have due goals', async () => {
    const makeDue = (goalId: string, wsId: string, wsName: string): TodayGoalCheckin => ({
      goalId,
      title: goalId,
      periodLabel: '2026 Q4',
      status: 'on_track',
      lastCheckinAt: null,
      workspace: {
        workspaceId: wsId,
        workspaceName: wsName,
        orgId: 'o-1',
        orgName: 'Org',
        isPersonal: false,
      },
    });
    const onOpen = vi.fn();
    const spaceOf = (item: { workspace: TodayWorkspaceMeta }) => item.workspace.workspaceName;
    const due = [
      makeDue('g-a1', 'w-a', 'Alpha'),
      makeDue('g-b1', 'w-b', 'Beta'),
      makeDue('g-b2', 'w-b', 'Beta'),
    ];
    render(TodayGoalCheckins, { props: { due, more: false, spaceOf, onOpen } });
    const chips = screen.getAllByTestId('today-goal-checkins');
    expect(chips).toHaveLength(2);
    expect(chips[0]).toHaveTextContent('Alpha · 1 goal check-in this week');
    expect(chips[1]).toHaveTextContent('Beta · 2 goal check-ins this week');
    const beta = chips[1];
    if (!beta) throw new Error('expected Beta workspace chip');
    await fireEvent.click(beta);
    expect(onOpen).toHaveBeenCalledWith('w-b');
  });
});

describe('Goals review regressions', () => {
  const workspaceProps = (workspace: Workspace) => ({
    workspace,
    workspaceId: 'w-1',
    goalId: 'g-1',
    goalHref: (id: string | undefined) => `/w/w-1/goals${id ? `/${id}` : ''}`,
    containerHref: (id: string) => `/w/w-1/b/${id}`,
    onGoal: vi.fn(),
    onOpenContainer: vi.fn(),
  });

  it('sets the progress of a goal without key results in its check-in, and only there', async () => {
    const onPost = vi.fn(async (_request: CreateGoalCheckinRequest) => true);
    const { rerender } = render(CheckinComposer, {
      props: { current: 'on_track', manualPercent: 30, saving: false, onPost },
    });
    const slider = screen.getByTestId('checkin-percent');
    expect(slider).toHaveValue('30');
    await fireEvent.input(slider, { target: { value: '70' } });
    await fireEvent.click(screen.getByTestId('checkin-submit'));
    await waitFor(() => {
      expect(onPost).toHaveBeenCalledTimes(1);
    });
    expect(onPost.mock.calls[0]?.[0]).toMatchObject({ status: 'on_track', progressPercent: 70 });

    await rerender({ current: 'on_track', manualPercent: undefined, saving: false, onPost });
    expect(screen.queryByTestId('checkin-percent')).not.toBeInTheDocument();
    await fireEvent.click(screen.getByTestId('checkin-submit'));
    await waitFor(() => {
      expect(onPost).toHaveBeenCalledTimes(2);
    });
    expect(onPost.mock.calls[1]?.[0]).not.toHaveProperty('progressPercent');
  });

  it('hands the composer the progress of a goal without key results', async () => {
    const view = { ...makeView(), progressPercent: 45 };
    const api = makeApi({
      list: vi.fn(async () => makeList([view])),
      get: vi.fn(async () => ({ view, childGoalIds: [], history: [] })),
    });
    const { workspace } = makeWorkspace(api);
    render(GoalsWorkspace, { props: workspaceProps(workspace) });
    expect(await screen.findByTestId('checkin-percent')).toHaveValue('45');
  });

  it('takes no check-in on a dropped goal and asks before removing a key result or a check-in', async () => {
    const view = { ...makeView({ status: 'dropped' }), keyResults: [makeKr()] };
    const removeKeyResult = vi.fn(async () => undefined);
    const removeCheckin = vi.fn(async () => undefined);
    const api = makeApi({
      list: vi.fn(async () => makeList([view])),
      get: vi.fn(async () => ({ view, childGoalIds: [], history: [] })),
      checkins: vi.fn(async () => ({
        checkins: [makeCheckin({ authorId: 'u-alice' })],
        nextCursor: null,
      })),
      removeKeyResult,
      removeCheckin,
    });
    const { workspace } = makeWorkspace(api);
    render(GoalsWorkspace, { props: workspaceProps(workspace) });
    expect(await screen.findByTestId('checkin-dropped-notice')).toBeInTheDocument();
    expect(screen.queryByTestId('checkin-composer')).not.toBeInTheDocument();

    const confirm = async () => {
      const dialog = await screen.findByTestId('confirm-dialog');
      await fireEvent.click(within(dialog).getByRole('button', { name: 'Delete' }));
    };
    await fireEvent.click(
      screen.getByRole('button', { name: 'Delete key result “Pages written”' }),
    );
    expect(removeKeyResult).not.toHaveBeenCalled();
    await confirm();
    await waitFor(() => {
      expect(removeKeyResult).toHaveBeenCalledWith('w-1', 'g-1', 'kr-1');
    });

    await fireEvent.click(await screen.findByRole('button', { name: 'Delete check-in' }));
    expect(removeCheckin).not.toHaveBeenCalled();
    await confirm();
    await waitFor(() => {
      expect(removeCheckin).toHaveBeenCalledWith('w-1', 'g-1', 'c-1');
    });
  });

  it('takes a dropped goal up again from its notice, and then takes its check-in', async () => {
    let status: Goal['status'] = 'dropped';
    const view = (): GoalView => makeView({ status });
    const patch = vi.fn(async (_ws: string, _id: string, request: PatchGoalRequest) => {
      status = request.status ?? status;
      return view();
    });
    const api = makeApi({
      list: vi.fn(async () => makeList([view()])),
      get: vi.fn(async () => ({ view: view(), childGoalIds: [], history: [] })),
      patch,
    });
    const { workspace } = makeWorkspace(api);
    render(GoalsWorkspace, { props: workspaceProps(workspace) });
    await fireEvent.click(await screen.findByTestId('goal-take-up'));
    await waitFor(() => {
      expect(patch).toHaveBeenCalledWith('w-1', 'g-1', { status: 'on_track' });
    });
    expect(await screen.findByTestId('checkin-composer')).toBeInTheDocument();
    expect(screen.queryByTestId('checkin-dropped-notice')).not.toBeInTheDocument();
  });

  it('counts a value on its way as a write, and reads with the last good query after a failed one', async () => {
    let release = (): void => undefined;
    const patchKeyResult = vi.fn(
      () =>
        new Promise<KeyResultView>((resolve) => {
          release = () => {
            resolve(makeKr());
          };
        }),
    );
    const list = vi.fn(async (_ws: string, query: ListGoalsQuery) => {
      if (query.q === 'nine words') throw new Error('q has at most 8 words');
      return makeList([makeView()]);
    });
    const { workspace } = makeWorkspace(makeApi({ patchKeyResult, list }));
    const store = new GoalsStore(workspace, 'w-1');
    await store.load({});

    const sending = store.setValue('g-1', 'kr-1', 80);
    await waitFor(() => {
      expect(patchKeyResult).toHaveBeenCalledTimes(1);
    });
    expect(store.saving).toBe(true);
    release();
    await sending;
    expect(store.saving).toBe(false);

    await store.load({ q: 'nine words' });
    expect(store.query).toEqual({});
    list.mockClear();
    await store.refresh();
    expect(list.mock.calls.map(([, query]) => query.q)).not.toContain('nine words');
  });
});
