import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import Problems from '../../../src/app/Problems.svelte';
import { BackendError } from '$lib/state/backend.ts';

import { setup } from '../../state/support.ts';

afterEach(() => {
  cleanup();
});

describe('the problems told', () => {
  it('names the room of a board for cards when one more was refused', async () => {
    const { workspace } = setup();
    await workspace.load();
    render(Problems, { workspace });
    workspace.report(
      'save',
      new BackendError(400, { reason: 'too_many_cards', limit: 10_000, detail: 'full' }),
    );
    await tick();
    expect(screen.getByTestId('problems')).toHaveTextContent(
      'A board holds at most 10000 cards, its templates aside. Nothing changed.',
    );
  });

  it('tells a refusal of the plan as the plan, on an import as anywhere', async () => {
    const { workspace } = setup();
    await workspace.load();
    render(Problems, { workspace });
    const plan = () => new BackendError(403, { reason: 'plan_limit', detail: 'over the plan' });
    workspace.report('import', plan());
    workspace.report('save', plan());
    await tick();
    const told = screen.getByTestId('problems');
    expect(told).not.toHaveTextContent('You may not import');
    expect(told).not.toHaveTextContent('not allowed');
    expect(told).toHaveTextContent(
      "Your organization's plan stores no file this large, or no more files.",
    );
  });

  for (const [status, reason, said] of [
    [429, 'large_bodies_busy', 'Not saved yet. What you wrote is still here.'],
    [408, 'request_too_slow', 'The connection was too slow to save. What you wrote is still here.'],
  ] as const) {
    it(`tells a large save the server did not read that what was written is still here (${reason})`, async () => {
      const { workspace } = setup();
      await workspace.load();
      render(Problems, { workspace });
      workspace.report('save', new BackendError(status, { reason }));
      await tick();
      const told = screen.getByTestId('problems');
      expect(told).toHaveTextContent(said);
      expect(told).not.toHaveTextContent('taken back');
      expect(told).not.toHaveTextContent('server');
    });
  }

  it('offers to save again what is kept, and sends it', async () => {
    const { workspace } = setup();
    await workspace.load();
    render(Problems, { workspace });
    workspace.report('save', new BackendError(429, { reason: 'large_bodies_busy' }));
    await tick();
    // Nothing kept (a comment's composer keeps its own text): no button.
    expect(screen.queryByTestId('save-again')).toBeNull();

    const again = vi.fn(() => Promise.resolve());
    workspace.keptSaves.keep('card', again);
    await tick();
    await fireEvent.click(screen.getByTestId('save-again'));
    expect(again).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId('problems')).not.toHaveTextContent('Not saved yet');
    workspace.keptSaves.saved('card');
  });
});
