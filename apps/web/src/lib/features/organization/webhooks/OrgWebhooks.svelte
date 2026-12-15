<!--
  The webhooks of an organization, on its screen (Integrations), loaded only
  when an administrator opens them: the endpoints its events are posted to,
  as JSON signed with a secret, each with what it hears of and how it stands.
  An administrator registers, changes, tries, turns off and on, gives a new
  secret to and deletes an endpoint, and reads its log. A secret is shown the
  once it is made, until the administrator says it is stored; nothing shows
  it again, so while one is shown no other is made: neither a new endpoint
  nor a new secret, which would take its place. An endpoint that kept failing
  was turned off by the server, and says so.

  The focus goes to a new secret's field as it is shown, and back to what
  opened a form as the form closes.
-->
<script lang="ts">
  import { onMount, tick } from 'svelte';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type {
    NewWebhookEndpoint,
    OrgWebhooks,
    WebhookEndpoint,
    WebhookEndpointPatch,
  } from '$lib/state/org-webhooks.ts';
  import { Button } from '$lib/ui/button/index.js';

  import WebhookDeliveries from './WebhookDeliveries.svelte';
  import WebhookForm from './WebhookForm.svelte';
  import WebhookSecret from './WebhookSecret.svelte';
  import { eventLabel, formatLabel, refusalOf } from './words.ts';

  interface Props {
    api: OrgWebhooks;
    orgId: string;
    /**
     * The organization's workspaces: an endpoint may be of one in use, and one in
     * the trash still names those of it.
     */
    workspaces: readonly { id: string; name: string; inTrash?: boolean }[];
    /** Runs a privileged mutation through session step-up retry when required. */
    guard?: <T>(action: () => Promise<T>) => Promise<T>;
    /** Takes the focus to its heading as it opens, in place of the button that opened it. */
    focusOnMount?: boolean;
  }

  let {
    api,
    orgId,
    workspaces,
    guard = <T,>(action: () => Promise<T>) => action(),
    focusOnMount = false,
  }: Props = $props();

  const uid = $props.id();
  let endpoints = $state.raw<WebhookEndpoint[] | undefined>(undefined);
  let unread = $state(false);
  let busy = $state(false);
  let problem = $state('');
  let notice = $state('');
  /** `new`, the id of the endpoint being changed, or nothing. */
  let editing = $state<string | undefined>(undefined);
  /** The endpoint whose log is open. */
  let logOf = $state<string | undefined>(undefined);
  /** A secret just made, and whose it is: shown until it is said to be stored. */
  let secret = $state.raw<{ url: string; secret: string } | undefined>(undefined);
  /** The field of the secret shown, where the focus goes back to while it is. */
  let secretField = $state<HTMLInputElement | null>(null);
  let rotating = $state.raw<WebhookEndpoint | undefined>(undefined);
  let rotateOpen = $state(false);
  let deleting = $state.raw<WebhookEndpoint | undefined>(undefined);
  let deleteOpen = $state(false);
  let heading: HTMLElement | null = null;
  /** The button that adds an endpoint, and each endpoint's Edit: what opened a form. */
  let addButton: HTMLElement | null = null;
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- elements to focus, not drawn
  const editButtons = new Map<string, HTMLElement>();
  /** The reading of the list asked last: an answer to an earlier one is older, and dropped. */
  let reading = 0;

  const workspaceNames = $derived(new Map(workspaces.map((one) => [one.id, one.name])));
  /** The workspaces an endpoint may be registered for: none in the trash. */
  const inUse = $derived(workspaces.filter((one) => one.inTrash !== true));
  /** A secret is shown and not yet stored: nothing may make another in its place. */
  const secretShown = $derived(secret !== undefined);

  async function load(): Promise<void> {
    const turn = ++reading;
    unread = false;
    try {
      const listed = await api.list(orgId);
      if (turn === reading) endpoints = listed;
    } catch {
      if (turn !== reading) return;
      endpoints = undefined;
      unread = true;
    }
  }

  onMount(() => {
    if (focusOnMount) heading?.focus();
    void load();
  });

  /**
   * Runs a change, says why it was refused, and reads the endpoints again, busy
   * until they are read: while they are, the rows shown are those before the
   * change, and nothing acts on them (an Edit opened then would start from the
   * old row, and its save would undo the change).
   */
  async function run(work: () => Promise<void>, done = ''): Promise<boolean> {
    if (busy) return false;
    busy = true;
    problem = '';
    notice = '';
    let ok = false;
    try {
      await work();
      notice = done;
      ok = true;
    } catch (error) {
      problem = refusalOf(error);
    } finally {
      await load();
      busy = false;
    }
    return ok;
  }

  function create(value: NewWebhookEndpoint): void {
    if (secretShown) return;
    void run(async () => {
      const issued = await guard(() => api.create(orgId, value));
      secret = { url: issued.endpoint.url, secret: issued.secret };
      editing = undefined;
    });
  }

  /** Puts the focus on `target` once it is drawn, or on the heading if it cannot take it. */
  async function focusBack(target: () => HTMLElement | null | undefined): Promise<void> {
    await tick();
    const element = target();
    if (element && !element.hasAttribute('disabled')) element.focus();
    else heading?.focus();
  }

  /** Closes the form without a change, the focus back on what opened it. */
  function cancel(): void {
    const was = editing;
    editing = undefined;
    void focusBack(() => (was === 'new' ? addButton : editButtons.get(was ?? '')));
  }

  /** Registers `node` as the Edit button of `endpointId` while it is drawn. */
  function editButtonOf(endpointId: string) {
    return (node: HTMLElement) => {
      editButtons.set(endpointId, node);
      return () => {
        if (editButtons.get(endpointId) === node) editButtons.delete(endpointId);
      };
    };
  }

  async function change(endpoint: WebhookEndpoint, value: NewWebhookEndpoint): Promise<void> {
    const patch: WebhookEndpointPatch = {
      url: value.url,
      description: value.description,
      events: value.events,
      ...(value.payloadFormat === undefined ? {} : { payloadFormat: value.payloadFormat }),
    };
    const changed = await run(async () => {
      await guard(() => api.change(orgId, endpoint.id, patch));
      editing = undefined;
    });
    if (changed) await focusBack(() => editButtons.get(endpoint.id));
  }

  function rotate(endpoint: WebhookEndpoint): void {
    if (secretShown) return;
    void run(async () => {
      const issued = await guard(() => api.rotateSecret(orgId, endpoint.id));
      secret = { url: issued.endpoint.url, secret: issued.secret };
    });
  }

  function stateOf(endpoint: WebhookEndpoint): string {
    const count = endpoint.failures;
    if (endpoint.enabled) {
      if (count === 0) return m.org_webhooks_state_on();
      return count === 1 ? m.org_webhooks_failures_one() : m.org_webhooks_failures({ count });
    }
    if (endpoint.disabledReason !== 'failing') return m.org_webhooks_state_off();
    return count === 1
      ? m.org_webhooks_state_failing_one()
      : m.org_webhooks_state_failing({ count });
  }
