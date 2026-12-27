/**
 * The tools of the hub of today where the hub has them: there on a day with
 * nothing due, open for as long as they have something to say, and of one mind
 * with the lists around them.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { Router } from '../../../src/app/router.svelte.ts';
import TodayHubPage from '../../../src/app/TodayHubPage.svelte';
import { focusSession } from '$lib/features/today/focus-session.svelte.ts';
import FocusHost from '$lib/features/today/FocusHost.svelte';

import { settle } from '../../state/support.ts';
import { makeToday, MINUTE, NOON_IN_SEOUL, stopClock, type TodayMade } from './support.ts';

beforeEach(() => {
  localStorage.clear();
  stopClock();
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.useRealTimers();
  history.replaceState(null, '', '/');
});

const showHub = ({ workspace }: TodayMade) =>
  render(TodayHubPage, { workspace, router: new Router('') });

function sessionOf({ workspace }: TodayMade) {
  const session = focusSession(workspace);
  if (!session) throw new Error('nobody is signed in');
  return session;
}

/** The page looks at the clock again, `minutes` past noon. */
function lookAt(minutes: number): void {
  vi.setSystemTime(NOON_IN_SEOUL + minutes * MINUTE);
  document.dispatchEvent(new Event('visibilitychange'));
}

describe('a day with nothing due and no diary', () => {
  it('has the timer that is running, to pause, and the review, to open', async () => {
    const made = await makeToday();
    const session = sessionOf(made);
    await session.start();
    showHub(made);
    await screen.findByTestId('today-hub-start-diary');
    await fireEvent.click(await screen.findByTestId('focus-go'));
    expect(session.state.status).toBe('paused');
    await fireEvent.click(screen.getByTestId('today-tool-review'));
    await screen.findByTestId('review-preview');
  });

  it('keeps an open review as the last thing due is done', async () => {
    const made = await makeToday();
    const card = await made.addCard('Last', '2026-12-27');
    showHub(made);
    await screen.findByTestId('today-hub-cards');
    await fireEvent.click(screen.getByTestId('today-tool-review'));
    await screen.findByTestId('review-preview');
    await made.backend.patchCard(made.boardId, card.id, {
      updatedProperties: { status: 'done' },
    });
    await fireEvent.click(screen.getByTestId('today-hub-refresh'));
    await screen.findByTestId('today-hub-start-diary');
    expect(screen.getByTestId('review-preview')).toBeInTheDocument();
  });

  it('has the timer though today could not be read', async () => {
    const made = await makeToday();
    vi.spyOn(made.backend, 'accountToday').mockRejectedValue(new Error('offline'));
    await sessionOf(made).start();
    showHub(made);
    expect(await screen.findByTestId('focus-timer')).toHaveAttribute('data-status', 'running');
  });
});

describe('a focus that is over', () => {
  it('is said by the timer it opened, which stays, and by nothing once the hub is left', async () => {
    const made = await makeToday();
    const session = sessionOf(made);
    render(FocusHost, { session });
    await session.start();
    const hub = showHub(made);
    await screen.findByTestId('focus-timer');
    lookAt(25);
    await settle();
    expect(screen.getByTestId('focus-news')).toHaveTextContent('Focus finished.');
    expect(screen.queryByTestId('focus-toast')).toBeNull();
    hub.unmount();
    await settle();
    expect(session.state.ended).not.toBeNull();
    expect(screen.queryByTestId('focus-toast')).toBeNull();
  });

  it('is no news any more once another tab has moved on, or the break was skipped', async () => {
    const made = await makeToday();
    const session = sessionOf(made);
    render(FocusHost, { session });
    await session.start();
    lookAt(25);
    await screen.findByTestId('focus-toast');
    const key = `fvoci:focus:${made.workspace.me?.id ?? ''}`;
    localStorage.setItem(key, JSON.stringify({ ...session.state, phase: 'focus', ended: null }));
    window.dispatchEvent(new StorageEvent('storage', { key }));
    await waitFor(() => {
      expect(screen.queryByTestId('focus-toast')).toBeNull();
    });

    await session.start();
    lookAt(50);
    await screen.findByTestId('focus-toast');
    session.skip();
    await waitFor(() => {
      expect(screen.queryByTestId('focus-toast')).toBeNull();
    });
  });
});

describe('a routine ticked on the hub', () => {
  it('leaves what can be planned once it is logged, and comes back when it is not', async () => {
    const made = await makeToday();
    await made.addCard('Paper', '2026-12-27');
    const routines = await made.backend.routines();
    await routines.create(made.workspaceId, { title: 'Stretch', kind: 'check' });
    showHub(made);
    await fireEvent.click(await screen.findByTestId('today-tool-plan'));
    const waiting = within(await screen.findByTestId('plan-waiting'));
    await waiting.findByText('Stretch');

    // The log is a while on its way: the plan is right once it is there.
    const putting = routines.putLog.bind(routines);
    let arrive: () => void = () => undefined;
    const held = new Promise<void>((resolve) => {
      arrive = resolve;
    });
    vi.spyOn(routines, 'putLog').mockImplementation(async (...asked) => {
      await held;
      return putting(...asked);
    });
    const button = await screen.findByTestId('today-routine');
    await fireEvent.click(button);
    await new Promise((resolve) => setTimeout(resolve, 600));
    expect(waiting.getByText('Stretch')).toBeInTheDocument();
    arrive();
    await waitFor(
      () => {
        expect(waiting.queryByText('Stretch')).toBeNull();
      },
      { timeout: 3000 },
    );

    await fireEvent.click(button);
    await waitFor(
      () => {
        expect(waiting.getByText('Stretch')).toBeInTheDocument();
      },
      { timeout: 3000 },
    );
  });
});
