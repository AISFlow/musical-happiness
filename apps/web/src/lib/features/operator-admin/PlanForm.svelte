<!--
  The form that sets an organization's plan in the plans tab of `/admin`: all 6 tiers,
  orthogonal billing mode (`flat` | `per_seat`) with server-quoted Auto-Snap normalization,
  server-owned tier eligibility flags (`supportsPerSeat`, `allowsAlphaEarlyAdopter`),
  capability overrides, and required audit reason.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { parsePositiveSeats } from '$lib/logic/plan-billing.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import {
    BILLING_MODES,
    NO_OVERRIDES,
    TIERS,
    type BillingMode,
    type EntitlementGrantRequest,
    type EntitlementOverrides,
    type OperatorOrgEntitlements,
    type PlanQuote,
    type PlanQuoteRequest,
    type Tier,
  } from '$lib/state/plan-types.ts';
  import { billingModeName, CAPABILITY_NAMES, tierName } from '$lib/state/plan-words.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';
  import { Switch } from '$lib/ui/switch/index.js';

  import { operatorErrorMessage } from './operator-export.ts';

  interface Props {
    plan: OperatorOrgEntitlements;
    grant: (request: EntitlementGrantRequest) => Promise<OperatorOrgEntitlements | undefined>;
    quote?: (request: PlanQuoteRequest) => Promise<PlanQuote | undefined>;
  }

  let { plan, grant, quote }: Props = $props();

  const uid = $props.id();

  /** The most characters of a reason, as the server takes them. */
  const REASON_MAX = 500;

  const NUMBERS = [
    ['maxMembers', CAPABILITY_NAMES.maxMembers],
    ['maxStorageBytes', m.operator_plans_cap_storage],
    ['maxFileBytes', m.operator_plans_cap_file],
    ['formSubmissionsPerMonth', m.operator_plans_cap_forms],
    ['workspaceMailPerMonth', m.operator_plans_cap_mail],
    ['trashRetentionDays', m.operator_plans_cap_trash_retention],
    ['maxApiTokensPerMember', CAPABILITY_NAMES.maxApiTokensPerMember],
    ['maxOrgWebhooks', CAPABILITY_NAMES.maxOrgWebhooks],
  ] as const;
  type NumberKey = (typeof NUMBERS)[number][0];
  type FlagChoice = 'tier' | 'yes' | 'no';

  const FLAGS = [
    ['canRequireSso', 'sso', CAPABILITY_NAMES.canRequireSso],
    ['canHideFormBadge', 'hideFormBadge', CAPABILITY_NAMES.canHideFormBadge],
    ['canExportAuditLog', 'exportAuditLog', CAPABILITY_NAMES.canExportAuditLog],
    ['canUseBoardAutomations', 'boardAutomations', CAPABILITY_NAMES.canUseBoardAutomations],
    ['canUseOrgWebhooks', 'orgWebhooksFlag', CAPABILITY_NAMES.canUseOrgWebhooks],
    [
      'canManageEnterprisePolicies',
      'enterprisePolicies',
      CAPABILITY_NAMES.canManageEnterprisePolicies,
    ],
    ['canUseByokEmbeddings', 'byokEmbeddings', CAPABILITY_NAMES.canUseByokEmbeddings],
    ['canUseHostedEmbeddings', 'hostedEmbeddings', CAPABILITY_NAMES.canUseHostedEmbeddings],
    [
      'canEnforcePrivateEmbeddings',
      'privateEmbeddings',
      CAPABILITY_NAMES.canEnforcePrivateEmbeddings,
    ],
    ['canUseHwpRag', 'hwpRag', CAPABILITY_NAMES.canUseHwpRag],
    ['canEditHwpStudio', 'hwpStudio', CAPABILITY_NAMES.canEditHwpStudio],
    ['canIngestDoiArxiv', 'doiArxiv', CAPABILITY_NAMES.canIngestDoiArxiv],
    ['canUseFsrs', 'fsrs', CAPABILITY_NAMES.canUseFsrs],
    ['canSealRevisions', 'sealRevisions', CAPABILITY_NAMES.canSealRevisions],
  ] as const;
  type FlagKey = (typeof FLAGS)[number][0];

  const choiceOf = (value: boolean | null): FlagChoice =>
    value === null ? 'tier' : value ? 'yes' : 'no';

  const initial = untrack(() => plan);
  let tier = $state<Tier>(initial.tier);
  let billingMode = $state<BillingMode>(initial.billingMode);
  let licensedSeatsText = $state(initial.licensedSeats?.toString() ?? '');
  let snappedNotice = $state('');
  let alpha = $state(initial.alphaEarlyAdopter);
  const numbers = $state(
    Object.fromEntries(
      NUMBERS.map(([key]) => [key, initial.overrides[key]?.toString() ?? '']),
    ) as Record<NumberKey, string>,
  );
  const flags = $state(
    Object.fromEntries(FLAGS.map(([key]) => [key, choiceOf(initial.overrides[key])])) as Record<
      FlagKey,
      FlagChoice
    >,
  );
  let reason = $state('');
  let working = $state(false);
  let problem = $state('');
  let saved = $state(false);
  let quoteSeq = 0;

  $effect(() => () => {
    quoteSeq += 1;
  });

  const tierRow = $derived(plan.tiers.find((row) => row.tier === tier));
  const perSeatAllowed = $derived(tierRow?.supportsPerSeat ?? false);

  function applyServerQuote(targetTier: Tier, mode: BillingMode, seatsRaw: string): void {
    const row = plan.tiers.find((each) => each.tier === targetTier);
    if (!row?.supportsPerSeat || mode === 'flat') {
      quoteSeq += 1;
      billingMode = 'flat';
      licensedSeatsText = '';
      snappedNotice = '';
      return;
    }
    const parsed = parsePositiveSeats(seatsRaw);
    if (parsed === null || !quote) {
      quoteSeq += 1;
      billingMode = 'per_seat';
      snappedNotice = '';
      return;
    }
    const seq = ++quoteSeq;
    void quote({ tier: targetTier, billingMode: 'per_seat', seats: parsed }).then(
      (quoted) => {
        if (seq !== quoteSeq || !quoted) return;
        if (quoted.snappedToFlat && quoted.breakEvenSeats !== null) {
          billingMode = 'flat';
          licensedSeatsText = '';
          snappedNotice = m.plan_auto_snap_notice({
            tier: tierName(targetTier),
            breakEven: String(quoted.breakEvenSeats),
          });
        } else {
          billingMode = quoted.billingMode;
          snappedNotice = '';
        }
      },
      (error: unknown) => {
        if (seq !== quoteSeq) return;
        problem = problemOf(error);
      },
    );
  }

  function onTierChange(nextTier: Tier): void {
    tier = nextTier;
    const row = plan.tiers.find((each) => each.tier === nextTier);
    if (alpha && !row?.allowsAlphaEarlyAdopter) {
      alpha = false;
    }
    if (!row?.supportsPerSeat) {
      quoteSeq += 1;
      billingMode = 'flat';
      licensedSeatsText = '';
      snappedNotice = '';
      return;
    }
    if (billingMode === 'per_seat') {
      applyServerQuote(nextTier, 'per_seat', licensedSeatsText);
    } else {
      snappedNotice = '';
    }
  }

  function onAlphaChange(checked: boolean): void {
    alpha = checked;
    if (checked && !tierRow?.allowsAlphaEarlyAdopter) {
      const preferred =
        plan.tiers.find((row) => row.tier === 'team' && row.allowsAlphaEarlyAdopter)?.tier ??
        plan.tiers.find((row) => row.allowsAlphaEarlyAdopter)?.tier;
      if (preferred) tier = preferred;
      snappedNotice = '';
    }
  }

  function onBillingModeChange(nextMode: BillingMode): void {
    if (!perSeatAllowed) {
      quoteSeq += 1;
      billingMode = 'flat';
      licensedSeatsText = '';
      snappedNotice = '';
      return;
    }
    if (nextMode === 'per_seat') {
      if (licensedSeatsText.trim() === '') licensedSeatsText = '1';
      billingMode = 'per_seat';
      applyServerQuote(tier, 'per_seat', licensedSeatsText);
    } else {
      quoteSeq += 1;
      billingMode = 'flat';
      licensedSeatsText = '';
      snappedNotice = '';
    }
  }

  function onSeatsInput(value: string): void {
    licensedSeatsText = value;
    if (billingMode === 'per_seat') {
      applyServerQuote(tier, 'per_seat', value);
    }
  }

  /** The overrides the form holds; undefined if one is no whole number it may be. */
  function overridesOf(): EntitlementOverrides | undefined {
    const overrides: EntitlementOverrides = { ...NO_OVERRIDES };
    for (const [key] of NUMBERS) {
      const text = numbers[key].trim();
      if (text === '') continue;
      const value = Number(text);
      if (!/^\d+$/.test(text) || !Number.isSafeInteger(value)) return undefined;
      if ((key === 'maxMembers' || key === 'trashRetentionDays') && value < 1) return undefined;
      overrides[key] = value;
    }
    for (const [key] of FLAGS) {
      const choice = flags[key];
      overrides[key] = choice === 'tier' ? null : choice === 'yes';
    }
    return overrides;
  }

  function problemOf(error: unknown): string {
    if (isBackendError(error) && error.status === 400) {
      if (error.refusalAt('/alphaEarlyAdopter')) return m.operator_plans_alpha_team();
      if (error.refusalAt('/licensedSeats') || error.refusalAt('/seats')) {
        return m.operator_plans_seats_invalid();
      }
      if (error.refusalAt('/billingMode')) return m.operator_plans_invalid();
      const refusal = error.refusalAt('/reason');
      if (refusal) {
        return refusal.reason === 'required'
          ? m.operator_reason_required()
          : m.operator_err_validation();
      }
      return m.operator_plans_invalid();
    }
    return operatorErrorMessage(error);
  }

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (working) return;
    saved = false;
    const overrides = overridesOf();
    if (!overrides) {
      problem = m.operator_plans_invalid();
      return;
    }
    const requestedMode: BillingMode = perSeatAllowed ? billingMode : 'flat';
    let seats: number | null = null;
    if (requestedMode === 'per_seat') {
      seats = parsePositiveSeats(licensedSeatsText);
      if (seats === null) {
        problem = m.operator_plans_seats_invalid();
        document.getElementById(`${uid}-seats`)?.focus();
        return;
      }
    }
    if (reason.trim() === '') {
      problem = m.operator_reason_required();
      document.getElementById(`${uid}-reason`)?.focus();
      return;
    }
    working = true;
    problem = '';
    try {
      const request: EntitlementGrantRequest = {
        tier,
        billingMode: requestedMode,
        licensedSeats: requestedMode === 'per_seat' ? seats : null,
        alphaEarlyAdopter: alpha,
        overrides,
        reason: reason.trim(),
      };
      const set = await grant(request);
      if (set) {
        const snapped = requestedMode === 'per_seat' && set.billingMode === 'flat';
        tier = set.tier;
        billingMode = set.billingMode;
        licensedSeatsText = set.licensedSeats?.toString() ?? '';
        alpha = set.alphaEarlyAdopter;
        const nextRow = set.tiers.find((row) => row.tier === set.tier);
        if (
          snapped &&
          nextRow?.perSeatBreakEvenSeats !== null &&
          nextRow?.perSeatBreakEvenSeats !== undefined
        ) {
          snappedNotice = m.plan_auto_snap_notice({
            tier: tierName(set.tier),
            breakEven: String(nextRow.perSeatBreakEvenSeats),
          });
        }
        saved = true;
        reason = '';
      }
    } catch (error) {
      problem = problemOf(error);
    } finally {
      working = false;
    }
  }
