<!--
  The address, description and events of a webhook endpoint, to register one or
  to change it. What it is an endpoint of (the organization, or one of its
  workspaces) is chosen when it is registered and stays: an endpoint of one
  workspace hears of no member, whose events are the organization's.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { WEBHOOKS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    isOfAWorkspace,
    WEBHOOK_EVENT_TYPES,
    WEBHOOK_PAYLOAD_FORMATS,
    type NewWebhookEndpoint,
    type WebhookEndpoint,
    type WebhookEventType,
    type WebhookPayloadFormat,
  } from '$lib/state/org-webhooks.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Checkbox } from '$lib/ui/checkbox/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import { eventLabel, formatHint, formatLabel } from './words.ts';

  interface Props {
    /** The endpoint to change; none to register a new one. */
    endpoint?: WebhookEndpoint | undefined;
    /** The organization's workspaces in use, an endpoint may be of one. */
    workspaces: readonly { id: string; name: string }[];
    busy: boolean;
    onsubmit: (value: NewWebhookEndpoint) => void;
    oncancel: () => void;
  }

  let { endpoint, workspaces, busy, onsubmit, oncancel }: Props = $props();

  const uid = $props.id();
  // The form starts from the endpoint it changes, and is the reader's from then on.
  const start = untrack(() => endpoint);
  let url = $state(start?.url ?? '');
  let description = $state(start?.description ?? '');
  let events = $state<WebhookEventType[]>(start ? [...start.events] : ['card.created']);
  let payloadFormat = $state<WebhookPayloadFormat>(start?.payloadFormat ?? 'fvoci');
  let workspaceId = $state(start?.workspaceId ?? '');

  /**
   * What the endpoint is of: the workspace chosen while it is one in use, the
   * organization once it was moved to the trash meanwhile, as the list shows it.
   * One being changed keeps its own.
   */
  const scope = $derived(
    endpoint || workspaces.some((one) => one.id === workspaceId) ? workspaceId : '',
  );
  const offered = $derived(
    WEBHOOK_EVENT_TYPES.filter((type) => scope === '' || isOfAWorkspace(type)),
  );
  const chosen = $derived(events.filter((type) => offered.includes(type)));

  function choose(type: WebhookEventType, on: boolean): void {
    events = on
      ? WEBHOOK_EVENT_TYPES.filter((one) => one === type || events.includes(one))
      : events.filter((one) => one !== type);
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    onsubmit({
      url: url.trim(),
      description: description.trim(),
      events: chosen,
      payloadFormat,
      ...(scope ? { workspaceId: scope } : {}),
    });
  }
</script>

<form class="flex flex-col gap-3 rounded-md border px-3 py-2" onsubmit={submit}>
  <div class="grid gap-1">
    <label for="{uid}-url" class="text-sm">{m.org_webhooks_url()}</label>
    <Input
      id="{uid}-url"
      type="url"
      inputmode="url"
      bind:value={url}
      required
      maxlength={WEBHOOKS.urlMaxChars}
      autocomplete="off"
      spellcheck={false}
      placeholder="https://"
      disabled={busy}
      class="text-base md:text-sm roomy:h-touch"
      data-testid="org-webhook-url"
    />
  </div>
  <div class="grid gap-1">
    <label for="{uid}-description" class="text-sm">{m.org_webhooks_description()}</label>
    <Input
      id="{uid}-description"
      bind:value={description}
      maxlength={WEBHOOKS.descriptionMaxChars}
      disabled={busy}
      class="text-base md:text-sm roomy:h-touch"
      data-testid="org-webhook-description"
    />
  </div>
  <div class="grid gap-1">
    <label for="{uid}-format" class="text-sm">{m.org_webhooks_format()}</label>
    <select
      id="{uid}-format"
      bind:value={payloadFormat}
      disabled={busy}
      class="h-9 rounded-md border bg-background px-2 text-base md:text-sm roomy:h-touch"
      data-testid="org-webhook-format"
    >
      {#each WEBHOOK_PAYLOAD_FORMATS as format (format)}
        <option value={format}>{formatLabel(format)}</option>
      {/each}
    </select>
    <p class="text-xs text-muted-foreground" data-testid="org-webhook-format-hint">
      {formatHint(payloadFormat)}
    </p>
  </div>
  {#if !endpoint}
    <div class="grid gap-1">
      <label for="{uid}-scope" class="text-sm">{m.org_webhooks_scope()}</label>
      <select
        id="{uid}-scope"
        bind:value={
          () => scope,
          (value: string) => {
            workspaceId = value;
          }
        }
        disabled={busy}
        class="h-9 rounded-md border bg-background px-2 text-base md:text-sm roomy:h-touch"
        data-testid="org-webhook-scope"
      >
        <option value="">{m.org_webhooks_scope_org()}</option>
        {#each workspaces as workspace (workspace.id)}
          <option value={workspace.id}>{workspace.name}</option>
        {/each}
      </select>
      {#if scope}
        <p class="text-xs text-muted-foreground">{m.org_webhooks_scope_workspace_hint()}</p>
      {/if}
    </div>
  {/if}
  <fieldset class="grid gap-1" disabled={busy}>
    <legend class="text-sm">{m.org_webhooks_events()}</legend>
    {#each offered as type (type)}
      <label class="flex items-center gap-2 text-sm roomy:min-h-touch">
        <Checkbox
          checked={events.includes(type)}
          onCheckedChange={(on: boolean) => {
            choose(type, on);
          }}
          data-testid="org-webhook-event-{type}"
        />
        <span class="min-w-0">{eventLabel(type)}</span>
        <code class="text-xs text-muted-foreground" translate="no">{type}</code>
      </label>
    {/each}
  </fieldset>
  <div class="flex flex-wrap gap-2">
    <Button
      type="submit"
      class="roomy:min-h-touch"
      disabled={busy || chosen.length === 0 || url.trim() === ''}
      data-testid="org-webhook-submit"
    >
      {endpoint ? m.org_webhooks_save() : m.org_webhooks_create()}
    </Button>
    <Button type="button" variant="outline" class="roomy:min-h-touch" onclick={oncancel}>
      {m.org_webhooks_cancel()}
    </Button>
  </div>
</form>
