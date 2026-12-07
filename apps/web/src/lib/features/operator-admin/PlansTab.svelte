<!--
  Tab 6 of `/admin`: the plans of the shared organizations. The operator names an
  organization by its ID (Subject rights lists a user's organizations with theirs),
  reads its plan, what the plan lets it use, and who set it last, when and why, and
  sets another with a reason, which the server records in `operator_audit_log`. No
  payment is asked or told here: a plan is set by hand.
-->
<script lang="ts">
  import SearchIcon from '@lucide/svelte/icons/search';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { humanFileSize } from '$lib/logic/file-size.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
  import type { EntitlementGrantRequest } from '$lib/state/plan-types.ts';
  import { Badge } from '$lib/ui/badge/index.js';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  import { CAPABILITY_NAMES, limitText, tierName } from '$lib/state/plan-words.ts';
  import { formatOperatorTimestamp, operatorErrorMessage } from './operator-export.ts';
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

  /** What the plan shown lets its organization use, each limit by its name. */
  const limits = $derived.by(() => {
    const view = plans.plan?.entitlements;
    if (!view) return [];
    const count = (value: number) => counts.format(value);
    const names = CAPABILITY_NAMES;
    return [
      [names.maxMembers(), limitText(view.maxMembers, count)],
      [names.maxStorageBytes(), limitText(view.maxStorageBytes, humanFileSize)],
      [names.maxFileBytes(), limitText(view.maxFileBytes, humanFileSize)],
      [names.formSubmissionsPerMonth(), limitText(view.formSubmissionsPerMonth, count)],
      [names.workspaceMailPerMonth(), limitText(view.workspaceMailPerMonth, count)],
      [names.maxApiTokensPerMember(), limitText(view.maxApiTokensPerMember, count)],
      [names.maxOrgWebhooks(), limitText(view.maxOrgWebhooks, count)],
      [
        names.canRequireSso(),
        view.canRequireSso ? m.operator_plans_sso_yes() : m.operator_plans_sso_no(),
      ],
      [
        names.canHideFormBadge(),
        view.canHideFormBadge ? m.operator_plans_sso_yes() : m.operator_plans_sso_no(),
      ],
      [
        names.canExportAuditLog(),
        view.canExportAuditLog ? m.operator_plans_sso_yes() : m.operator_plans_sso_no(),
      ],
      [
        names.canEditHwpStudio(),
        view.canEditHwpStudio ? m.operator_plans_sso_yes() : m.operator_plans_sso_no(),
      ],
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
        <dl class="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-sm">
          {#each limits as [name, value] (name)}
            <dt class="text-muted-foreground">{name}</dt>
            <dd class="tabular-nums">{value}</dd>
          {/each}
        </dl>
      </div>

      {#key plan.orgId}
        <PlanForm {plan} {grant} />
      {/key}
    </section>
  {/if}
</div>
