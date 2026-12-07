/**
 * Copying a container to another workspace (`CopyToWorkspaceDialog.svelte`):
 * shows the plan-limit message on a 403 `plan_limit` refusal instead of
 * falling through to the generic copy failure.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CopyToWorkspaceDialog from '$lib/features/shell/CopyToWorkspaceDialog.svelte';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';
import { BackendError } from '$lib/state/backend.ts';

import { setup } from '../../state/support.ts';

afterEach(() => {
  cleanup();
  releaseOverlayEntries();
});

describe('CopyToWorkspaceDialog', () => {
  it('shows the organization plan-limit message when copy is refused with plan_limit', async () => {
    const { workspace } = setup();
    await workspace.load();
    const container = workspace.containers[0];
    if (!container) throw new Error('expected a seeded container');
    vi.spyOn(workspace, 'copyContainerToWorkspace').mockRejectedValueOnce(
      new BackendError(403, { reason: 'plan_limit' }),
    );
    const onCopied = vi.fn();

    render(CopyToWorkspaceDialog, {
      props: { open: true, workspace, container, onCopied },
    });

    await fireEvent.click(await screen.findByTestId('copy-to-workspace-submit'));

    const alert = await screen.findByTestId('copy-to-workspace-error');
    expect(alert).toHaveTextContent(
      "Your organization's plan stores no file this large, or no more files. Its administrators see the plan on the organization's page.",
    );
    expect(onCopied).not.toHaveBeenCalled();
  });

  it('distinguishes storage_full and generic failures from plan_limit', async () => {
    const { workspace } = setup();
    await workspace.load();
    const container = workspace.containers[0];
    if (!container) throw new Error('expected a seeded container');
    vi.spyOn(workspace, 'copyContainerToWorkspace')
      .mockRejectedValueOnce(new BackendError(507, { reason: 'storage_full' }))
      .mockRejectedValueOnce(new BackendError(500));

    render(CopyToWorkspaceDialog, {
      props: { open: true, workspace, container, onCopied: vi.fn() },
    });

    const submit = await screen.findByTestId('copy-to-workspace-submit');
    await fireEvent.click(submit);
    expect(await screen.findByTestId('copy-to-workspace-error')).not.toHaveTextContent(
      "Your organization's plan",
    );

    await fireEvent.click(submit);
    expect(await screen.findByTestId('copy-to-workspace-error')).not.toHaveTextContent(
      "Your organization's plan",
    );
  });
});
