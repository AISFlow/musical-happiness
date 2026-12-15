/**
 * The webhooks of an organization on its screen (OrgWebhooks.svelte): while the
 * list is read again after a change nothing acts on the rows before it, and
 * while a new secret is shown and not yet stored nothing makes another in its
 * place, neither a new endpoint nor a new secret. A workspace in the trash names
 * its endpoints and takes no new one. The focus goes to a new
 * secret, and back to what opened a form that closes; one failure is singular.
 * An endpoint of one workspace is offered no member event, and an address the
 * server refuses says why.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import OrgWebhooks from '$lib/features/organization/webhooks/OrgWebhooks.svelte';
import WebhookForm from '$lib/features/organization/webhooks/WebhookForm.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { BackendError } from '$lib/state/backend.ts';
import type {
  IssuedWebhookEndpoint,
  OrgWebhooks as Api,
  WebhookEndpoint,
  WebhookEndpointPatch,
} from '$lib/state/org-webhooks.ts';

afterEach(cleanup);

function endpoint(
  id: string,
  enabled = true,
  failures = 0,
  payloadFormat: WebhookEndpoint['payloadFormat'] = 'fvoci',
): WebhookEndpoint {
  return {
    id,
    workspaceId: null,
    url: `https://hooks.example.com/${id}`,
    description: '',
    events: ['card.created'],
    payloadFormat,
    enabled,
    disabledReason: enabled ? null : failures > 0 ? 'failing' : 'manual',
    failures,
    createdAt: 0,
    updatedAt: 0,
    secretRotatedAt: 0,
  };
}

function issued(id: string, secret: string): Promise<IssuedWebhookEndpoint> {
  return Promise.resolve({ endpoint: endpoint(id), secret });
}

/** An API of the two endpoints `a` and `b`, with what a test asks in place of its own. */
function api(own: Partial<Api>): Api {
  return {
    list: () => Promise.resolve([endpoint('a'), endpoint('b')]),
    create: () => issued('c', 'whsec_of_c'),
    change: (_orgId, endpointId, patch) =>
      Promise.resolve(endpoint(endpointId, patch.enabled ?? true)),
    remove: () => Promise.resolve(),
    rotateSecret: (_orgId, endpointId) => issued(endpointId, `whsec_new_of_${endpointId}`),
    test: () => Promise.resolve(),
    deliveries: () => Promise.resolve([]),
    redeliver: () => Promise.resolve(),
    ...own,
  };
}

function mount(
  own: Partial<Api>,
  workspaces: { id: string; name: string; inTrash?: boolean }[] = [],
): void {
  render(OrgWebhooks, { props: { api: api(own), orgId: 'org', workspaces } });
}

/** The two elements of `found`, which has two. */
function two<T>(found: T[]): [T, T] {
  const [first, second] = found;
  if (first === undefined || second === undefined) throw new Error(`two of ${found.length}`);
  return [first, second];
}

