<!--
  Shared organizations waiting to be deleted (`GET /api/v1/operator/organizations/pending-deletions`),
  shown inside `DestructionsTab.svelte` alongside the manual org-ID purge panel and destruction
  register. Lists organization name, ID, requested date, and scheduled purge due date with cursor
  pagination and a one-click Purge trigger that opens a confirmation dialog requiring an audit reason.
-->
<script lang="ts">
  import RefreshCwIcon from '@lucide/svelte/icons/refresh-cw';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import { onDestroy } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { closeOnBack } from '$lib/layout/back.svelte.ts';
  import { provideDialogFocus } from '$lib/layout/dialog-focus.svelte.ts';
  import { isBackendError, type PendingOrgDeletion } from '$lib/state/backend.ts';
  import type { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import * as Dialog from '$lib/ui/dialog/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import { formatOperatorTimestamp, operatorErrorMessage } from './operator-export.ts';

  interface Props {
    store: OperatorAdminStore;
    locale: string;
    timeZone: string;
  }

  let { store, locale, timeZone }: Props = $props();

  const REASON_MAX = 500;
  const uid = $props.id();

  let target = $state.raw<PendingOrgDeletion | undefined>(undefined);
  let confirmOpen = $state(false);
  let reason = $state('');
  let working = $state(false);
  let dialogProblem = $state('');
  let sectionProblem = $state('');
  let statusMessage = $state('');
  let dialogContent = $state<HTMLElement | null>(null);
  let confirmGen = 0;
  let alive = true;
  function isAlive(): boolean {
    return alive;
  }

  onDestroy(() => {
    alive = false;
  });

  const pending = $derived(store.pendingDeletions);
  const problem = $derived(
    pending.error
      ? isBackendError(pending.error)
        ? operatorErrorMessage(pending.error)
        : m.operator_pending_deletions_load_failed()
      : '',
  );
  const canConfirm = $derived(!working && target !== undefined && reason.trim() !== '');

  function closeConfirm(): void {
    if (working) return;
    confirmGen += 1;
    confirmOpen = false;
    target = undefined;
    dialogProblem = '';
    reason = '';
  }

  closeOnBack(() => confirmOpen, closeConfirm);
  const dialogFocus = provideDialogFocus(() => confirmOpen);
  $effect(() => {
    dialogFocus.bindSurface(dialogContent);
  });

  function openConfirm(entry: PendingOrgDeletion): void {
    if (working) return;
    confirmGen += 1;
    target = entry;
    reason = '';
    dialogProblem = '';
    sectionProblem = '';
    statusMessage = '';
    confirmOpen = true;
  }

  async function refresh(): Promise<void> {
    await pending.load({ reset: true });
  }

  async function loadMore(): Promise<void> {
    await pending.load({ reset: false });
  }

  async function confirmPurge(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!canConfirm || !target) return;
    const selected = target;
    const trimmedReason = reason.trim();
    const gen = confirmGen;
    working = true;
    dialogProblem = '';
    sectionProblem = '';
    try {
      const freshness = await pending.verifyUnchanged(selected);
      if (!isAlive() || freshness === 'intercepted') return;
      if (freshness === 'changed') {
        await pending.load({ reset: true });
        if (!isAlive()) return;
        if (gen === confirmGen) {
          confirmOpen = false;
          target = undefined;
          reason = '';
        }
        sectionProblem = m.operator_pending_deletions_schedule_changed();
        return;
      }
      const done = await store.purgeOrganization(selected.orgId, trimmedReason);
      if (!isAlive() || !done) return;
      if (gen === confirmGen) {
        confirmOpen = false;
        target = undefined;
        reason = '';
      }
      statusMessage = m.operator_purge_org_done({ orgId: selected.orgId });
    } catch (error) {
      if (!isAlive()) return;
      const message =
        isBackendError(error) && error.status === 404
          ? m.operator_purge_org_not_pending({ orgId: selected.orgId })
          : operatorErrorMessage(error);
      if (gen === confirmGen && confirmOpen) dialogProblem = message;
      else sectionProblem = message;
    } finally {
      if (isAlive() && gen === confirmGen) working = false;
    }
  }
</script>

