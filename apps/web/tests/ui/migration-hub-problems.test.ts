/**
 * What the migration hub says when a step fails, and what it leaves behind when the
 * wizard closes while a commit waits for the server's room.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import MigrationHubScreen from '$lib/features/migration-hub/MigrationHubScreen.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { BackendError } from '$lib/state/backend.ts';
import type { MigrationHubApi } from '$lib/state/migration-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { setup } from '../state/support.ts';

const BOARD = new File(
  [JSON.stringify({ name: 'Board', cards: [{ id: 'c1', name: 'Card', closed: false }] })],
  'board.json',
  { type: 'application/json' },
);

beforeEach(() => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn();
      unobserve = vi.fn();
      disconnect = vi.fn();
    },
  );
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function hub(): Promise<{ workspace: Workspace; api: MigrationHubApi; unmount: () => void }> {
  const { workspace } = setup();
  await workspace.load();
  const wsId = workspace.workspaces.find((ws) => ws.kind !== 'personal')?.id ?? '';
  await workspace.enter(wsId);
  const api = await workspace.backend.migrations?.();
  if (!api) throw new Error('the memory backend migrates');
  const { unmount } = render(MigrationHubScreen, {
    props: {
      workspace,
      workspaceId: wsId,
      containerHref: () => '/',
      onOpenContainer: vi.fn(),
    },
  });
  return { workspace, api, unmount };
}

async function choose(file: File): Promise<void> {
  await fireEvent.change(screen.getByTestId('migration-file-input'), {
    target: { files: [file] },
  });
}

async function inspected(): Promise<void> {
  await choose(BOARD);
  await waitFor(() => {
    expect(screen.getByTestId('migration-preview-step')).toBeInTheDocument();
  });
}

describe('a migration whose wizard closes while its commit waits for the server’s room', () => {
  it('gives the commit up, so nothing more is sent, and discards the upload no import took', async () => {
    const { api, unmount } = await hub();
    await inspected();
    // Waiting for room as `Http` does: until the signal gives it up.
    let signalled: AbortSignal | undefined;
    const commit = vi.spyOn(api, 'commit').mockImplementation(
      (_workspaceId, _input, signal) =>
        new Promise((_resolve, reject) => {
          signalled = signal;
          signal?.addEventListener('abort', () => {
            reject(signal.reason as Error);
          });
        }),
    );
    const discard = vi.spyOn(api, 'discardUpload');
    await fireEvent.click(screen.getByTestId('migration-commit-button'));
    await waitFor(() => {
      expect(commit).toHaveBeenCalledTimes(1);
    });
    const uploadId = commit.mock.calls[0]?.[1].uploadId;
    unmount();
    expect(signalled?.aborted).toBe(true);
    await waitFor(() => {
      expect(discard).toHaveBeenCalledWith(expect.any(String), uploadId);
    });
    expect(commit).toHaveBeenCalledTimes(1);
  });
});

describe('what the migration hub says', () => {
  it('asks for the password to be removed from a protected document', async () => {
    const { api } = await hub();
    vi.spyOn(api, 'uploadAndInspect').mockRejectedValueOnce(
      new BackendError(422, { reason: 'document_encrypted', detail: 'encrypted' }),
    );
    await choose(BOARD);
    await waitFor(() => {
      expect(screen.getByTestId('migration-error')).toHaveTextContent(m.migrate_encrypted());
    });
  });

  it('says a file was not read, not that it was partly imported, when reading it fails', async () => {
    const { api } = await hub();
    vi.spyOn(api, 'uploadAndInspect').mockRejectedValueOnce(
      new BackendError(500, { detail: 'the database said no' }),
    );
    await choose(BOARD);
    await waitFor(() => {
      expect(screen.getByTestId('migration-error')).toHaveTextContent(m.migrate_inspect_failed());
    });
    expect(screen.getByTestId('migration-error')).not.toHaveTextContent(m.app_problem_import());
  });

  it('asks for the authors again when the server cannot match one, and keeps the upload', async () => {
    const { api } = await hub();
    await inspected();
    vi.spyOn(api, 'commit').mockRejectedValueOnce(
      new BackendError(400, {
        detail: 'mapped author is not an active member of this workspace',
        errors: [{ pointer: '/authorMap', reason: 'invalid', detail: 'not a member' }],
      }),
    );
    await fireEvent.click(screen.getByTestId('migration-commit-button'));
    await waitFor(() => {
      expect(screen.getByTestId('migration-error')).toHaveTextContent(m.migrate_author_gone());
    });
    expect(screen.getByTestId('migration-preview-step')).toBeInTheDocument();
  });
});
