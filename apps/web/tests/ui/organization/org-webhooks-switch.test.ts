/**
 * The webhooks on the organization screen (OrgPage.svelte) are of the screen
 * that opened them: moving to another organization, or back, shows them closed
 * and takes no focus to them.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import OrgPage from '$lib/features/organization/OrgPage.svelte';
import { OrgAdmin } from '$lib/state/org-admin.svelte.ts';
import type { OrgWebhooks, WebhookEndpoint } from '$lib/state/org-webhooks.ts';
import type { Organizations } from '$lib/state/organization.ts';

afterEach(cleanup);

function endpoint(id: string): WebhookEndpoint {
  return {
    id,
    workspaceId: null,
    url: `https://${id}.example.com/in`,
    description: '',
    events: ['card.created'],
    payloadFormat: 'fvoci',
    enabled: true,
    disabledReason: null,
    failures: 0,
    createdAt: 0,
    updatedAt: 0,
    secretRotatedAt: 0,
  };
}

/** The organization `orgId`, run by `u1`, with the one endpoint `orgId`. */
async function adminOf(orgId: string): Promise<OrgAdmin> {
  const webhooks = { list: vi.fn(() => Promise.resolve([endpoint(orgId)])) };
  const api = {
    organization: () =>
      Promise.resolve({ id: orgId, name: orgId, publicLinks: true, defaultWorkspaceId: 'w1' }),
    workspaces: () => Promise.resolve([]),
    members: () =>
      Promise.resolve({
        members: [{ userId: 'u1', username: 'ada', displayName: 'Ada', role: 'admin' }],
        nextCursor: null,
      }),
    records: () => Promise.resolve([]),
    oidcProvider: () => Promise.resolve(undefined),
    oidcDomains: () => Promise.resolve([]),
    webhooks: webhooks as unknown as OrgWebhooks,
  } as unknown as Organizations;
  const admin = new OrgAdmin(api, orgId);
  await admin.load();
  return admin;
}

describe('the webhooks of the organization screen', () => {
  it('are closed on the screen of another organization, which they take no focus to', async () => {
    const props = {
      admin: await adminOf('alpha'),
      locale: 'en-US',
      meId: 'u1',
      homeHref: '/',
      workspaceHref: (id: string) => `/w/${id}`,
      onSsoSignIn: () => Promise.resolve(),
    };
    const { rerender } = render(OrgPage, { props });
    await fireEvent.click(screen.getByTestId('org-webhooks-open'));
    expect(await screen.findByText('https://alpha.example.com/in')).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Webhooks' })).toHaveFocus();

    for (const orgId of ['bravo', 'alpha']) {
      await rerender({ ...props, admin: await adminOf(orgId) });
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(screen.queryByTestId('org-webhooks')).toBeNull();
      expect(screen.getByTestId('org-webhooks-open')).toBeInTheDocument();
      expect(document.activeElement?.closest('[data-testid="org-webhooks"]') ?? null).toBeNull();
    }
  });
});
