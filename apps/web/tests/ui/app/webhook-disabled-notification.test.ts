/**
 * A notification that an organization's webhook endpoint kept failing and was
 * turned off (`webhook_disabled`) goes to the organization's screen, and the
 * focus, left on nothing by the bell that closed, goes to the page there, as it
 * does for a notification of a card.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import NotificationsHost from '../../../src/app/NotificationsHost.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import type { Notification } from '$lib/state/notification-types.ts';

import { setup } from '../../state/support.ts';

afterEach(() => {
  vi.restoreAllMocks();
  cleanup();
});

/** The notification that the endpoint of `orgId` at `url` was turned off. */
function turnedOff(orgId: string, url: string): Notification {
  return {
    id: 'turned-off',
    createdAt: 1,
    updatedAt: 1,
    readAt: 0,
    archivedAt: 0,
    subject: {
      kind: 'webhook_disabled',
      actorId: '',
      times: 1,
      people: 0,
      workspaceId: '',
      containerId: orgId,
      containerKind: 'board',
      blockId: '',
      blockKind: 'card',
      title: url,
      commentId: '',
    },
  };
}

describe('a webhook endpoint turned off', () => {
  it('takes the reader to the organization, the focus on its page', async () => {
    const made = setup();
    await made.workspace.load();
    const { notifications } = made.backend;
    if (!notifications) throw new Error('the memory backend keeps notifications');
    vi.spyOn(notifications, 'list').mockResolvedValue([
      turnedOff('org-1', 'https://hooks.example.com/a'),
    ]);
    vi.spyOn(notifications, 'unread').mockResolvedValue(1);
    vi.spyOn(notifications, 'read').mockResolvedValue();
    const page = document.createElement('main');
    page.tabIndex = -1;
    document.body.append(page);
    const router = new Router('');
    router.go({ workspaceId: made.world.workspace.id });

    render(NotificationsHost, { workspace: made.workspace, router });
    await waitFor(() => {
      expect(screen.getByTestId('unread-notifications')).toHaveTextContent('1');
    });
    const bell = screen.getByTestId('open-notifications');
    const rect = new DOMRect(0, 0, 32, 32);
    vi.spyOn(bell, 'getClientRects').mockReturnValue(
      Object.assign([rect], { item: (index: number) => (index === 0 ? rect : null) }),
    );
    await fireEvent.click(bell);
    // The bell's list is a chunk of its own, fetched as it opens.
    const link = await screen.findByRole('link', { name: /kept failing/ }, { timeout: 5000 });
    expect(link).toHaveAttribute('href', '/org/org-1');
    link.focus();

    await fireEvent.click(link);
    await waitFor(() => {
      expect(router.route).toMatchObject({ kind: 'org', orgId: 'org-1' });
    });
    await waitFor(() => {
      expect(document.activeElement).toBe(page);
    });
    page.remove();
  });
});