/** Lets every answer given so far, and what it renders, go through. */
function settled(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

describe('the webhooks of the organization', () => {
  it('holds the rows while the list is read again after a change, so an edit starts from what was saved', async () => {
    let calls = 0;
    let answer: ((endpoints: WebhookEndpoint[]) => void) | undefined;
    const saved = { ...endpoint('a'), url: 'https://new.example.com/a' };
    const list = vi.fn((): Promise<WebhookEndpoint[]> => {
      calls += 1;
      if (calls === 1) return Promise.resolve([endpoint('a')]);
      return new Promise((resolve) => {
        answer = resolve;
      });
    });
    const change = vi.fn((_orgId: string, _endpointId: string, patch: WebhookEndpointPatch) =>
      Promise.resolve({ ...saved, ...patch }),
    );
    mount({ list, change });
    await fireEvent.click(await screen.findByTestId('org-webhook-edit'));
    await fireEvent.input(screen.getByTestId('org-webhook-url'), {
      target: { value: 'https://new.example.com/a' },
    });
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    await waitFor(() => {
      expect(calls).toBe(2);
    });
    // While the list is read again the row shown is the one before the change.
    expect(screen.getByTestId('org-webhook-edit')).toBeDisabled();
    answer?.([saved]);
    await waitFor(() => {
      expect(screen.getByTestId('org-webhook-edit')).toBeEnabled();
    });
    await fireEvent.click(screen.getByTestId('org-webhook-edit'));
    expect(screen.getByTestId('org-webhook-url')).toHaveValue('https://new.example.com/a');
    await fireEvent.input(screen.getByTestId('org-webhook-description'), {
      target: { value: 'Second tweak' },
    });
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    await waitFor(() => {
      expect(change).toHaveBeenLastCalledWith(
        'org',
        'a',
        expect.objectContaining({ url: 'https://new.example.com/a', description: 'Second tweak' }),
      );
    });
  });

  it('starts no other change while the list is read again after one, and shows what it read', async () => {
    let calls = 0;
    let answer: ((endpoints: WebhookEndpoint[]) => void) | undefined;
    const list = vi.fn((): Promise<WebhookEndpoint[]> => {
      calls += 1;
      if (calls === 1) return Promise.resolve([endpoint('a'), endpoint('b')]);
      return new Promise((resolve) => {
        answer = resolve;
      });
    });
    const change = vi.fn((_orgId: string, endpointId: string, patch: WebhookEndpointPatch) =>
      Promise.resolve(endpoint(endpointId, patch.enabled ?? true)),
    );
    mount({ list, change });
    const [ofA, ofB] = two(await screen.findAllByTestId('org-webhook-toggle'));
    await fireEvent.click(ofA);
    await waitFor(() => {
      expect(calls).toBe(2);
    });
    expect(ofB).toBeDisabled();
    await fireEvent.click(ofB);
    expect(change).toHaveBeenCalledTimes(1);
    answer?.([endpoint('a', false), endpoint('b')]);
    await waitFor(() => {
      expect(ofB).toBeEnabled();
    });
    const shown = screen.getAllByTestId('org-webhook').map((row) => row.dataset.enabled);
    expect(shown).toEqual(['false', 'true']);
  });

  it('names the workspace of an endpoint in the trash, and offers it to no new endpoint', async () => {
    const ofDesign = { ...endpoint('a'), workspaceId: 'w1' };
    mount({ list: () => Promise.resolve([ofDesign]) }, [
      { id: 'w1', name: 'Design', inTrash: true },
      { id: 'w2', name: 'Sales' },
    ]);
    const row = await screen.findByTestId('org-webhook');
    expect(row).toHaveTextContent('Design');
    await fireEvent.click(screen.getByTestId('org-webhook-add'));
    const choices = within(screen.getByTestId('org-webhook-scope'))
      .getAllByRole('option')
      .map((option) => option.textContent);
    expect(choices).not.toContain('Design');
    expect(choices).toContain('Sales');
  });

  it('registers for the organization once the workspace chosen is moved to the trash', async () => {
    const onsubmit = vi.fn();
    const { rerender } = render(WebhookForm, {
      props: {
        workspaces: [{ id: 'w1', name: 'Design' }],
        busy: false,
        onsubmit,
        oncancel: vi.fn(),
      },
    });
    await fireEvent.change(screen.getByTestId('org-webhook-scope'), { target: { value: 'w1' } });
    expect(screen.queryByTestId('org-webhook-event-member.joined')).toBeNull();
    await rerender({ workspaces: [] });
    expect(screen.getByTestId('org-webhook-event-member.joined')).toBeInTheDocument();
    await fireEvent.input(screen.getByTestId('org-webhook-url'), {
      target: { value: 'https://hooks.example.com/x' },
    });
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    expect(onsubmit).toHaveBeenCalledTimes(1);
    expect(onsubmit.mock.calls[0]?.[0]).not.toHaveProperty('workspaceId');
  });

  it('makes no other secret while one is shown and not yet stored', async () => {
    const rotateSecret = vi.fn((_orgId: string, endpointId: string) =>
      issued(endpointId, `whsec_new_of_${endpointId}`),
    );
    const create = vi.fn(() => issued('c', 'whsec_of_c'));
    mount({ rotateSecret, create });
    await fireEvent.click(await screen.findByTestId('org-webhook-add'));
    await fireEvent.input(screen.getByTestId('org-webhook-url'), {
      target: { value: 'https://hooks.example.com/c' },
    });
    const [ofA, ofB] = two(screen.getAllByTestId('org-webhook-rotate'));
    await fireEvent.click(ofA);
    const asked = await screen.findByTestId('confirm-dialog');
    await fireEvent.click(within(asked).getByRole('button', { name: 'New secret' }));
    const secret = await screen.findByTestId('org-webhook-secret-value');
    expect(secret).toHaveValue('whsec_new_of_a');
    expect(screen.getByTestId('org-webhooks-secret-pending')).toHaveTextContent(/I stored it/);
    await waitFor(() => {
      expect(screen.queryByTestId('confirm-dialog')).toBeNull();
    });

    // Neither the other endpoint's new secret nor the endpoint being added is made.
    expect(ofB).toBeDisabled();
    const submit = screen.getByTestId('org-webhook-submit');
    expect(submit).toBeDisabled();
    await fireEvent.click(ofB);
    const form = submit.closest('form');
    if (!form) throw new Error('the form of the new endpoint');
    await fireEvent.submit(form);
    await settled();
    expect(screen.queryByTestId('confirm-dialog')).toBeNull();
    expect(rotateSecret).toHaveBeenCalledTimes(1);
    expect(create).not.toHaveBeenCalled();
    expect(screen.getByTestId('org-webhook-secret-value')).toHaveValue('whsec_new_of_a');

    // Once it is said to be stored, the next secret may be made.
    await fireEvent.click(screen.getByRole('button', { name: 'I stored it' }));
    expect(screen.queryByTestId('org-webhooks-secret-pending')).toBeNull();
    expect(ofB).toBeEnabled();
    expect(screen.getByTestId('org-webhook-submit')).toBeEnabled();
  });

  it('puts the focus on a new secret, and back on what opened a form that closes', async () => {
    const change = vi.fn((_orgId: string, endpointId: string) =>
      Promise.resolve(endpoint(endpointId)),
    );
    mount({ change });
    const add = await screen.findByTestId('org-webhook-add');
    await fireEvent.click(add);
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => {
      expect(screen.getByTestId('org-webhook-add')).toHaveFocus();
    });

    const [editA] = two(screen.getAllByTestId('org-webhook-edit'));
    await fireEvent.click(editA);
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => {
      expect(two(screen.getAllByTestId('org-webhook-edit'))[0]).toHaveFocus();
    });
    await fireEvent.click(two(screen.getAllByTestId('org-webhook-edit'))[1]);
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    await waitFor(() => {
      expect(change).toHaveBeenCalledTimes(1);
      expect(two(screen.getAllByTestId('org-webhook-edit'))[1]).toHaveFocus();
    });

    await fireEvent.click(screen.getByTestId('org-webhook-add'));
    await fireEvent.input(screen.getByTestId('org-webhook-url'), {
      target: { value: 'https://hooks.example.com/c' },
    });
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    const secret = await screen.findByTestId('org-webhook-secret-value');
    await waitFor(() => {
      expect(secret).toHaveFocus();
    });
    expect(secret).toHaveAccessibleDescription(/Shown only this once/);
  });

  it('puts the focus on a rotated secret once the question closes', async () => {
    mount({});
    const [ofA] = two(await screen.findAllByTestId('org-webhook-rotate'));
    await fireEvent.click(ofA);
    const asked = await screen.findByTestId('confirm-dialog');
    // The question has taken the focus, as it has by the time anybody answers it.
    await waitFor(() => {
      expect(asked.contains(document.activeElement)).toBe(true);
    });
    await fireEvent.click(within(asked).getByRole('button', { name: 'New secret' }));
    const secret = await screen.findByTestId('org-webhook-secret-value');
    await waitFor(() => {
      expect(screen.queryByTestId('confirm-dialog')).toBeNull();
    });
    await settled();
    expect(secret).toHaveFocus();
  });

  it('says one failure in a row in the singular', async () => {
    mount({
      list: () => Promise.resolve([endpoint('a', true, 1), endpoint('b', false, 1)]),
    });
    const [ofA, ofB] = two(await screen.findAllByTestId('org-webhook-state'));
    expect(ofA).toHaveTextContent(/^On · 1 failure$/);
    expect(ofB).toHaveTextContent(/^Turned off after 1 failure$/);
  });

  it('offers an endpoint of one workspace no member event, and says why an address is refused', async () => {
    const create = vi.fn<Api['create']>(() =>
      Promise.reject(new BackendError(400, { detail: 'refused', reason: 'webhook_url_refused' })),
    );
    mount({ create }, [{ id: 'w1', name: 'Design' }]);
    await fireEvent.click(await screen.findByTestId('org-webhook-add'));
    expect(screen.getByTestId('org-webhook-event-member.joined')).toBeInTheDocument();
    await fireEvent.change(screen.getByTestId('org-webhook-scope'), { target: { value: 'w1' } });
    expect(screen.queryByTestId('org-webhook-event-member.joined')).toBeNull();
    await fireEvent.input(screen.getByTestId('org-webhook-url'), {
      target: { value: 'https://10.0.0.1/in' },
    });
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    expect(create).toHaveBeenCalledExactlyOnceWith('org', {
      url: 'https://10.0.0.1/in',
      description: '',
      events: ['card.created'],
      payloadFormat: 'fvoci',
      workspaceId: 'w1',
    });
    await waitFor(() => {
      expect(screen.getByTestId('org-webhooks-problem')).toHaveTextContent(
        /^That address is not taken/,
      );
    });
  });

  it('selects Slack or Discord payload formats when creating and editing an endpoint', async () => {
    const create = vi.fn<Api['create']>(() =>
      Promise.resolve({ endpoint: endpoint('s1', true, 0, 'slack'), secret: 'whsec_slack' }),
    );
    const change = vi.fn<Api['change']>((_orgId, endpointId, patch) =>
      Promise.resolve(endpoint(endpointId, true, 0, patch.payloadFormat ?? 'slack')),
    );
    mount({
      list: () => Promise.resolve([endpoint('s1', true, 0, 'slack')]),
      create,
      change,
    });
    expect(await screen.findByTestId('org-webhook-format-label')).toHaveTextContent(
      'Slack (Block Kit)',
    );
    await fireEvent.click(screen.getByTestId('org-webhook-edit'));
    const formatSelect = screen.getByTestId('org-webhook-format');
    expect(formatSelect).toHaveValue('slack');
    await fireEvent.change(formatSelect, { target: { value: 'discord' } });
    expect(screen.getByTestId('org-webhook-format-hint')).toHaveTextContent('Discord Embed');
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    await waitFor(() => {
      expect(change).toHaveBeenCalledWith(
        'org',
        's1',
        expect.objectContaining({ payloadFormat: 'discord' }),
      );
    });

    await fireEvent.click(screen.getByTestId('org-webhook-add'));
    await fireEvent.input(screen.getByTestId('org-webhook-url'), {
      target: { value: 'https://hooks.slack.com/services/T/B/X' },
    });
    await fireEvent.change(screen.getByTestId('org-webhook-format'), {
      target: { value: 'slack' },
    });
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    expect(create).toHaveBeenCalledWith(
      'org',
      expect.objectContaining({
        url: 'https://hooks.slack.com/services/T/B/X',
        payloadFormat: 'slack',
      }),
    );
  });

  it('runs step-up guard around webhook create, patch, toggle, rotate, and delete', async () => {
    const guardCalled = vi.fn();
    const guard = <T>(action: () => Promise<T>): Promise<T> => {
      guardCalled();
      return action();
    };
    render(OrgWebhooks, { props: { api: api({}), orgId: 'org', workspaces: [], guard } });
    await screen.findAllByTestId('org-webhook-edit');

    // Create
    await fireEvent.click(screen.getByTestId('org-webhook-add'));
    await fireEvent.input(screen.getByTestId('org-webhook-url'), {
      target: { value: 'https://hooks.example.com/new' },
    });
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    await screen.findByTestId('org-webhook-secret-value');
    await fireEvent.click(
      within(screen.getByTestId('org-webhook-secret')).getByRole('button', {
        name: m.org_webhooks_secret_done(),
      }),
    );
    expect(guardCalled).toHaveBeenCalledTimes(1);

    // Edit patch
    const [editA] = two(screen.getAllByTestId('org-webhook-edit'));
    await fireEvent.click(editA);
    await fireEvent.click(screen.getByTestId('org-webhook-submit'));
    await waitFor(() => {
      expect(guardCalled).toHaveBeenCalledTimes(2);
      expect(two(screen.getAllByTestId('org-webhook-toggle'))[0]).toBeEnabled();
    });

    // Enable/disable toggle
    const [toggleA] = two(screen.getAllByTestId('org-webhook-toggle'));
    await fireEvent.click(toggleA);
    await waitFor(() => {
      expect(guardCalled).toHaveBeenCalledTimes(3);
      expect(two(screen.getAllByTestId('org-webhook-rotate'))[0]).toBeEnabled();
    });

    // Secret rotation
    const [rotateA] = two(screen.getAllByTestId('org-webhook-rotate'));
    await fireEvent.click(rotateA);
    const rotateDialog = await screen.findByTestId('confirm-dialog');
    await fireEvent.click(within(rotateDialog).getByRole('button', { name: 'New secret' }));
    await screen.findByTestId('org-webhook-secret-value');
    await fireEvent.click(
      within(screen.getByTestId('org-webhook-secret')).getByRole('button', {
        name: m.org_webhooks_secret_done(),
      }),
    );
    await waitFor(() => {
      expect(guardCalled).toHaveBeenCalledTimes(4);
      expect(screen.getAllByRole('button', { name: m.org_webhooks_delete() })[0]).toBeEnabled();
    });

    // Delete
    const [removeA] = two(screen.getAllByRole('button', { name: m.org_webhooks_delete() }));
    await fireEvent.click(removeA);
    const deleteDialog = await screen.findByTestId('confirm-dialog');
    await fireEvent.click(
      within(deleteDialog).getByRole('button', { name: m.org_webhooks_delete() }),
    );
    await waitFor(() => {
      expect(guardCalled).toHaveBeenCalledTimes(5);
    });
  });
});
