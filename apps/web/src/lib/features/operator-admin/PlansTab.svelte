<!--
  Tab 6 of `/admin`: the plans of the shared organizations. The operator names an
  organization by its ID, reads its tier, orthogonal billing mode, resolved limits and
  capabilities, and who set it last, and updates it with an audited reason.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const secretModulesChunk = new LazyChunk(() =>
    import.meta.env.STORYBOOK
      ? Promise.reject(new Error('unavailable'))
      : import('./SecretModulesForm.svelte'),
  );
</script>

<script lang="ts">
  import { untrack } from 'svelte';

  import SearchIcon from '@lucide/svelte/icons/search';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { humanFileSize } from '$lib/logic/file-size.ts';
  import type { OperatorOpencodeApprovalRequest } from '$lib/state/assistant.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
  import type {
    EntitlementGrantRequest,
    OperatorSecretModulesRequest,
    PlanQuoteRequest,
  } from '$lib/state/plan-types.ts';
  import {
    billingSummary,
    CAPABILITY_NAMES,
    limitText,
    retentionText,
    tierName,
  } from '$lib/state/plan-words.ts';
  import { Badge } from '$lib/ui/badge/index.js';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import { formatOperatorTimestamp, operatorErrorMessage } from './operator-export.ts';
  import OpencodeApprovalForm from './OpencodeApprovalForm.svelte';
  import PlanForm from './PlanForm.svelte';

  interface Props {
    store: OperatorAdminStore;
    locale: string;
    timeZone: string;
  }

  let { store, locale, timeZone }: Props = $props();

  const uid = $props.id();
  const plans = $derived(store.plans);

  let orgId = $state('');
  let problem = $state('');

  const loadProblem = $derived.by(() => {
    const error = plans.error;
    if (error === undefined) return '';
    if (isBackendError(error) && error.status === 404) return m.operator_plans_not_found();
    return operatorErrorMessage(error);
  });

  const counts = $derived(new Intl.NumberFormat(locale));

  /** What the plan shown lets its organization use, each limit and capability by name. */
  const limits = $derived.by(() => {
    const view = plans.plan?.entitlements;
    if (!view) return [];
    const count = (value: number) => counts.format(value);
    const flag = (allowed: boolean) =>
      allowed ? m.operator_plans_sso_yes() : m.operator_plans_sso_no();
    const names = CAPABILITY_NAMES;
    return [
      [names.maxMembers(), limitText(view.maxMembers, count)],
      [names.maxStorageBytes(), limitText(view.maxStorageBytes, humanFileSize)],
      [names.maxFileBytes(), limitText(view.maxFileBytes, humanFileSize)],
      [names.formSubmissionsPerMonth(), limitText(view.formSubmissionsPerMonth, count)],
      [names.workspaceMailPerMonth(), limitText(view.workspaceMailPerMonth, count)],
      [names.trashRetentionDays(), retentionText(view.trashRetentionDays, counts)],
      [names.maxApiTokensPerMember(), limitText(view.maxApiTokensPerMember, count)],
      [names.maxOrgWebhooks(), limitText(view.maxOrgWebhooks, count)],
      [names.canUseOrgWebhooks(), flag(view.canUseOrgWebhooks)],
      [names.canUseBoardAutomations(), flag(view.canUseBoardAutomations)],
      [names.canRequireSso(), flag(view.canRequireSso)],
      [names.canManageEnterprisePolicies(), flag(view.canManageEnterprisePolicies)],
      [names.canHideFormBadge(), flag(view.canHideFormBadge)],
      [names.canExportAuditLog(), flag(view.canExportAuditLog)],
      [names.canSealRevisions(), flag(view.canSealRevisions)],
      [names.canUseByokEmbeddings(), flag(view.canUseByokEmbeddings)],
      [names.canUseHostedEmbeddings(), flag(view.canUseHostedEmbeddings)],
      [names.canEnforcePrivateEmbeddings(), flag(view.canEnforcePrivateEmbeddings)],
      [names.canUseHwpRag(), flag(view.canUseHwpRag)],
      [names.canEditHwpStudio(), flag(view.canEditHwpStudio)],
      [names.canIngestDoiArxiv(), flag(view.canIngestDoiArxiv)],
      [names.canUseFsrs(), flag(view.canUseFsrs)],
    ] as const;
  });

  function read(event: SubmitEvent): void {
    event.preventDefault();
    const id = orgId.trim();
    if (id === '') {
      problem = m.operator_plans_org_required();
      document.getElementById(`${uid}-org`)?.focus();
      return;
    }
    problem = '';
    void plans.load(id);
  }

  /** Takes the ID typed: the plan shown, or read, is of the one before. */
  function editOrg(value: string): void {
    orgId = value;
    problem = '';
    if (plans.plan || plans.loading || plans.error) plans.forget();
  }

  function time(ms: number): string {
    return formatOperatorTimestamp(ms, locale, timeZone, m.operator_none());
  }

  const grant = (request: EntitlementGrantRequest) => plans.grant(request);
  const quote = (request: PlanQuoteRequest) => plans.quotePlan(request);
  const saveOpencode = (request: OperatorOpencodeApprovalRequest) =>
    plans.setOpencodeApproval(request);
  const withdrawOpencode = (reason: string) => plans.withdrawOpencodeApproval(reason);
  const switchSecret = (request: OperatorSecretModulesRequest) => plans.switchSecret(request);

  $effect.pre(() => {
    if (!import.meta.env.STORYBOOK && plans.secret) {
      untrack(() => {
        secretModulesChunk.ensure();
      });
    }
  });
