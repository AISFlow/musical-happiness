<!--
  Metadata card (`SubjectSummary.svelte`) and 5 statutory PIPA data-subject actions for a selected user:
  1. Personal data JSON disclosure package download
  2. Processing suspension / resumption (ConfirmDialog)
  3. Manual email verification (ConfirmDialog)
  4. Immediate erasure (EraseUserDialog requiring exact username re-entry)
  5. Emergency SSO release by organization ID (ConfirmDialog)
-->
<script lang="ts">
  import DownloadIcon from '@lucide/svelte/icons/download';
  import KeyRoundIcon from '@lucide/svelte/icons/key-round';
  import MailCheckIcon from '@lucide/svelte/icons/mail-check';
  import PauseCircleIcon from '@lucide/svelte/icons/pause-circle';
  import ShieldIcon from '@lucide/svelte/icons/shield';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import { onDestroy } from 'svelte';

  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isBackendError, type OperatorUserSummary } from '$lib/state/backend.ts';
  import type { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import EraseUserDialog from './EraseUserDialog.svelte';
  import { downloadOperatorJson, operatorErrorMessage } from './operator-export.ts';
  import SubjectSummary from './SubjectSummary.svelte';

  interface Props {
    store: OperatorAdminStore;
    user: OperatorUserSummary;
    locale: string;
    timeZone: string;
    onErased?: ((username: string) => void) | undefined;
  }

  let { store, user, locale, timeZone, onErased }: Props = $props();

  const uid = $props.id();

  const defaultSsoOrgId = $derived(user.sharedOrganizations[0]?.orgId ?? '');
  let actionReason = $state('');
  let ssoOrgId = $derived(defaultSsoOrgId);
  let workingForUserId = $state<string | undefined>(undefined);
  let statusMessage = $state('');
  let problemMessage = $state('');

  let suspendConfirmOpen = $state(false);
  let verifyConfirmOpen = $state(false);
  let adminConfirmOpen = $state(false);
  let eraseDialogOpen = $state(false);
  let ssoConfirmOpen = $state(false);
  const emptyEraseProblem = (_key: string): string => '';
  const eraseProblemKey = $derived(`${eraseDialogOpen ? '1' : '0'}\u0000${user.id}`);
  let eraseProblem = $derived(emptyEraseProblem(eraseProblemKey));
  let alive = true;

  onDestroy(() => {
    alive = false;
  });

  const working = $derived(workingForUserId === user.id);
  const isSuspended = $derived(
    user.processingSuspendedAt !== null && user.processingSuspendedAt !== undefined,
  );
  const isVerified = $derived(user.emailVerifiedAt !== null && user.emailVerifiedAt !== undefined);

  function requireReason(): string | undefined {
    const trimmed = actionReason.trim();
    if (trimmed === '') {
      problemMessage = m.operator_reason_required();
      statusMessage = '';
      return undefined;
    }
    problemMessage = '';
    return trimmed;
  }

  async function runAction(targetId: string, work: () => Promise<void>): Promise<void> {
    if (working) return;
    workingForUserId = targetId;
    statusMessage = '';
    problemMessage = '';
    try {
      await work();
    } catch (error) {
      if (alive && user.id === targetId) problemMessage = operatorErrorMessage(error);
    } finally {
      if (workingForUserId === targetId) workingForUserId = undefined;
    }
  }

  async function exportPackage(): Promise<void> {
    const reason = requireReason();
    if (!reason) return;
    const targetId = user.id;
    const targetUsername = user.username;
    await runAction(targetId, async () => {
      const pkg = await store.exportPersonalDataPackage(targetId, reason);
      if (!pkg) return;
      const exportedName = pkg.account.username || targetUsername;
      downloadOperatorJson(pkg, `fvoci-subject-data-${exportedName}`, timeZone, pkg.exportedAt);
      if (!alive || user.id !== targetId) return;
      actionReason = '';
      statusMessage = m.operator_action_export_done({ username: exportedName });
    });
  }

  async function confirmSuspension(): Promise<void> {
    const reason = requireReason();
    if (!reason) return;
    const targetId = user.id;
    const targetUsername = user.username;
    const nextSuspended = !isSuspended;
    await runAction(targetId, async () => {
      const result = await store.setSuspension(targetId, nextSuspended, reason);
      if (!result || !alive || user.id !== targetId) return;
      actionReason = '';
      statusMessage = nextSuspended
        ? m.operator_action_suspended_done({ username: targetUsername })
        : m.operator_action_resumed_done({ username: targetUsername });
    });
  }

  async function confirmVerifyEmail(): Promise<void> {
    const reason = requireReason();
    if (!reason) return;
    const targetId = user.id;
    const targetUsername = user.username;
    await runAction(targetId, async () => {
      const done = await store.verifyEmail(targetId, reason);
      if (!done || !alive || user.id !== targetId) return;
      actionReason = '';
      statusMessage = m.operator_action_verify_done({ username: targetUsername });
    });
  }

  async function confirmErase(): Promise<void> {
    const reason = requireReason();
    if (!reason) {
      eraseProblem = m.operator_reason_required();
      return;
    }
    const targetId = user.id;
    const targetUsername = user.username;
    eraseProblem = '';
    await runAction(targetId, async () => {
      let done: boolean;
      try {
        done = await store.eraseUser(targetId, reason);
      } catch (error) {
        if (alive && user.id === targetId) eraseProblem = operatorErrorMessage(error);
        throw error;
      }
      if (alive && user.id === targetId) eraseDialogOpen = false;
      if (!done) return;
      if (alive && user.id === targetId) {
        actionReason = '';
        statusMessage = m.operator_action_erase_done({ username: targetUsername });
      }
      onErased?.(targetUsername);
    });
  }

  async function confirmReleaseSso(): Promise<void> {
    const reason = requireReason();
    const orgId = ssoOrgId.trim();
    if (!reason) return;
    if (orgId === '') {
      problemMessage = m.operator_sso_org_required();
      return;
    }
    const targetId = user.id;
    await runAction(targetId, async () => {
      const done = await store.releaseOrgSso(orgId, reason);
      if (!done || !alive || user.id !== targetId) return;
      actionReason = '';
      statusMessage = m.operator_action_sso_done({ orgId });
    });
  }

  async function confirmAdminChange(): Promise<void> {
    const targetId = user.id;
    const targetUsername = user.username;
    const nextAdmin = !user.isAdmin;
    await runAction(targetId, async () => {
      try {
        const updated = await store.setUserAdmin(targetId, nextAdmin);
        if (!updated || !alive || user.id !== targetId) return;
        statusMessage = updated.isAdmin
          ? m.operator_action_grant_admin_done({ username: targetUsername })
          : m.operator_action_revoke_admin_done({ username: targetUsername });
      } catch (error) {
        if (
          alive &&
          user.id === targetId &&
          isBackendError(error) &&
          error.reason === 'last_admin'
        ) {
          problemMessage = m.operator_action_revoke_admin_last();
          return;
        }
        throw error;
      }
    });
  }
</script>

<section
  class="grid gap-4 rounded-lg border bg-card p-5"
  aria-labelledby="{uid}-heading"
  data-testid="operator-subject-card"
>
  <SubjectSummary
    {user}
    {locale}
    {timeZone}
    {isSuspended}
    {isVerified}
    headingId="{uid}-heading"
    onUseOrganization={(orgId: string) => {
      ssoOrgId = orgId;
    }}
  />

  <div class="grid gap-3 border-t pt-4">
    <div class="grid gap-1.5">
      <Label for="{uid}-reason">{m.operator_action_reason_label()}</Label>
      <Input
        id="{uid}-reason"
        bind:value={actionReason}
        placeholder={m.operator_action_reason_placeholder()}
        data-testid="operator-action-reason"
        class="roomy:h-touch roomy:text-base"
      />
    </div>

    <div class="flex flex-wrap gap-2">
      <Button
        type="button"
        variant="outline"
        class="roomy:min-h-touch"
        disabled={working}
        data-testid="operator-action-export"
        onclick={() => void exportPackage()}
      >
        <DownloadIcon class="size-4" aria-hidden="true" />
        <span>{m.operator_action_export()}</span>
      </Button>

      <Button
        type="button"
        variant="outline"
        class="roomy:min-h-touch"
        disabled={working}
        data-testid="operator-action-suspension"
        onclick={() => {
          if (requireReason()) suspendConfirmOpen = true;
        }}
      >
        <PauseCircleIcon class="size-4" aria-hidden="true" />
        <span>
          {isSuspended ? m.operator_action_resume() : m.operator_action_suspend()}
        </span>
      </Button>

      <Button
        type="button"
        variant="outline"
        class="roomy:min-h-touch"
        disabled={working || isVerified}
        data-testid="operator-action-verify-email"
        onclick={() => {
          if (requireReason()) verifyConfirmOpen = true;
        }}
      >
        <MailCheckIcon class="size-4" aria-hidden="true" />
        <span>{m.operator_action_verify_email()}</span>
      </Button>

      <Button
        type="button"
        variant="outline"
        class="roomy:min-h-touch"
        disabled={working}
        data-testid="operator-action-admin"
        onclick={() => {
          problemMessage = '';
          adminConfirmOpen = true;
        }}
      >
        <ShieldIcon class="size-4" aria-hidden="true" />
        <span>
          {user.isAdmin ? m.operator_action_revoke_admin() : m.operator_action_grant_admin()}
        </span>
      </Button>
    </div>

    <div class="grid gap-2 border-t pt-3 sm:grid-cols-[1fr_auto] sm:items-end">
      <div class="grid gap-1.5">
        <Label for="{uid}-sso-org">{m.operator_sso_org_label()}</Label>
        <Input
          id="{uid}-sso-org"
          bind:value={ssoOrgId}
          placeholder={m.operator_sso_org_placeholder()}
          data-testid="operator-sso-org-id"
          class="font-mono roomy:h-touch roomy:text-base"
        />
      </div>
      <Button
        type="button"
        variant="outline"
        class="roomy:min-h-touch"
        disabled={working}
        data-testid="operator-action-release-sso"
        onclick={() => {
          if (!requireReason()) return;
          if (ssoOrgId.trim() === '') {
            problemMessage = m.operator_sso_org_required();
            return;
          }
          ssoConfirmOpen = true;
        }}
      >
        <KeyRoundIcon class="size-4" aria-hidden="true" />
        <span>{m.operator_action_release_sso()}</span>
      </Button>
    </div>

    <div class="operator-danger-zone flex flex-wrap items-center justify-between gap-2">
      <Button
        type="button"
        variant="destructive"
        class="roomy:min-h-touch"
        disabled={working}
        data-testid="operator-action-erase"
        onclick={() => {
          if (requireReason()) eraseDialogOpen = true;
        }}
      >
        <Trash2Icon class="size-4" aria-hidden="true" />
        <span>{m.operator_action_erase()}</span>
      </Button>
    </div>

    {#if statusMessage}
      <p class="text-sm text-muted-foreground" role="status" data-testid="operator-action-status">
        {statusMessage}
      </p>
    {/if}
    {#if problemMessage}
      <p class="text-sm text-destructive" role="alert" data-testid="operator-action-problem">
        {problemMessage}
      </p>
    {/if}
  </div>
</section>

<ConfirmDialog
  bind:open={suspendConfirmOpen}
  title={isSuspended
    ? m.operator_confirm_resume_title({ username: user.username })
    : m.operator_confirm_suspend_title({ username: user.username })}
  description={isSuspended ? m.operator_confirm_resume_desc() : m.operator_confirm_suspend_desc()}
  confirmLabel={isSuspended ? m.operator_action_resume() : m.operator_action_suspend()}
  destructive={!isSuspended}
  onConfirm={() => void confirmSuspension()}
/>

<ConfirmDialog
  bind:open={verifyConfirmOpen}
  title={m.operator_confirm_verify_title({ username: user.username })}
  description={m.operator_confirm_verify_desc({ email: user.email })}
  confirmLabel={m.operator_action_verify_email()}
  onConfirm={() => void confirmVerifyEmail()}
/>

<ConfirmDialog
  bind:open={ssoConfirmOpen}
  title={m.operator_confirm_sso_title()}
  description={m.operator_confirm_sso_desc({ orgId: ssoOrgId.trim() })}
  confirmLabel={m.operator_action_release_sso()}
  destructive
  onConfirm={() => void confirmReleaseSso()}
/>

<ConfirmDialog
  bind:open={adminConfirmOpen}
  title={user.isAdmin
    ? m.operator_confirm_revoke_admin_title({ username: user.username })
    : m.operator_confirm_grant_admin_title({ username: user.username })}
  description={user.isAdmin
    ? m.operator_confirm_revoke_admin_desc({ username: user.username })
    : m.operator_confirm_grant_admin_desc({ username: user.username })}
  confirmLabel={user.isAdmin ? m.operator_action_revoke_admin() : m.operator_action_grant_admin()}
  destructive={user.isAdmin}
  onConfirm={() => void confirmAdminChange()}
/>

<EraseUserDialog
  bind:open={eraseDialogOpen}
  {user}
  reason={actionReason.trim()}
  {working}
  problem={eraseProblem}
  onConfirm={confirmErase}
/>