{#if pending.available}
  <section
    class="grid gap-4 rounded-lg border bg-card p-5"
    style="word-break: keep-all"
    aria-labelledby="{uid}-title"
    data-testid="operator-pending-deletions-section"
  >
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="grid gap-1">
        <h2 id="{uid}-title" class="text-base font-semibold">
          {m.operator_pending_deletions_title()}
        </h2>
        <p class="text-xs text-muted-foreground">
          {m.operator_pending_deletions_description()}
        </p>
      </div>
      <Button
        type="button"
        size="sm"
        variant="outline"
        class="roomy:min-h-touch"
        disabled={pending.loading}
        data-testid="operator-pending-deletions-refresh"
        onclick={() => void refresh()}
      >
        <RefreshCwIcon class="size-3.5" aria-hidden="true" />
        <span>{m.operator_refresh()}</span>
      </Button>
    </div>

    {#if statusMessage}
      <p
        class="text-sm text-muted-foreground"
        role="status"
        data-testid="operator-pending-deletions-status"
      >
        {statusMessage}
      </p>
    {/if}

    {#if sectionProblem}
      <p
        class="text-sm text-destructive"
        role="alert"
        data-testid="operator-pending-deletions-action-error"
      >
        {sectionProblem}
      </p>
    {/if}

    {#if problem}
      <div class="flex flex-wrap items-center gap-3" data-testid="operator-pending-deletions-error">
        <p class="text-sm text-destructive" role="alert">{problem}</p>
        <Button
          type="button"
          size="sm"
          variant="outline"
          class="roomy:min-h-touch"
          disabled={pending.loading}
          data-testid="operator-pending-deletions-retry"
          onclick={() => void refresh()}
        >
          {m.operator_retry()}
        </Button>
      </div>
    {/if}

    <div class="overflow-x-auto rounded-md border" style="-webkit-overflow-scrolling: touch">
      <table class="w-full min-w-160 border-collapse text-left text-xs">
        <thead class="border-b bg-muted/50 text-muted-foreground">
          <tr>
            <th class="px-3 py-2 font-medium">{m.operator_pending_deletions_col_name()}</th>
            <th class="px-3 py-2 font-medium">{m.operator_pending_deletions_col_id()}</th>
            <th class="px-3 py-2 font-medium">{m.operator_pending_deletions_col_requested()}</th>
            <th class="px-3 py-2 font-medium">{m.operator_pending_deletions_col_due()}</th>
            <th class="px-3 py-2 font-medium">{m.operator_pending_deletions_col_action()}</th>
          </tr>
        </thead>
        <tbody class="divide-y" data-testid="operator-pending-deletions-rows">
          {#if pending.entries.length === 0}
            {#if pending.loading || !problem}
              <tr>
                <td colspan="5" class="px-3 py-4 text-center text-muted-foreground">
                  {pending.loading ? m.operator_loading() : m.operator_pending_deletions_empty()}
                </td>
              </tr>
            {/if}
          {:else}
            {#each pending.entries as entry (entry.orgId)}
              <tr data-org-id={entry.orgId}>
                <td class="px-3 py-2 font-medium" translate="no">{entry.name}</td>
                <td class="px-3 py-2 font-mono text-muted-foreground" translate="no">
                  {entry.orgId}
                </td>
                <td class="px-3 py-2 whitespace-nowrap tabular-nums">
                  {formatOperatorTimestamp(entry.requestedAt, locale, timeZone, m.operator_none())}
                </td>
                <td class="px-3 py-2 whitespace-nowrap tabular-nums">
                  {formatOperatorTimestamp(entry.purgeDueAt, locale, timeZone, m.operator_none())}
                </td>
                <td class="px-3 py-2 whitespace-nowrap">
                  <Button
                    type="button"
                    size="sm"
                    variant="destructive"
                    class="roomy:min-h-touch"
                    disabled={working}
                    data-testid="operator-pending-deletion-purge"
                    data-org-id={entry.orgId}
                    onclick={() => {
                      openConfirm(entry);
                    }}
                  >
                    <Trash2Icon class="size-3.5" aria-hidden="true" />
                    <span>{m.operator_pending_deletions_purge()}</span>
                  </Button>
                </td>
              </tr>
            {/each}
          {/if}
        </tbody>
      </table>
    </div>

    {#if pending.nextCursor}
      <div class="flex justify-center">
        <Button
          type="button"
          size="sm"
          variant="outline"
          class="roomy:min-h-touch"
          disabled={pending.loading}
          data-testid="operator-pending-deletions-more"
          onclick={() => void loadMore()}
        >
          {pending.loading ? m.operator_loading() : m.operator_pending_deletions_load_more()}
        </Button>
      </div>
    {/if}
  </section>

  <Dialog.Root
    open={confirmOpen}
    onOpenChange={(now: boolean) => {
      if (!now) closeConfirm();
    }}
  >
    <Dialog.Content
      bind:ref={dialogContent}
      showCloseButton={!working}
      escapeKeydownBehavior={working ? 'ignore' : 'close'}
      interactOutsideBehavior={working ? 'ignore' : 'close'}
      data-testid="operator-pending-deletion-confirm-dialog"
      class="w-[min(28rem,calc(100%-2rem))] max-w-none sm:max-w-none"
      onCloseAutoFocus={(event: Event) => {
        dialogFocus.restore(event, dialogContent);
      }}
    >
      {#if target}
        <Dialog.Header>
          <Dialog.Title>
            {m.operator_pending_deletions_confirm_title({ name: target.name })}
          </Dialog.Title>
          <Dialog.Description>
            {m.operator_pending_deletions_confirm_desc({
              name: target.name,
              orgId: target.orgId,
            })}
          </Dialog.Description>
        </Dialog.Header>

        <form class="grid gap-3" onsubmit={(event) => void confirmPurge(event)}>
          <div class="grid gap-1.5">
            <Label for="{uid}-confirm-reason">{m.operator_pending_deletions_reason_label()}</Label>
            <Input
              id="{uid}-confirm-reason"
              bind:value={reason}
              maxlength={REASON_MAX}
              required
              placeholder={m.operator_purge_org_reason_placeholder()}
              aria-invalid={dialogProblem ? 'true' : undefined}
              aria-describedby={dialogProblem ? `${uid}-dialog-problem` : undefined}
              data-testid="operator-pending-deletion-confirm-reason"
              class="roomy:h-touch roomy:text-base"
            />
          </div>

          {#if dialogProblem}
            <p
              id="{uid}-dialog-problem"
              class="text-sm text-destructive"
              role="alert"
              data-testid="operator-pending-deletion-confirm-problem"
            >
              {dialogProblem}
            </p>
          {/if}

          <Dialog.Footer>
            <Button
              type="button"
              variant="outline"
              class="roomy:min-h-touch"
              disabled={working}
              data-testid="operator-pending-deletion-confirm-cancel"
              onclick={closeConfirm}
            >
              {m.operator_cancel()}
            </Button>
            <Button
              type="submit"
              variant="destructive"
              class="roomy:min-h-touch"
              disabled={!canConfirm}
              data-testid="operator-pending-deletion-confirm-submit"
            >
              {working ? m.operator_working() : m.operator_pending_deletions_purge()}
            </Button>
          </Dialog.Footer>
        </form>
      {/if}
    </Dialog.Content>
  </Dialog.Root>
{/if}
