<!--
  Operator `/admin` panel for an organization's written OpenCode approval:
  shown beside the organization's plan in `PlansTab`. The instance's own
  organization needs no written approval (`isInstanceOrg: true`). For any
  other shared organization, the operator may record or update a written
  approval (reference, approved day, optional expiry day, and audited reason)
  or withdraw an existing approval (which turns OpenCode off and removes its
  sealed key atomically).
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type {
    OperatorOpencodeApproval,
    OperatorOpencodeApprovalRequest,
  } from '$lib/state/assistant.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import { Badge } from '$lib/ui/badge/index.js';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import { formatOperatorTimestamp, operatorErrorMessage } from './operator-export.ts';

  interface Props {
    approval: OperatorOpencodeApproval;
    locale: string;
    timeZone: string;
    save: (
      request: OperatorOpencodeApprovalRequest,
    ) => Promise<OperatorOpencodeApproval | undefined>;
    withdraw: (reason: string) => Promise<OperatorOpencodeApproval | undefined>;
  }

  let { approval, locale, timeZone, save, withdraw }: Props = $props();

  const uid = $props.id();
  const REFERENCE_MAX = 200;
  const REASON_MAX = 500;

  const initial = untrack(() => approval.approval);
  let reference = $state(initial?.reference ?? '');
  let approvedOn = $state(initial?.approvedOn ?? new Date().toISOString().slice(0, 10));
  let expiresOn = $state(initial?.expiresOn ?? '');
  let reason = $state('');
  let withdrawReason = $state('');
  let working = $state(false);
  let problem = $state('');
  let notice = $state('');

  function problemOf(error: unknown): string {
    if (isBackendError(error) && error.status === 400) {
      if (error.refusalAt('/reference')) return m.operator_opencode_reference_invalid();
      if (error.refusalAt('/approvedOn') || error.refusalAt('/expiresOn')) {
        return m.operator_opencode_dates_invalid();
      }
      const refusal = error.refusalAt('/reason');
      if (refusal) {
        return refusal.reason === 'required'
          ? m.operator_reason_required()
          : m.operator_err_validation();
      }
      return m.operator_err_validation();
    }
    return operatorErrorMessage(error);
  }

  async function onSave(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (working) return;
    notice = '';
    const trimmedRef = reference.trim();
    if (trimmedRef === '') {
      problem = m.operator_opencode_reference_invalid();
      document.getElementById(`${uid}-ref`)?.focus();
      return;
    }
    const trimmedReason = reason.trim();
    if (trimmedReason === '') {
      problem = m.operator_reason_required();
      document.getElementById(`${uid}-reason`)?.focus();
      return;
    }
    working = true;
    problem = '';
    try {
      const trimmedExp = expiresOn.trim();
      const updated = await save({
        reference: trimmedRef,
        approvedOn: approvedOn.trim(),
        ...(trimmedExp ? { expiresOn: trimmedExp } : {}),
        reason: trimmedReason,
      });
      if (updated) {
        reference = updated.approval?.reference ?? '';
        approvedOn = updated.approval?.approvedOn ?? approvedOn;
        expiresOn = updated.approval?.expiresOn ?? '';
        reason = '';
        notice = m.operator_opencode_saved();
      }
    } catch (error) {
      problem = problemOf(error);
    } finally {
      working = false;
    }
  }

  async function onWithdraw(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (working) return;
    notice = '';
    const trimmedReason = withdrawReason.trim();
    if (trimmedReason === '') {
      problem = m.operator_reason_required();
      document.getElementById(`${uid}-withdraw-reason`)?.focus();
      return;
    }
    working = true;
    problem = '';
    try {
      const updated = await withdraw(trimmedReason);
      if (updated) {
        reference = '';
        expiresOn = '';
        withdrawReason = '';
        notice = m.operator_opencode_withdrawn();
      }
    } catch (error) {
      problem = problemOf(error);
    } finally {
      working = false;
    }
  }

  const statusText = $derived.by(() => {
    if (approval.isInstanceOrg) return m.operator_opencode_status_instance();
    if (!approval.approval) return m.operator_opencode_status_none();
    if (approval.approval.active) return m.operator_opencode_status_active();
    // The server reads the dates in UTC: one not yet begun is not one that ended.
    const todayUtc = new Date().toISOString().slice(0, 10);
    return approval.approval.approvedOn > todayUtc
      ? m.operator_opencode_status_pending({ date: approval.approval.approvedOn })
      : m.operator_opencode_status_expired();
  });

  const recordedAt = $derived(
    approval.approval
      ? formatOperatorTimestamp(approval.approval.recordedAt, locale, timeZone, m.operator_none())
      : '',
  );
