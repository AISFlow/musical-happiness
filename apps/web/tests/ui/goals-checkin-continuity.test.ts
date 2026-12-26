/** The focus of the last check-in, shown over the next one and taken into its progress. */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { GOALS } from '$lib/api/contract-bounds.ts';
import CheckinComposer from '$lib/features/goals/CheckinComposer.svelte';
import GoalsWorkspace from '$lib/features/goals/GoalsWorkspace.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type {
  CreateGoalCheckinRequest,
  GoalCheckin,
  GoalsApi,
  GoalView,
} from '$lib/state/goal-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

afterEach(cleanup);

function checkin(nextFocusNote: string): GoalCheckin {
  return {
    id: 'c-1',
    goalId: 'g-1',
    authorId: 'u-bob',
    status: 'on_track',
    progressPercent: 40,
    progressNote: 'Halfway',
    blockersNote: '',
    nextFocusNote,
    createdAt: Date.UTC(2026, 10, 11, 12),
  };
}

function compose(previous: GoalCheckin | null) {
  const onPost = vi.fn((_request: CreateGoalCheckinRequest) => Promise.resolve(true));
  render(CheckinComposer, {
    current: 'on_track',
    manualPercent: undefined,
    previous,
    saving: false,
    onPost,
  });
  return onPost;
}

const progress = () => screen.getByTestId<HTMLTextAreaElement>('checkin-progress');
const pull = () => fireEvent.click(screen.getByTestId('checkin-pull-focus'));

describe('the last focus over a check-in', () => {
  it('is not there without a check-in before, or one that named no focus', () => {
    compose(null);
    expect(screen.queryByTestId('checkin-last-focus')).toBeNull();
    cleanup();
    compose(checkin('  \n'));
    expect(screen.queryByTestId('checkin-last-focus')).toBeNull();
  });

  it('fills an empty progress, ready to be written on, and is posted with it', async () => {
    const onPost = compose(checkin('Ship the drawers\nTest on a phone'));
    expect(screen.getByTestId('checkin-last-focus')).toHaveTextContent('Ship the drawers');
    await pull();
    expect(progress()).toHaveValue('Ship the drawers\nTest on a phone');
    await waitFor(() => {
      expect(progress()).toHaveFocus();
    });
    expect(progress().selectionStart).toBe(progress().value.length);
    await fireEvent.click(screen.getByTestId('checkin-submit'));
    await waitFor(() => {
      expect(onPost).toHaveBeenCalledOnce();
    });
    expect(onPost.mock.calls[0]?.[0].progressNote).toBe('Ship the drawers\nTest on a phone');
  });

  it('goes after what is written, once until it is taken out again', async () => {
    compose(checkin('Ship'));
    await fireEvent.input(progress(), { target: { value: 'Began on Monday\n' } });
    await pull();
    expect(progress()).toHaveValue('Began on Monday\nShip');
    expect(screen.getByTestId('checkin-pull-focus')).toBeDisabled();
    await fireEvent.input(progress(), { target: { value: 'Began on Monday' } });
    expect(screen.getByTestId('checkin-pull-focus')).toBeEnabled();
  });

  it('is taken whole or not at all: it says how much room it wants', async () => {
    compose(checkin('Ship 🚢'));
    const button = screen.getByTestId('checkin-pull-focus');
    // The last focus and the end of a line are seven characters, a ship among them.
    const written = '🚢'.repeat(GOALS.checkinNoteMaxChars - 6);
    await fireEvent.input(progress(), { target: { value: written } });
    expect(button).toBeDisabled();
    expect(screen.getByTestId('checkin-focus-over')).toHaveTextContent(
      m.goals_checkin_focus_over({ count: 1 }),
    );
    expect(button).toHaveAccessibleDescription(m.goals_checkin_focus_over({ count: 1 }));
    await pull();
    expect(progress().value).toBe(written);

    const shorter = '🚢'.repeat(GOALS.checkinNoteMaxChars - 7);
    await fireEvent.input(progress(), { target: { value: shorter } });
    expect(screen.queryByTestId('checkin-focus-over')).toBeNull();
    await pull();
    expect(progress().value).toBe(`${shorter}\nShip 🚢`);
    expect(screen.queryByTestId('checkin-focus-over')).toBeNull();
  });
});

describe('the page of a goal', () => {
  const view: GoalView = {
    goal: {
      id: 'g-1',
      workspaceId: 'w-1',
      parentGoalId: null,
      ownerUserId: 'u-bob',
      createdBy: 'u-bob',
      title: 'Grow the product',
      description: '',
      periodLabel: '2026',
      startDate: null,
      dueDate: null,
      status: 'on_track',
      sortOrder: 0,
      archivedAt: null,
      createdAt: 1,
      updatedAt: 1,
    },
    progressPercent: 40,
    keyResults: [],
    latestCheckin: checkin('Ship the drawers'),
    needsCheckin: true,
  };

  function showGoal() {
    const api = {
      list: () => Promise.resolve({ goals: [view], periods: [], activeCount: 1, activeLimit: 200 }),
      get: () => Promise.resolve({ view, childGoalIds: [], history: [] }),
      checkins: () => Promise.resolve({ checkins: [], nextCursor: null }),
    } as unknown as GoalsApi;
    const workspace = {
      me: { id: 'u-bob', username: 'bob', displayName: 'Bob' },
      info: { id: 'w-1', name: 'Product', role: 'member' },
      containers: [],
      backend: { goals: () => Promise.resolve(api) },
      learnUsers: () => Promise.resolve(),
      report: vi.fn(),
      userName: () => 'Bob',
    } as unknown as Workspace;
    render(GoalsWorkspace, {
      workspace,
      workspaceId: 'w-1',
      goalId: 'g-1',
      goalHref: () => '/w/w-1/goals/g-1',
      containerHref: () => '/w/w-1/b/1',
      onGoal: vi.fn(),
      onOpenContainer: vi.fn(),
    });
  }

  it('hands the composer the last check-in of the goal', async () => {
    showGoal();
    expect(await screen.findByTestId('checkin-last-focus')).toHaveTextContent('Ship the drawers');
  });
});
