<!--
  The log of one webhook endpoint, a page at a time, the newest first: each
  event with how its delivery stands, how often it was tried, and how the
  latest try went (the status the endpoint answered, how long it took, why it
  failed). Any delivery may be asked for again: it is posted under the same
  event, which a receiver that took it already knows.

  A page read late, after the reader turned to another, is not shown. A page
  past the first that holds nothing says the log ends there; "Older" is off on
  a page that is not full.
-->
<script lang="ts">
  import { onMount } from 'svelte';

  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { DELIVERIES_PER_PAGE, type WebhookDelivery } from '$lib/state/org-webhooks.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { errorLabel, eventLabel, refusalOf, stateLabel } from './words.ts';

  interface Props {
    read: (page: number) => Promise<WebhookDelivery[]>;
    redeliver: (eventId: string) => Promise<void>;
  }

  let { read, redeliver }: Props = $props();

  let page = $state(0);
  let deliveries = $state.raw<WebhookDelivery[] | undefined>(undefined);
  let unread = $state(false);
  let busy = $state(false);
  let problem = $state('');
  let notice = $state('');
  /** Which read is the latest: an answer to an earlier one is dropped. */
  let asked = 0;
  /** The page whose reading failed last: what Try again reads. */
  let failed = 0;

  const times = $derived(
    new Intl.DateTimeFormat(getLocale(), { dateStyle: 'short', timeStyle: 'medium' }),
  );

  async function load(at: number): Promise<void> {
    const mine = ++asked;
    unread = false;
    try {
      const got = await read(at);
      if (mine !== asked) return;
      page = at;
      deliveries = got;
    } catch {
      if (mine !== asked) return;
      failed = at;
      unread = true;
    }
  }

  onMount(() => {
    void load(0);
  });

  async function again(delivery: WebhookDelivery): Promise<void> {
    if (busy) return;
    busy = true;
    problem = '';
    notice = '';
    try {
      await redeliver(delivery.eventId);
      notice = m.org_webhooks_redelivered();
      await load(page);
    } catch (error) {
      problem = refusalOf(error);
    } finally {
      busy = false;
    }
  }

  function outcome(delivery: WebhookDelivery): string {
    const count = delivery.attempts;
    const parts: string[] = [
      count === 1
        ? m.org_webhooks_delivery_attempts_one()
        : m.org_webhooks_delivery_attempts({ count }),
    ];
    if (delivery.lastStatus !== null) parts.push(`HTTP ${delivery.lastStatus}`);
    if (delivery.lastLatencyMs !== null) {
      parts.push(m.org_webhooks_delivery_latency({ ms: delivery.lastLatencyMs }));
    }
    if (delivery.lastError !== null) parts.push(errorLabel(delivery.lastError));
    if (delivery.state === 'pending' && delivery.nextAttemptAt !== null) {
      parts.push(m.org_webhooks_delivery_next({ time: times.format(delivery.nextAttemptAt) }));
    }
    return parts.join(' · ');
  }
</script>

<div class="flex flex-col gap-2" data-testid="org-webhook-deliveries">
  <p class="text-sm text-destructive empty:hidden" role="alert">{problem}</p>
  <p class="text-sm text-muted-foreground empty:hidden" role="status">{notice}</p>
  {#if unread}
    <div class="flex items-center gap-3">
      <p class="min-w-0 flex-1 text-sm" role="alert">{m.app_problem_load()}</p>
      <Button variant="outline" class="roomy:min-h-touch" onclick={() => void load(failed)}>
        {m.app_retry()}
      </Button>
    </div>
  {:else if deliveries === undefined}
    <p class="text-sm text-muted-foreground">{m.app_loading()}</p>
  {:else if deliveries.length === 0 && page === 0}
    <p class="text-sm text-muted-foreground">{m.org_webhooks_deliveries_none()}</p>
  {:else}
    {#if deliveries.length === 0}
      <p class="text-sm text-muted-foreground" data-testid="org-webhook-deliveries-end">
        {m.org_webhooks_deliveries_end()}
      </p>
    {:else}
      <ul class="flex flex-col gap-1">
        {#each deliveries as delivery (delivery.eventId)}
          <li
            class="flex flex-wrap items-center gap-2 rounded-md border px-2 py-1 text-sm"
            data-testid="org-webhook-delivery"
            data-state={delivery.state}
          >
            <span class="grid min-w-0 flex-1">
              <span class="truncate">
                {eventLabel(delivery.type)} · {stateLabel(delivery.state)}
              </span>
              <span class="truncate text-xs text-muted-foreground">
                {times.format(delivery.createdAt)} · {outcome(delivery)}
              </span>
              <span class="truncate text-xs text-muted-foreground" translate="no">
                {delivery.eventId}
              </span>
            </span>
            <Button
              size="sm"
              variant="outline"
              class="roomy:min-h-touch"
              disabled={busy}
              onclick={() => void again(delivery)}
              data-testid="org-webhook-redeliver"
            >
              {m.org_webhooks_redeliver()}
            </Button>
          </li>
        {/each}
      </ul>
    {/if}
    <div class="flex gap-2">
      <Button
        size="sm"
        variant="outline"
        class="roomy:min-h-touch"
        disabled={page === 0}
        onclick={() => void load(page - 1)}
        data-testid="org-webhook-deliveries-newer"
      >
        {m.org_webhooks_deliveries_newer()}
      </Button>
      <Button
        size="sm"
        variant="outline"
        class="roomy:min-h-touch"
        disabled={deliveries.length < DELIVERIES_PER_PAGE}
        onclick={() => void load(page + 1)}
        data-testid="org-webhook-deliveries-older"
      >
        {m.org_webhooks_deliveries_older()}
      </Button>
    </div>
  {/if}
</div>