</script>

<form class="grid gap-4" onsubmit={save} data-testid="operator-plan-form">
  <div class="grid items-end gap-3 sm:grid-cols-2">
    <div class="grid gap-1.5">
      <Label for="{uid}-tier">{m.operator_plans_tier_label()}</Label>
      <select
        id="{uid}-tier"
        class="h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:opacity-50 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
        value={tier}
        disabled={working}
        data-testid="operator-plan-tier"
        onchange={(event) => {
          onTierChange(event.currentTarget.value as Tier);
        }}
      >
        {#each TIERS as each (each)}
          {@const row = plan.tiers.find((item) => item.tier === each)}
          <option value={each} disabled={alpha && !(row?.allowsAlphaEarlyAdopter ?? false)}>
            {tierName(each)}
          </option>
        {/each}
      </select>
    </div>
    <label class="flex items-center gap-2 text-sm roomy:min-h-touch">
      <Switch
        checked={alpha}
        onCheckedChange={onAlphaChange}
        disabled={working}
        data-testid="operator-plan-alpha"
      />
      <span>{m.operator_plans_alpha()}</span>
    </label>
  </div>

  <div class="grid items-end gap-3 sm:grid-cols-2">
    <div class="grid gap-1.5">
      <Label for="{uid}-billing">{m.operator_plans_billing_label()}</Label>
      <select
        id="{uid}-billing"
        class="h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:opacity-50 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
        value={billingMode}
        disabled={!perSeatAllowed || working}
        data-testid="operator-plan-billing-mode"
        onchange={(event) => {
          onBillingModeChange(event.currentTarget.value as BillingMode);
        }}
      >
        {#each BILLING_MODES as mode (mode)}
          <option value={mode} disabled={mode === 'per_seat' && !perSeatAllowed}>
            {billingModeName(mode)}
          </option>
        {/each}
      </select>
    </div>

    {#if perSeatAllowed && billingMode === 'per_seat'}
      <div class="grid gap-1.5">
        <Label for="{uid}-seats">{m.operator_plans_seats_label()}</Label>
        <Input
          id="{uid}-seats"
          inputmode="numeric"
          autocomplete="off"
          bind:value={() => licensedSeatsText, onSeatsInput}
          disabled={working}
          data-testid="operator-plan-licensed-seats"
          class="roomy:h-touch roomy:text-base"
        />
      </div>
    {:else if perSeatAllowed && tierRow?.perSeatBreakEvenSeats !== null && tierRow?.perSeatBreakEvenSeats !== undefined}
      <p class="text-xs text-muted-foreground">
        {m.plan_billing_break_even({
          max: String(tierRow.perSeatBreakEvenSeats - 1),
          breakEven: String(tierRow.perSeatBreakEvenSeats),
        })}
      </p>
    {:else}
      <p class="text-xs text-muted-foreground">{m.plan_billing_flat_only()}</p>
    {/if}
  </div>

  {#if snappedNotice}
    <p
      class="rounded-md border border-primary/30 bg-primary/10 px-3 py-2 text-xs text-foreground"
      role="status"
      data-testid="operator-plan-auto-snap"
    >
      {snappedNotice}
    </p>
  {/if}

  <fieldset class="grid gap-3">
    <legend class="text-sm font-medium">{m.operator_plans_overrides()}</legend>
    <p class="text-xs text-muted-foreground">{m.operator_plans_overrides_hint()}</p>
    <div class="grid gap-3 sm:grid-cols-2">
      {#each NUMBERS as [key, label] (key)}
        <div class="grid gap-1.5">
          <Label for="{uid}-{key}">{label()}</Label>
          <Input
            id="{uid}-{key}"
            inputmode="numeric"
            autocomplete="off"
            bind:value={numbers[key]}
            disabled={working}
            data-testid="operator-plan-{key}"
            class="roomy:h-touch roomy:text-base"
          />
        </div>
      {/each}
    </div>
    <details class="rounded-md border p-3">
      <summary class="cursor-pointer text-xs font-medium text-muted-foreground">
        {m.operator_plans_feature_overrides()}
      </summary>
      <div class="mt-3 grid gap-3 sm:grid-cols-2">
        {#each FLAGS as [key, testSuffix, label] (key)}
          <div class="grid gap-1.5">
            <Label for="{uid}-{key}">{label()}</Label>
            <select
              id="{uid}-{key}"
              class="h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
              value={flags[key]}
              disabled={working}
              data-testid="operator-plan-{testSuffix}"
              onchange={(event) => {
                flags[key] = event.currentTarget.value as FlagChoice;
              }}
            >
              <option value="tier">{m.operator_plans_sso_tier()}</option>
              <option value="yes">{m.operator_plans_sso_yes()}</option>
              <option value="no">{m.operator_plans_sso_no()}</option>
            </select>
          </div>
        {/each}
      </div>
    </details>
  </fieldset>

  <div class="grid gap-1.5">
    <Label for="{uid}-reason">{m.operator_reason_label()}</Label>
    <Input
      id="{uid}-reason"
      bind:value={reason}
      maxlength={REASON_MAX}
      disabled={working}
      placeholder={m.operator_plans_reason_placeholder()}
      data-testid="operator-plan-reason"
      class="roomy:h-touch roomy:text-base"
    />
  </div>

  <div class="flex flex-wrap items-center gap-2">
    <Button
      type="submit"
      class="roomy:min-h-touch"
      disabled={working}
      data-testid="operator-plan-save"
    >
      {working ? m.operator_working() : m.operator_plans_save()}
    </Button>
    {#if problem}
      <p class="text-sm text-destructive" role="alert" data-testid="operator-plan-problem">
        {problem}
      </p>
    {:else if saved}
      <p class="text-sm" role="status" data-testid="operator-plan-saved">
        {m.operator_plans_saved()}
      </p>
    {/if}
  </div>
</form>
