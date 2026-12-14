import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import Problems from '../../../src/app/Problems.svelte';
import { nameOfWorkspace } from '$lib/components/workspace-name.ts';
import KeptMark from '$lib/features/card/KeptMark.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { BackendError } from '$lib/state/backend.ts';
import { KeptSaves } from '$lib/state/kept-saves.svelte.ts';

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

  it('tells what is kept once it is no longer sent again by itself, and saves it again', async () => {
    const { workspace } = setup();
    await workspace.load();
    render(Problems, { workspace });
    workspace.report('save', new BackendError(429, { reason: 'large_bodies_busy' }));
    await tick();
    // Nothing kept (a comment's composer keeps its own text): no button.
    expect(screen.queryByTestId('save-again')).toBeNull();
    cleanup();
    render(Problems, { workspace });

    const again = vi.fn(() => Promise.resolve());
    const keeper = { again, there: () => true };
    workspace.keptSaves.keep(
      'card',
      keeper,
      new BackendError(429, { reason: 'large_bodies_busy' }),
    );
    await tick();
    // Still sent again by itself: marked where it was written, not told here.
    expect(screen.queryByTestId('save-again')).toBeNull();

    workspace.keptSaves.keep('card', keeper, new BackendError(412, { reason: 'another_account' }));
    await tick();
    expect(screen.getByTestId('problems')).toHaveTextContent(
      'Not saved yet. What you wrote is still here.',
    );
    await fireEvent.click(screen.getByTestId('save-again'));
    expect(again).toHaveBeenCalledTimes(1);
    workspace.keptSaves.saved('card');
    await tick();
    expect(screen.queryByTestId('save-again')).toBeNull();
  });

  it('renders mapped reasonLine copy before generic 403/save/import fallbacks while keeping unmapped fallbacks', async () => {
    const { workspace } = setup();
    await workspace.load();
    render(Problems, { workspace });

    workspace.report('save', new BackendError(403, { reason: 'public_links_off' }));
    workspace.report('save', new BackendError(422, { reason: 'too_many_computed_properties' }));
    workspace.report('import', new BackendError(403, { reason: 'personal_space_only' }));
    await tick();

    const told = screen.getByTestId('problems');
    expect(told).toHaveTextContent(m.problem_public_links_off());
    expect(told).toHaveTextContent(m.problem_too_many_computed_properties());
    expect(told).toHaveTextContent(m.problem_personal_space_only());
    expect(told).not.toHaveTextContent(m.app_problem_forbidden());
    expect(told).not.toHaveTextContent(m.app_problem_save());

    workspace.report('save', new BackendError(403));
    workspace.report('import', new BackendError(403));
    await tick();
    expect(told).toHaveTextContent(m.app_problem_forbidden());
    expect(told).toHaveTextContent(
      m.app_problem_import_forbidden({
        workspace: nameOfWorkspace(workspace.info, m.shell_workspace_unnamed),
      }),
    );
  });
});

describe('the mark of a save kept unsaved', () => {
  it('stays, with "Save again", while the save is kept, the line dismissed or not', async () => {
    const keptSaves = new KeptSaves(() => undefined, { page: undefined });
    const again = vi.fn(() => Promise.resolve());
    const busy = new BackendError(412, { reason: 'another_account' });
    render(KeptMark, { keptSaves, keptKey: 'c1' });
    expect(screen.queryByTestId('kept-mark')).toBeNull();

    keptSaves.keep('c1', { again, there: () => true }, busy);
    keptSaves.dismiss();
    await tick();
    const mark = screen.getByTestId('kept-mark');
    expect(mark).toHaveTextContent('Not saved yet');
    await fireEvent.click(screen.getByRole('button', { name: 'Save again' }));
    expect(again).toHaveBeenCalledTimes(1);

    keptSaves.saved('c1');
    await tick();
    expect(screen.queryByTestId('kept-mark')).toBeNull();
  });
});
