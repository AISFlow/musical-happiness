import { cleanup, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it } from 'vitest';

import Problems from '../../../src/app/Problems.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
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

  it('tells an import refused for want of room as one to try again later, never why', async () => {
    const { workspace } = setup();
    await workspace.load();
    render(Problems, { workspace });
    const full = new BackendError(429, {
      reason: 'server_imports_busy',
      title: 'The server is busy importing',
      detail: 'the server runs as many imports as it may; try again later',
    });
    workspace.report('import', full);
    await tick();
    const told = screen.getByTestId('problems');
    expect(told).toHaveTextContent(m.import_problem_server_busy());
    expect(told).not.toHaveTextContent(m.app_problem_upload_busy());
    expect(told.textContent).not.toMatch(/server/i);
  });

  it('speaks of the reader’s own uploads on an import only when those are what it waits on', async () => {
    const { workspace } = setup();
    await workspace.load();
    render(Problems, { workspace });
    workspace.report('import', new BackendError(429, { reason: 'uploads_busy' }));
    await tick();
    const told = screen.getByTestId('problems');
    expect(told).toHaveTextContent(m.problem_not_now());
    expect(told).not.toHaveTextContent(m.app_problem_upload_busy());
    workspace.report('import', new BackendError(429, { reason: 'too_many_uploads' }));
    await tick();
    expect(screen.getByTestId('problems')).toHaveTextContent(m.app_problem_upload_busy());
  });
});