</script>

<section class="flex flex-col gap-3" aria-labelledby="{uid}-heading" data-testid="org-webhooks">
  <h3
    id="{uid}-heading"
    tabindex="-1"
    class="text-sm font-semibold outline-none"
    {@attach (node: HTMLElement) => {
      heading = node;
      return () => {
        heading = null;
      };
    }}
  >
    {m.org_webhooks()}
  </h3>
  <p class="text-xs text-muted-foreground">{m.org_webhooks_hint()}</p>
  <p class="text-sm text-destructive empty:hidden" role="alert" data-testid="org-webhooks-problem">
    {problem}
  </p>
  <p class="text-sm text-muted-foreground empty:hidden" role="status">{notice}</p>

  {#if secret}
    <WebhookSecret
      url={secret.url}
      secret={secret.secret}
      bind:field={secretField}
      ondone={() => {
        secret = undefined;
        heading?.focus();
      }}
    />
    <p class="text-xs text-muted-foreground" data-testid="org-webhooks-secret-pending">
      {m.org_webhooks_secret_pending()}
    </p>
  {/if}

  {#if unread}
    <div class="flex items-center gap-3">
      <p class="min-w-0 flex-1 text-sm" role="alert">{m.app_problem_load()}</p>
      <Button variant="outline" class="roomy:min-h-touch" onclick={() => void load()}>
        {m.app_retry()}
      </Button>
    </div>
  {:else if endpoints === undefined}
    <p class="text-sm text-muted-foreground">{m.app_loading()}</p>
  {:else}
    {#if endpoints.length === 0}
      <p class="text-sm text-muted-foreground">{m.org_webhooks_none()}</p>
    {/if}
    <ul class="flex flex-col gap-2">
      {#each endpoints as endpoint (endpoint.id)}
        <li
          class="flex flex-col gap-2 rounded-md border px-3 py-2"
          data-testid="org-webhook"
          data-enabled={endpoint.enabled}
        >
          {#if editing === endpoint.id}
            <WebhookForm
              {endpoint}
              workspaces={inUse}
              {busy}
              onsubmit={(value: NewWebhookEndpoint) => {
                void change(endpoint, value);
              }}
              oncancel={cancel}
            />
          {:else}
            <span class="grid min-w-0">
              <span class="truncate" translate="no">{endpoint.url}</span>
              {#if endpoint.description}
                <span class="truncate text-sm">{endpoint.description}</span>
              {/if}
              <span class="text-xs text-muted-foreground">
                <span data-testid="org-webhook-format-label">
                  {formatLabel(endpoint.payloadFormat)}
                </span>
                ·
                {endpoint.workspaceId
                  ? (workspaceNames.get(endpoint.workspaceId) ?? endpoint.workspaceId)
                  : m.org_webhooks_scope_org()} ·
                {endpoint.events.map((type) => eventLabel(type)).join(', ')}
              </span>
              <span
                class={['text-xs', endpoint.enabled ? 'text-muted-foreground' : 'text-destructive']}
                data-testid="org-webhook-state"
              >
                {stateOf(endpoint)}
              </span>
            </span>
            <div class="flex flex-wrap gap-2">
              <Button
                size="sm"
                variant="outline"
                class="roomy:min-h-touch"
                disabled={busy || !endpoint.enabled}
                onclick={() =>
                  void run(() => api.test(orgId, endpoint.id), m.org_webhooks_tested())}
                data-testid="org-webhook-test"
              >
                {m.org_webhooks_test()}
              </Button>
              <Button
                size="sm"
                variant="outline"
                class="roomy:min-h-touch"
                disabled={busy}
                onclick={() =>
                  void run(async () => {
                    await guard(() =>
                      api.change(orgId, endpoint.id, { enabled: !endpoint.enabled }),
                    );
                  })}
                data-testid="org-webhook-toggle"
              >
                {endpoint.enabled ? m.org_webhooks_turn_off() : m.org_webhooks_turn_on()}
              </Button>
              <Button
                size="sm"
                variant="outline"
                class="roomy:min-h-touch"
                disabled={busy}
                onclick={() => {
                  editing = endpoint.id;
                }}
                {@attach editButtonOf(endpoint.id)}
                data-testid="org-webhook-edit"
              >
                {m.org_webhooks_edit()}
              </Button>
              <Button
                size="sm"
                variant="outline"
                class="roomy:min-h-touch"
                disabled={busy || secretShown}
                onclick={() => {
                  if (secretShown) return;
                  rotating = endpoint;
                  rotateOpen = true;
                }}
                data-testid="org-webhook-rotate"
              >
                {m.org_webhooks_rotate()}
              </Button>
              <Button
                size="sm"
                variant="outline"
                class="roomy:min-h-touch"
                aria-expanded={logOf === endpoint.id}
                onclick={() => {
                  logOf = logOf === endpoint.id ? undefined : endpoint.id;
                }}
                data-testid="org-webhook-log"
              >
                {m.org_webhooks_deliveries()}
              </Button>
              <Button
                size="sm"
                variant="outline"
                class="roomy:min-h-touch"
                disabled={busy}
                onclick={() => {
                  deleting = endpoint;
                  deleteOpen = true;
                }}
              >
                {m.org_webhooks_delete()}
              </Button>
            </div>
          {/if}
          {#if logOf === endpoint.id}
            <WebhookDeliveries
              read={(page: number) => api.deliveries(orgId, endpoint.id, page)}
              redeliver={(eventId: string) => api.redeliver(orgId, endpoint.id, eventId)}
            />
          {/if}
        </li>
      {/each}
    </ul>
    {#if editing === 'new'}
      <WebhookForm
        workspaces={inUse}
        busy={busy || secretShown}
        onsubmit={create}
        oncancel={cancel}
      />
    {:else}
      <Button
        variant="outline"
        class="self-start roomy:min-h-touch"
        disabled={busy || secretShown}
        onclick={() => {
          editing = 'new';
        }}
        {@attach (node: HTMLElement) => {
          addButton = node;
          return () => {
            if (addButton === node) addButton = null;
          };
        }}
        data-testid="org-webhook-add"
      >
        {m.org_webhooks_add()}
      </Button>
    {/if}
  {/if}
</section>

<ConfirmDialog
  bind:open={rotateOpen}
  title={m.org_webhooks_rotate_title({ url: rotating?.url ?? '' })}
  description={m.org_webhooks_rotate_info()}
  confirmLabel={m.org_webhooks_rotate()}
  destructive
  focusAfter={() => secretField ?? heading}
  onConfirm={() => {
    if (rotating) rotate(rotating);
  }}
/>

<ConfirmDialog
  bind:open={deleteOpen}
  title={m.org_webhooks_delete_title({ url: deleting?.url ?? '' })}
  description={m.org_webhooks_delete_info()}
  confirmLabel={m.org_webhooks_delete()}
  destructive
  focusAfter={() => heading}
  onConfirm={() => {
    const doomed = deleting;
    if (doomed) {
      void run(async () => {
        await guard(() => api.remove(orgId, doomed.id));
        if (logOf === doomed.id) logOf = undefined;
      });
    }
  }}
/>
