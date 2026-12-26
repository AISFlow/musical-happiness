/** The focus of the last check-in, shown over the next one and taken into its progress. */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { GOALS } from '$lib/api/contract-bounds.ts';
import CheckinComposer from '$lib/features/goals/CheckinComposer.svelte';
import type { CreateGoalCheckinRequest, GoalCheckin } from '$lib/state/goal-types.ts';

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

  it('makes a progress no longer than the server takes, and cuts no character in two', async () => {
    compose(checkin('Ship'));
    const written = '🚢'.repeat(GOALS.checkinNoteMaxChars - 2);
    await fireEvent.input(progress(), { target: { value: written } });
    await pull();
    expect(progress().value).toBe(`${written}\nS`);
  });
});