</script>

<section
  class="grid gap-4 rounded-lg border bg-card p-5"
  aria-labelledby="{uid}-title"
  data-testid="operator-opencode"
>
  <div class="grid gap-1">
    <h2 id="{uid}-title" class="flex flex-wrap items-center gap-2 text-base font-semibold">
      <span>{m.operator_opencode_title()}</span>
      <Badge
        variant={approval.allowed ? 'secondary' : 'outline'}
        data-testid="operator-opencode-status"
      >
        {statusText}
      </Badge>
    </h2>
    <p class="text-sm text-muted-foreground">{m.operator_opencode_description()}</p>
  </div>

  {#if approval.isInstanceOrg}
    <p class="text-sm text-muted-foreground" data-testid="operator-opencode-instance-note">
      {m.operator_opencode_instance_note()}
    </p>
  {:else}
    {#if approval.approval}
      <p class="text-xs text-muted-foreground" data-testid="operator-opencode-recorded">
        {m.operator_opencode_recorded({
          at: recordedAt,
          by: approval.approval.recordedBy ?? m.operator_none(),
        })}
      </p>
    {/if}

    <form class="grid gap-3" onsubmit={onSave} data-testid="operator-opencode-form">
      <div class="grid gap-1.5">
        <Label for="{uid}-ref">{m.operator_opencode_reference_label()}</Label>
        <Input
          id="{uid}-ref"
          bind:value={reference}
          maxlength={REFERENCE_MAX}
          autocomplete="off"
          disabled={working}
          placeholder={m.operator_opencode_reference_placeholder()}
          data-testid="operator-opencode-reference"
          class="roomy:h-touch roomy:text-base"
        />
      </div>

      <div class="grid gap-3 sm:grid-cols-2">
        <div class="grid gap-1.5">
          <Label for="{uid}-approved-on">{m.operator_opencode_approved_on_label()}</Label>
          <Input
            id="{uid}-approved-on"
            type="date"
            bind:value={approvedOn}
            disabled={working}
            data-testid="operator-opencode-approved-on"
            class="roomy:h-touch roomy:text-base"
          />
        </div>
        <div class="grid gap-1.5">
          <Label for="{uid}-expires-on">{m.operator_opencode_expires_on_label()}</Label>
          <Input
            id="{uid}-expires-on"
            type="date"
            bind:value={expiresOn}
            disabled={working}
            data-testid="operator-opencode-expires-on"
            class="roomy:h-touch roomy:text-base"
          />
        </div>
      </div>

      <div class="grid gap-1.5">
        <Label for="{uid}-reason">{m.operator_reason_label()}</Label>
        <Input
          id="{uid}-reason"
          bind:value={reason}
          maxlength={REASON_MAX}
          disabled={working}
          placeholder={m.operator_opencode_reason_placeholder()}
          data-testid="operator-opencode-reason"
          class="roomy:h-touch roomy:text-base"
        />
      </div>

      <div>
        <Button
          type="submit"
          class="roomy:min-h-touch"
          disabled={working}
          data-testid="operator-opencode-save"
        >
          {working ? m.operator_working() : m.operator_opencode_save()}
        </Button>
      </div>
    </form>

    {#if approval.approval}
      <form
        class="grid gap-3 border-t pt-4"
        onsubmit={onWithdraw}
        data-testid="operator-opencode-withdraw-form"
      >
        <p class="text-xs text-muted-foreground">{m.operator_opencode_withdraw_hint()}</p>
        <div class="grid gap-1.5">
          <Label for="{uid}-withdraw-reason">{m.operator_opencode_withdraw_reason_label()}</Label>
          <Input
            id="{uid}-withdraw-reason"
            bind:value={withdrawReason}
            maxlength={REASON_MAX}
            disabled={working}
            placeholder={m.operator_opencode_withdraw_reason_placeholder()}
            data-testid="operator-opencode-withdraw-reason"
            class="roomy:h-touch roomy:text-base"
          />
        </div>
        <div>
          <Button
            type="submit"
            variant="destructive"
            class="roomy:min-h-touch"
            disabled={working}
            data-testid="operator-opencode-withdraw"
          >
            {working ? m.operator_working() : m.operator_opencode_withdraw()}
          </Button>
        </div>
      </form>
    {/if}
  {/if}

  {#if problem}
    <p class="text-sm text-destructive" role="alert" data-testid="operator-opencode-problem">
      {problem}
    </p>
  {:else if notice}
    <p class="text-sm" role="status" data-testid="operator-opencode-notice">{notice}</p>
  {/if}
</section>
