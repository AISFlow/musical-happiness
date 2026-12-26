/**
 * The running timer of the top bar as the pane crosses the width where it leaves its own
 * row (the sidebar folds, a tablet turns): it is there throughout, and is not read again.
 */
import { flushSync, tick } from 'svelte';
import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { pane } from '$lib/layout/room.svelte.ts';

import { Router } from '../../../src/app/router.svelte.ts';
import TopBarTools from '../../../src/app/TopBarTools.svelte';
import { setup } from '../../state/support.ts';

const root = document.documentElement;

beforeEach(() => {
  root.style.fontSize = '16px';
  root.style.setProperty('--container-expanded', '52.5rem');
});

afterEach(() => {
  cleanup();
  root.removeAttribute('style');
  pane.width = 0;
});

/** Whether the timer comes before the bell in the bar, and so in the order of Tab. */
function timerLeadsBell(): boolean {
  const pill = screen.getByTestId('active-timer-pill');
  const bell = screen.getByTestId('open-notifications');
  return Boolean(pill.compareDocumentPosition(bell) & Node.DOCUMENT_POSITION_FOLLOWING);
}

/** The tools of the bar, a timer running, in a pane where it has a row of its own. */
async function toolsWithTimer() {
  pane.width = 800;
  const { workspace, backend } = setup();
  await workspace.load();
  await backend.time.startTimeEntry({ kind: 'work' });
  const read = vi.spyOn(backend.time, 'getActiveTimeEntry');
  render(TopBarTools, {
    props: {
      workspace,
      router: new Router(''),
      openWorkspaces: [],
      onOpenLinked: () => undefined,
      onSso: () => Promise.resolve(),
    },
  });
  await screen.findByTestId('active-timer-pill');
  await screen.findByTestId('open-notifications');
  return { read };
}

it('keeps a running timer as the pane crosses the width where it moves into the bar', async () => {
  const { read } = await toolsWithTimer();
  expect(timerLeadsBell()).toBe(false);
  const reads = read.mock.calls.length;

  for (const [width, leads] of [
    [840, true],
    [839, false],
    [1000, true],
  ] as const) {
    flushSync(() => {
      pane.width = width;
    });
    expect(screen.getAllByTestId('active-timer-pill'), `${width}`).toHaveLength(1);
    expect(timerLeadsBell(), `${width}`).toBe(leads);
  }
  expect(read).toHaveBeenCalledTimes(reads);
});

it.each(['active-timer-link', 'active-timer-stop'])(
  'leaves the focus on %s as the timer moves, either way',
  async (control) => {
    await toolsWithTimer();
    screen.getByTestId(control).focus();
    for (const width of [840, 839]) {
      const before = screen.getByTestId(control);
      flushSync(() => {
        pane.width = width;
      });
      await tick();
      expect(screen.getByTestId(control), `${width}: drawn anew`).not.toBe(before);
      expect(screen.getByTestId(control), `${width}`).toHaveFocus();
    }
  },
);

it('takes the focus from nothing else as the timer moves', async () => {
  await toolsWithTimer();
  const bell = screen.getByTestId('open-notifications');
  bell.focus();
  flushSync(() => {
    pane.width = 840;
  });
  await tick();
  expect(bell).toHaveFocus();
});
