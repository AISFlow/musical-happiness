<!--
  Immediate operator purge for a shared organization waiting to be deleted
  (`POST /api/v1/operator/organizations/{orgId}/purge`), shown beside the
  destruction register (`DestructionsTab.svelte`). Because the removal cannot
  be undone, the operator enters the organization ID twice and gives a reason;
  the server enforces step-up authentication and refuses any organization that
  is not waiting to be deleted (404).
-->
<script lang="ts">
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import { onDestroy } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import { operatorErrorMessage } from './operator-export.ts';

  interface Props {
    store: OperatorAdminStore;
  }

  let { store }: Props = $props();

  const REASON_MAX = 500;
  const uid = $props.id();

  let orgId = $state('');
  let confirmOrgId = $state('');
  let reason = $state('');
  let working = $state(false);
  let statusMessage = $state('');
  let problemMessage = $state('');
  let alive = true;

  onDestroy(() => {
    alive = false;
  });

  const trimmedOrgId = $derived(orgId.trim());
  const trimmedConfirm = $derived(confirmOrgId.trim());
  const trimmedReason = $derived(reason.trim());
  const idMatches = $derived(trimmedOrgId !== '' && trimmedConfirm === trimmedOrgId);
  const canPurge = $derived(!working && idMatches && trimmedReason !== '');

  async function purge(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!canPurge) return;
    const targetOrgId = trimmedOrgId;
    const targetReason = trimmedReason;
    working = true;
    statusMessage = '';
    problemMessage = '';
    try {
      const done = await store.purgeOrganization(targetOrgId, targetReason);
      if (!alive || !done) return;
      orgId = '';
      confirmOrgId = '';
      reason = '';
      statusMessage = m.operator_purge_org_done({ orgId: targetOrgId });
    } catch (error) {
      if (!alive) return;
      problemMessage =
        isBackendError(error) && error.status === 404
          ? m.operator_purge_org_not_pending({ orgId: targetOrgId })
          : operatorErrorMessage(error);
    } finally {
      if (alive) working = false;
    }
  }
</script>

<section
  class="operator-danger-card grid gap-4 rounded-lg border bg-card p-5"
  aria-labelledby="{uid}-title"
  data-testid="operator-purge-org-panel"
>
  <div class="grid gap-1">
    <h2 id="{uid}-title" class="text-base font-semibold">
      {m.operator_purge_org_title()}
    </h2>
    <p class="text-xs text-muted-foreground">{m.operator_purge_org_description()}</p>
  </div>

  <form class="grid gap-3" onsubmit={(event) => void purge(event)}>
    <div class="grid gap-3 sm:grid-cols-2">
      <div class="grid gap-1.5">
        <Label for="{uid}-org-id">{m.operator_purge_org_id_label()}</Label>
        <Input
          id="{uid}-org-id"
          autocomplete="off"
          spellcheck={false}
          bind:value={orgId}
          placeholder={m.operator_purge_org_id_placeholder()}
          aria-describedby="{uid}-org-hint"
          data-testid="operator-purge-org-id"
          class="font-mono roomy:h-touch roomy:text-base"
        />
        <p id="{uid}-org-hint" class="text-xs text-muted-foreground">
          {m.operator_purge_org_id_hint()}
        </p>
      </div>

      <div class="grid gap-1.5">
        <Label for="{uid}-confirm-id">{m.operator_purge_org_confirm_label()}</Label>
        <Input
          id="{uid}-confirm-id"
          autocomplete="off"
          spellcheck={false}
          bind:value={confirmOrgId}
          placeholder={m.operator_purge_org_confirm_placeholder()}
          data-testid="operator-purge-org-confirm-id"
          class="font-mono roomy:h-touch roomy:text-base"
        />
        <p class="text-xs text-muted-foreground">{m.operator_purge_org_confirm_hint()}</p>
      </div>
    </div>

    <div class="grid gap-1.5">
      <Label for="{uid}-reason">{m.operator_action_reason_label()}</Label>
      <Input
        id="{uid}-reason"
        bind:value={reason}
        maxlength={REASON_MAX}
        placeholder={m.operator_purge_org_reason_placeholder()}
        data-testid="operator-purge-org-reason"
        class="roomy:h-touch roomy:text-base"
      />
    </div>

    <div class="flex flex-wrap items-center gap-3">
      <Button
        type="submit"
        variant="destructive"
        class="roomy:min-h-touch"
        disabled={!canPurge}
        data-testid="operator-purge-org-submit"
      >
        <Trash2Icon class="size-4" aria-hidden="true" />
        <span>{working ? m.operator_working() : m.operator_purge_org_submit()}</span>
      </Button>
      {#if statusMessage}
        <p
          class="text-sm text-muted-foreground"
          role="status"
          data-testid="operator-purge-org-status"
        >
          {statusMessage}
        </p>
      {/if}
      {#if problemMessage}
        <p class="text-sm text-destructive" role="alert" data-testid="operator-purge-org-problem">
          {problemMessage}
        </p>
      {/if}
    </div>
  </form>
</section>