</script>

<div class="grid gap-6" data-testid="operator-plans-tab">
  <section class="grid gap-4 rounded-lg border bg-card p-5" aria-labelledby="{uid}-title">
    <div class="grid gap-1">
      <h2 id="{uid}-title" class="text-base font-semibold">{m.operator_plans_title()}</h2>
      <p class="text-sm text-muted-foreground">{m.operator_plans_description()}</p>
    </div>

    <form class="flex flex-wrap items-end gap-3" onsubmit={read}>
      <div class="grid min-w-64 flex-1 gap-1.5">
        <Label for="{uid}-org">{m.operator_plans_org_label()}</Label>
        <Input
          id="{uid}-org"
          autocomplete="off"
          spellcheck={false}
          bind:value={() => orgId, editOrg}
          data-testid="operator-plans-org"
          class="font-mono roomy:h-touch roomy:text-base"
        />
      </div>
      <Button
        type="submit"
        class="roomy:min-h-touch"
        disabled={plans.loading}
        data-testid="operator-plans-read"
      >
        <SearchIcon class="size-4" aria-hidden="true" />
        <span>{m.operator_plans_load()}</span>
      </Button>
    </form>
    {#if problem || loadProblem}
      <p class="text-sm text-destructive" role="alert" data-testid="operator-plans-problem">
        {problem || loadProblem}
      </p>
    {:else if plans.loading}
      <p class="text-sm text-muted-foreground" role="status">{m.operator_loading()}</p>
    {/if}
  </section>

  {#if plans.plan}
    {@const plan = plans.plan}
    <section
      class="grid gap-4 rounded-lg border bg-card p-5"
      aria-labelledby="{uid}-plan-title"
      data-testid="operator-plan"
    >
      <div class="grid gap-1">
        <h2 id="{uid}-plan-title" class="flex flex-wrap items-center gap-2 text-base font-semibold">
          <span class="min-w-0 truncate">{plan.name}</span>
          <Badge variant="secondary" data-testid="operator-plan-tier-shown">
            {tierName(plan.tier)}
          </Badge>
          <Badge variant="outline" data-testid="operator-plan-billing-shown">
            {billingSummary(plan.billingMode, plan.licensedSeats, counts)}
          </Badge>
          {#if plan.alphaEarlyAdopter}
            <Badge variant="outline">{m.operator_plans_alpha()}</Badge>
          {/if}
        </h2>
        <p class="text-xs text-muted-foreground" data-testid="operator-plan-last-set">
          {plan.reason
            ? m.operator_plans_last_set({
                at: time(plan.grantedAt),
                by: plan.grantedBy ?? m.operator_none(),
                reason: plan.reason,
              })
            : m.operator_plans_never_set()}
        </p>
      </div>

      <div class="grid gap-2">
        <h3 class="text-sm font-medium">{m.operator_plans_effective()}</h3>
        <dl class="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-sm sm:grid-cols-2">
          {#each limits as [name, value] (name)}
            <div class="contents sm:flex sm:items-center sm:justify-between sm:gap-3">
              <dt class="text-muted-foreground">{name}</dt>
              <dd class="tabular-nums">{value}</dd>
            </div>
          {/each}
        </dl>
      </div>

      {#key plan.orgId}
        <PlanForm {plan} {grant} {quote} stepUpRevision={store.stepUpRevision} />
      {/key}
    </section>
  {/if}
  {#if plans.opencode}
    {#key plans.opencode.orgId}
      <OpencodeApprovalForm
        approval={plans.opencode}
        {locale}
        {timeZone}
        save={saveOpencode}
        withdraw={withdrawOpencode}
      />
    {/key}
  {/if}
  {#if !import.meta.env.STORYBOOK && plans.secret && secretModulesChunk.value}
    {@const SecretModules = secretModulesChunk.value}
    {#key plans.secret.orgId}
      <SecretModules modules={plans.secret} {switchSecret} />
    {/key}
  {:else if !import.meta.env.STORYBOOK && plans.secret && secretModulesChunk.failed}
    <div class="flex items-center gap-3 rounded-lg border bg-card p-5">
      <p class="min-w-0 flex-1 text-sm text-muted-foreground" role="alert">
        {m.app_problem_load()}
      </p>
      <Button
        variant="outline"
        class="roomy:min-h-touch"
        onclick={() => {
          secretModulesChunk.retry();
        }}
      >
        {m.app_retry()}
      </Button>
    </div>
  {/if}
</div>
