<!--
  The form that sets an organization's plan, in the plans tab of `/admin`: the tier, the
  alpha's toggle (which puts it on TEAM), an override of each limit (empty keeps the
  tier's) and of whether it may require single sign-on, and the reason, which the
  server records. It starts from the plan it is made with; another organization makes
  another form.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isBackendError } from '$lib/state/backend.ts';
  import {
    NO_OVERRIDES,
    TIERS,
    type EntitlementGrantRequest,
    type EntitlementOverrides,
    type OperatorOrgEntitlements,
    type Tier,
  } from '$lib/state/plan-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';
  import { Switch } from '$lib/ui/switch/index.js';

  import { CAPABILITY_NAMES, tierName } from '$lib/state/plan-words.ts';
  import { operatorErrorMessage } from './operator-export.ts';

  interface Props {
    plan: OperatorOrgEntitlements;
    grant: (request: EntitlementGrantRequest) => Promise<OperatorOrgEntitlements | undefined>;
  }

  let { plan, grant }: Props = $props();

  const uid = $props.id();

  /** The most characters of a reason, as the server takes them. */
  const REASON_MAX = 500;

  // The bytes are typed as bytes, and the monthly counts are the month's caps.
  const NUMBERS = [
    ['maxMembers', CAPABILITY_NAMES.maxMembers],
    ['maxStorageBytes', m.operator_plans_cap_storage],
    ['maxFileBytes', m.operator_plans_cap_file],
    ['formSubmissionsPerMonth', m.operator_plans_cap_forms],
    ['workspaceMailPerMonth', m.operator_plans_cap_mail],
    ['maxApiTokensPerMember', CAPABILITY_NAMES.maxApiTokensPerMember],
  ] as const;
  type NumberKey = (typeof NUMBERS)[number][0];
  type BoolChoice = 'tier' | 'yes' | 'no';

  // The form starts from the plan it was made with, and is the operator's from then on.
  const initial = untrack(() => plan);
  let tier = $state<Tier>(initial.tier);
  let alpha = $state(initial.alphaEarlyAdopter);
  const numbers = $state(
    Object.fromEntries(
      NUMBERS.map(([key]) => [key, initial.overrides[key]?.toString() ?? '']),
    ) as Record<NumberKey, string>,
  );
  const choiceOf = (value: boolean | null): BoolChoice =>
    value === null ? 'tier' : value ? 'yes' : 'no';
  let sso = $state<BoolChoice>(choiceOf(initial.overrides.canRequireSso));
  let hwpStudio = $state<BoolChoice>(choiceOf(initial.overrides.canEditHwpStudio));
  // No endpoint is bounded by the webhooks of a plan yet: the form keeps what is set.
  let webhooks = initial.overrides.maxOrgWebhooks;
  let reason = $state('');
  let working = $state(false);
  let problem = $state('');
  let saved = $state(false);

  /** The overrides the form holds; undefined if one is no whole number it may be. */
  function overridesOf(): EntitlementOverrides | undefined {
    const overrides: EntitlementOverrides = { ...NO_OVERRIDES, maxOrgWebhooks: webhooks };
    for (const [key] of NUMBERS) {
      const text = numbers[key].trim();
      if (text === '') continue;
      const value = Number(text);
      if (!/^\d+$/.test(text) || !Number.isSafeInteger(value)) return undefined;
      if (key === 'maxMembers' && value < 1) return undefined;
      overrides[key] = value;
    }
    overrides.canRequireSso = sso === 'tier' ? null : sso === 'yes';
    overrides.canEditHwpStudio = hwpStudio === 'tier' ? null : hwpStudio === 'yes';
    return overrides;
  }

  function problemOf(error: unknown): string {
    if (isBackendError(error) && error.status === 400) {
      if (error.refusalAt('/alphaEarlyAdopter')) return m.operator_plans_alpha_team();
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
    if (reason.trim() === '') {
      problem = m.operator_reason_required();
      document.getElementById(`${uid}-reason`)?.focus();
      return;
    }
    working = true;
    problem = '';
    try {
      const request = { tier: alpha ? 'team' : tier, alphaEarlyAdopter: alpha, overrides };
      const set = await grant({ ...request, reason: reason.trim() });
      if (set) {
        // The form goes on from the plan set: the alpha's TEAM is the tier once the
        // alpha is turned off.
        tier = set.tier;
        alpha = set.alphaEarlyAdopter;
        webhooks = set.overrides.maxOrgWebhooks;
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
        value={alpha ? 'team' : tier}
        disabled={alpha || working}
        data-testid="operator-plan-tier"
        onchange={(event) => {
          tier = event.currentTarget.value as Tier;
        }}
      >
        {#each TIERS as each (each)}
          <option value={each}>{tierName(each)}</option>
        {/each}
      </select>
    </div>
    <label class="flex items-center gap-2 text-sm roomy:min-h-touch">
      <Switch bind:checked={alpha} disabled={working} data-testid="operator-plan-alpha" />
      <span>{m.operator_plans_alpha()}</span>
    </label>
  </div>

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
      <div class="grid gap-1.5">
        <Label for="{uid}-sso">{CAPABILITY_NAMES.canRequireSso()}</Label>
        <select
          id="{uid}-sso"
          class="h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
          value={sso}
          disabled={working}
          data-testid="operator-plan-sso"
          onchange={(event) => {
            sso = event.currentTarget.value as BoolChoice;
          }}
        >
          <option value="tier">{m.operator_plans_sso_tier()}</option>
          <option value="yes">{m.operator_plans_sso_yes()}</option>
          <option value="no">{m.operator_plans_sso_no()}</option>
        </select>
      </div>
      <div class="grid gap-1.5">
        <Label for="{uid}-hwp-studio">{CAPABILITY_NAMES.canEditHwpStudio()}</Label>
        <select
          id="{uid}-hwp-studio"
          class="h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
          value={hwpStudio}
          disabled={working}
          data-testid="operator-plan-hwp-studio"
          onchange={(event) => {
            hwpStudio = event.currentTarget.value as BoolChoice;
          }}
        >
          <option value="tier">{m.operator_plans_sso_tier()}</option>
          <option value="yes">{m.operator_plans_sso_yes()}</option>
          <option value="no">{m.operator_plans_sso_no()}</option>
        </select>
      </div>
    </div>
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
