<!--
  `/admin` tab for the operator-configured Signup Valve (`open | edu_and_invite | waitlist`),
  PIPA waitlist management (list + erase), and zero-script native in-app Feedback inbox.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { SignupValve } from '$lib/state/backend.ts';
  import type { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  interface Props {
    store: OperatorAdminStore;
    locale: string;
    timeZone: string;
  }

  let { store, locale, timeZone }: Props = $props();

  const uid = $props.id();
  const VALVES: readonly SignupValve[] = ['open', 'edu_and_invite', 'waitlist'];

  let pickedValve = $state<SignupValve | undefined>(undefined);
  const selectedValve = $derived<SignupValve>(pickedValve ?? store.overview?.signupValve ?? 'open');
  let valveReason = $state('');
  let valveSaving = $state(false);
  let valveSaved = $state(false);
  let valveError = $state('');
  let actionReason = $state('');
  let busyId = $state<string | undefined>(undefined);

  const when = $derived(
    new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short', timeZone }),
  );

  function valveLabel(valve: SignupValve): string {
    switch (valve) {
      case 'open':
        return m.operator_valve_open();
      case 'edu_and_invite':
        return m.operator_valve_edu_and_invite();
      case 'waitlist':
        return m.operator_valve_waitlist();
    }
  }

  async function saveValve(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (valveSaving) return;
    if (!valveReason.trim()) {
      valveError = m.operator_reason_required();
      return;
    }
    valveSaving = true;
    valveSaved = false;
    valveError = '';
    try {
      await store.updateSignupValve(selectedValve, valveReason.trim());
      valveReason = '';
      valveSaved = true;
    } catch {
      valveError = m.operator_load_failed();
    } finally {
      valveSaving = false;
    }
  }

  async function eraseWaitlist(entryId: string): Promise<void> {
    if (busyId !== undefined) return;
    const reason = actionReason.trim() || 'waitlist erasure';
    busyId = entryId;
    try {
      await store.eraseWaitlistEntry(entryId, reason);
    } finally {
      busyId = undefined;
    }
  }

  async function deleteFeedback(feedbackId: string): Promise<void> {
    if (busyId !== undefined) return;
    const reason = actionReason.trim() || 'feedback triage';
    busyId = feedbackId;
    try {
      await store.deleteFeedbackEntry(feedbackId, reason);
    } finally {
      busyId = undefined;
    }
  }
</script>

<div class="grid gap-5" data-testid="operator-growth-tab">
  <section class="grid gap-3 rounded-lg border p-4" data-testid="operator-valve-section">
    <div class="grid gap-1">
      <h2 class="text-base font-semibold">{m.operator_valve_title()}</h2>
      <p class="text-sm text-muted-foreground">{m.operator_valve_description()}</p>
    </div>

    <form class="grid gap-3" onsubmit={(event) => void saveValve(event)}>
      <div class="flex flex-wrap gap-2" role="radiogroup" aria-label={m.operator_valve_title()}>
        {#each VALVES as valve (valve)}
          <Button
            type="button"
            role="radio"
            aria-checked={selectedValve === valve}
            variant={selectedValve === valve ? 'default' : 'outline'}
            size="sm"
            class="roomy:min-h-touch"
            data-testid="operator-valve-{valve}"
            onclick={() => {
              pickedValve = valve;
              valveSaved = false;
            }}
          >
            {valveLabel(valve)}
          </Button>
        {/each}
      </div>

      <div class="grid gap-1.5">
        <Label for="{uid}-valve-reason">{m.operator_action_reason_label()}</Label>
        <Input
          id="{uid}-valve-reason"
          bind:value={valveReason}
          placeholder={m.operator_valve_reason_placeholder()}
          required
          data-testid="operator-valve-reason"
          class="roomy:h-touch roomy:text-base"
        />
      </div>

      {#if valveSaved}
        <p class="text-xs text-muted-foreground" role="status" data-testid="operator-valve-saved">
          {m.operator_valve_saved()}
        </p>
      {/if}
      {#if valveError}
        <p class="text-xs text-destructive" role="alert">{valveError}</p>
      {/if}

      <div>
        <Button
          type="submit"
          size="sm"
          class="roomy:min-h-touch"
          disabled={valveSaving}
          data-testid="operator-valve-save"
        >
          {m.operator_valve_save()}
        </Button>
      </div>
    </form>
  </section>

  <div class="grid gap-1.5">
    <Label for="{uid}-action-reason">{m.operator_action_reason_label()}</Label>
    <Input
      id="{uid}-action-reason"
      bind:value={actionReason}
      placeholder={m.operator_valve_reason_placeholder()}
      class="roomy:h-touch roomy:text-base"
    />
  </div>

  <section class="grid gap-3 rounded-lg border p-4" data-testid="operator-waitlist-section">
    <h2 class="text-base font-semibold">
      {m.operator_waitlist_title({ count: store.waitlistTotal })}
    </h2>
    {#if store.growthLoading && !store.growthLoaded}
      <p class="text-sm text-muted-foreground" role="status">{m.operator_loading()}</p>
    {:else if store.waitlistEntries.length === 0}
      <p class="text-sm text-muted-foreground" data-testid="operator-waitlist-empty">
        {m.operator_waitlist_empty()}
      </p>
    {:else}
      <ul class="grid gap-2" data-testid="operator-waitlist-list">
        {#each store.waitlistEntries as entry (entry.id)}
          <li
            class="flex flex-wrap items-center justify-between gap-2 rounded-md border p-3 text-sm"
          >
            <div class="grid min-w-0 flex-1 gap-0.5">
              <span class="truncate font-medium">{entry.email}</span>
              {#if entry.note}
                <span class="text-xs text-muted-foreground">{entry.note}</span>
              {/if}
              <span class="text-xs text-muted-foreground">
                {when.format(entry.createdAt)}
              </span>
            </div>
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="roomy:min-h-touch"
              disabled={busyId === entry.id}
              data-testid="operator-waitlist-erase"
              onclick={() => void eraseWaitlist(entry.id)}
            >
              {m.operator_waitlist_erase()}
            </Button>
          </li>
        {/each}
      </ul>
    {/if}
  </section>

  <section class="grid gap-3 rounded-lg border p-4" data-testid="operator-feedback-section">
    <h2 class="text-base font-semibold">{m.operator_feedback_title()}</h2>
    {#if store.growthLoading && !store.growthLoaded}
      <p class="text-sm text-muted-foreground" role="status">{m.operator_loading()}</p>
    {:else if store.feedbackEntries.length === 0}
      <p class="text-sm text-muted-foreground" data-testid="operator-feedback-empty">
        {m.operator_feedback_empty()}
      </p>
    {:else}
      <ul class="grid gap-2" data-testid="operator-feedback-list">
        {#each store.feedbackEntries as item (item.id)}
          <li
            class="flex flex-wrap items-start justify-between gap-2 rounded-md border p-3 text-sm"
          >
            <div class="grid min-w-0 flex-1 gap-1">
              <div class="flex flex-wrap items-center gap-2">
                <span class="rounded-sm border px-1 text-xs text-muted-foreground">
                  {item.category}
                </span>
                <span class="font-medium">{item.summary}</span>
              </div>
              <p class="text-xs text-muted-foreground">{item.message}</p>
              <span class="text-xs text-muted-foreground">
                {when.format(item.createdAt)}{item.contactEmail ? ` · ${item.contactEmail}` : ''}
              </span>
            </div>
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="roomy:min-h-touch"
              disabled={busyId === item.id}
              data-testid="operator-feedback-delete"
              onclick={() => void deleteFeedback(item.id)}
            >
              {m.operator_feedback_delete()}
            </Button>
          </li>
        {/each}
      </ul>
    {/if}
  </section>
</div>
