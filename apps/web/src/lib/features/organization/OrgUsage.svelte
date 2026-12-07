<!--
  The organization's plan and what it used, on the organization screen: the tier,
  orthogonal billing mode, visual meters for metered capabilities beside the limits,
  retention and included capabilities, an interactive API-driven seat/flat calculator
  with Auto-Snap, the 6-tier comparison table (strictly from the API tier rows), EDU
  self-service verification for eligible FREE organizations, and monthly reset time.
-->
<script lang="ts">
  import { onMount } from 'svelte';

  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { humanFileSize } from '$lib/logic/file-size.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import type { EntitlementsView, OrgUsage, TierEntitlements } from '$lib/state/plan-types.ts';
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

  import OrgPlanCalculator from './OrgPlanCalculator.svelte';

  interface Props {
    read: () => Promise<OrgUsage>;
    requestEdu?: (email: string) => Promise<void>;
  }

  let { read, requestEdu }: Props = $props();

  const uid = $props.id();
  let usage = $state.raw<OrgUsage | undefined>(undefined);
  let unread = $state(false);
  let eduEmail = $state('');
  let eduSending = $state(false);
  let eduSent = $state(false);
  let eduProblem = $state('');

  const locale = $derived(getLocale());
  const counts = $derived(new Intl.NumberFormat(locale));
  const times = $derived(
    new Intl.DateTimeFormat(locale, {
      year: 'numeric',
      month: 'short',
      day: 'numeric',
      hour: 'numeric',
      minute: '2-digit',
      timeZoneName: 'short',
    }),
  );

  async function load(): Promise<void> {
    unread = false;
    try {
      usage = await read();
    } catch {
      usage = undefined;
      unread = true;
    }
  }
  onMount(() => {
    void load();
  });

  function ofMost(used: number, most: number | null, format: (value: number) => string): string {
    return most === null
      ? `${format(used)} · ${limitText(most, format)}`
      : m.org_usage_of({ used: format(used), most: format(most) });
  }

  function percentOf(used: number, most: number | null): number | undefined {
    if (most === null) return undefined;
    if (most <= 0) return used > 0 ? 100 : 0;
    return Math.min(100, Math.round((used / most) * 100));
  }

  const count = (value: number): string => counts.format(value);
  const boolText = (allowed: boolean): string =>
    allowed ? m.org_usage_allowed() : m.org_usage_not_allowed();

  function perSeatText(row: TierEntitlements): string {
    if (row.perSeatBreakEvenSeats === null) return m.plan_billing_flat_only();
    return m.plan_billing_break_even({
      max: count(row.perSeatBreakEvenSeats - 1),
      breakEven: count(row.perSeatBreakEvenSeats),
    });
  }

  const meters = $derived.by(() => {
    if (!usage) return [];
    const { entitlements: most, usage: used } = usage;
    const names = CAPABILITY_NAMES;
    return [
      {
        key: 'members',
        name: names.maxMembers(),
        text: ofMost(used.members, most.maxMembers, count),
        percent: percentOf(used.members, most.maxMembers),
        over: most.maxMembers !== null && used.members >= most.maxMembers,
      },
      {
        key: 'storage',
        name: names.maxStorageBytes(),
        text: ofMost(used.storageBytes, most.maxStorageBytes, humanFileSize),
        percent: percentOf(used.storageBytes, most.maxStorageBytes),
        over: most.maxStorageBytes !== null && used.storageBytes >= most.maxStorageBytes,
      },
      {
        key: 'forms',
        name: names.formSubmissionsPerMonth(),
        text: ofMost(used.formSubmissions, most.formSubmissionsPerMonth, count),
        percent: percentOf(used.formSubmissions, most.formSubmissionsPerMonth),
        over:
          most.formSubmissionsPerMonth !== null &&
          used.formSubmissions >= most.formSubmissionsPerMonth,
      },
      {
        key: 'mail',
        name: names.workspaceMailPerMonth(),
        text: ofMost(used.workspaceMail, most.workspaceMailPerMonth, count),
        percent: percentOf(used.workspaceMail, most.workspaceMailPerMonth),
        over:
          most.workspaceMailPerMonth !== null && used.workspaceMail >= most.workspaceMailPerMonth,
      },
    ];
  });

  const staticCapabilities = $derived.by(() => {
    if (!usage) return [];
    const most = usage.entitlements;
    const names = CAPABILITY_NAMES;
    return [
      [names.maxFileBytes(), limitText(most.maxFileBytes, humanFileSize)],
      [names.trashRetentionDays(), retentionText(most.trashRetentionDays, counts)],
      [names.maxApiTokensPerMember(), limitText(most.maxApiTokensPerMember, count)],
      [names.maxOrgWebhooks(), limitText(most.maxOrgWebhooks, count)],
      [names.canUseBoardAutomations(), boolText(most.canUseBoardAutomations)],
      [names.canUseOrgWebhooks(), boolText(most.canUseOrgWebhooks)],
      [names.canRequireSso(), boolText(most.canRequireSso)],
      [names.canManageEnterprisePolicies(), boolText(most.canManageEnterprisePolicies)],
      [names.canHideFormBadge(), boolText(most.canHideFormBadge)],
      [names.canExportAuditLog(), boolText(most.canExportAuditLog)],
      [names.canSealRevisions(), boolText(most.canSealRevisions)],
      [names.canUseByokEmbeddings(), boolText(most.canUseByokEmbeddings)],
      [names.canUseHostedEmbeddings(), boolText(most.canUseHostedEmbeddings)],
      [names.canEnforcePrivateEmbeddings(), boolText(most.canEnforcePrivateEmbeddings)],
      [names.canUseHwpRag(), boolText(most.canUseHwpRag)],
      [names.canEditHwpStudio(), boolText(most.canEditHwpStudio)],
      [names.canIngestDoiArxiv(), boolText(most.canIngestDoiArxiv)],
      [names.canUseFsrs(), boolText(most.canUseFsrs)],
    ] as const;
  });

  const tierCapabilities = $derived.by(() => {
    const names = CAPABILITY_NAMES;
    return [
      [names.maxMembers(), (e: EntitlementsView) => limitText(e.maxMembers, count)],
      [
        names.maxStorageBytes(),
        (e: EntitlementsView) => limitText(e.maxStorageBytes, humanFileSize),
      ],
      [names.maxFileBytes(), (e: EntitlementsView) => limitText(e.maxFileBytes, humanFileSize)],
      [
        names.formSubmissionsPerMonth(),
        (e: EntitlementsView) => limitText(e.formSubmissionsPerMonth, count),
      ],
      [
        names.workspaceMailPerMonth(),
        (e: EntitlementsView) => limitText(e.workspaceMailPerMonth, count),
      ],
      [
        names.trashRetentionDays(),
        (e: EntitlementsView) => retentionText(e.trashRetentionDays, counts),
      ],
      [
        names.maxApiTokensPerMember(),
        (e: EntitlementsView) => limitText(e.maxApiTokensPerMember, count),
      ],
      [names.maxOrgWebhooks(), (e: EntitlementsView) => limitText(e.maxOrgWebhooks, count)],
      [names.canUseBoardAutomations(), (e: EntitlementsView) => boolText(e.canUseBoardAutomations)],
      [names.canUseOrgWebhooks(), (e: EntitlementsView) => boolText(e.canUseOrgWebhooks)],
      [names.canRequireSso(), (e: EntitlementsView) => boolText(e.canRequireSso)],
      [
        names.canManageEnterprisePolicies(),
        (e: EntitlementsView) => boolText(e.canManageEnterprisePolicies),
      ],
      [names.canHideFormBadge(), (e: EntitlementsView) => boolText(e.canHideFormBadge)],
      [names.canExportAuditLog(), (e: EntitlementsView) => boolText(e.canExportAuditLog)],
      [names.canSealRevisions(), (e: EntitlementsView) => boolText(e.canSealRevisions)],
      [names.canUseByokEmbeddings(), (e: EntitlementsView) => boolText(e.canUseByokEmbeddings)],
      [names.canUseHostedEmbeddings(), (e: EntitlementsView) => boolText(e.canUseHostedEmbeddings)],
      [
        names.canEnforcePrivateEmbeddings(),
        (e: EntitlementsView) => boolText(e.canEnforcePrivateEmbeddings),
      ],
      [names.canUseHwpRag(), (e: EntitlementsView) => boolText(e.canUseHwpRag)],
      [names.canEditHwpStudio(), (e: EntitlementsView) => boolText(e.canEditHwpStudio)],
      [names.canIngestDoiArxiv(), (e: EntitlementsView) => boolText(e.canIngestDoiArxiv)],
      [names.canUseFsrs(), (e: EntitlementsView) => boolText(e.canUseFsrs)],
    ] as const;
  });

  function eduProblemOf(error: unknown): string {
    if (!isBackendError(error)) return m.org_edu_err_failed();
    if (error.status === 400 || error.refusalAt('/email')) return m.org_edu_err_email();
    if (error.status === 403 && error.reason === 'email_unverified') {
      return m.org_edu_err_unverified();
    }
    if (error.reason === 'edu_not_eligible') return m.org_edu_err_not_eligible();
    if (error.reason === 'edu_limit_reached') return m.org_edu_err_limit();
    if (error.status === 409) return m.org_edu_err_mail_off();
    if (error.status === 429) return m.org_edu_err_rate_limited();
    return m.org_edu_err_failed();
  }

  async function submitEdu(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!requestEdu || eduSending) return;
    const address = eduEmail.trim();
    if (!address) {
      eduProblem = m.org_edu_err_email();
      return;
    }
    eduSending = true;
    eduSent = false;
    eduProblem = '';
    try {
      await requestEdu(address);
      eduSent = true;
      eduEmail = '';
    } catch (error) {
      eduProblem = eduProblemOf(error);
    } finally {
      eduSending = false;
    }
  }
</script>

<section class="flex flex-col gap-3" aria-labelledby="org-usage" data-testid="org-usage">
  <h2 id="org-usage" class="text-base font-semibold">{m.org_usage_title()}</h2>
  {#if unread}
    <div class="flex items-center gap-3">
      <p class="min-w-0 flex-1 text-sm" role="alert">{m.org_usage_failed()}</p>
      <Button variant="outline" class="roomy:min-h-touch" onclick={() => void load()}>
        {m.app_retry()}
      </Button>
    </div>
  {:else if usage}
    <div class="flex flex-wrap items-center gap-2">
      <p class="text-sm" data-testid="org-usage-tier">
        {m.org_usage_tier({ tier: tierName(usage.tier) })}
      </p>
      <Badge variant="outline" data-testid="org-usage-billing">
        {billingSummary(usage.billingMode, usage.licensedSeats, counts)}
      </Badge>
    </div>
    {#if !usage.enforced}
      <p class="text-sm text-muted-foreground" data-testid="org-usage-not-enforced">
        {m.org_usage_not_enforced()}
      </p>
    {/if}

    <div class="grid gap-3 rounded-md border p-3">
      {#each meters as meter (meter.key)}
        <div class="flex flex-col gap-1" data-testid="org-usage-meter-{meter.key}">
          <div class="flex items-baseline justify-between gap-2 text-sm">
            <span class="text-muted-foreground">{meter.name}</span>
            <span class="tabular-nums">{meter.text}</span>
          </div>
          {#if meter.percent !== undefined}
            <div
              role="progressbar"
              aria-label={meter.name}
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={meter.percent}
              aria-valuetext={meter.text}
              class="h-1.5 w-full overflow-hidden rounded-full bg-muted"
            >
              <div
                class={[
                  'h-full rounded-full transition-[width] duration-200 motion-reduce:transition-none',
                  meter.over ? 'bg-destructive' : 'bg-primary',
                ]}
                style:width="{meter.percent}%"
              ></div>
            </div>
          {/if}
        </div>
      {/each}

      <dl class="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 border-t pt-2 text-sm">
        {#each staticCapabilities as [name, value] (name)}
          <dt class="text-muted-foreground">{name}</dt>
          <dd class="tabular-nums">{value}</dd>
        {/each}
      </dl>
    </div>

    <p class="text-xs text-muted-foreground" data-testid="org-usage-resets">
      {m.org_usage_resets({ at: times.format(usage.resetsAt) })}
    </p>

    {#if usage.tier === 'edu' && usage.eduVerifiedAt}
      <p class="text-xs text-muted-foreground" data-testid="org-edu-verified">
        {m.org_edu_verified_at({ at: times.format(usage.eduVerifiedAt) })}
      </p>
    {:else if usage.canRequestEdu && requestEdu}
      <form
        class="grid gap-2 rounded-md border p-3"
        onsubmit={submitEdu}
        data-testid="org-edu-form"
      >
        <h3 class="text-sm font-medium">{m.org_edu_title()}</h3>
        <p class="text-xs text-muted-foreground">{m.org_edu_lead()}</p>
        <div class="flex flex-wrap items-end gap-2">
          <div class="grid min-w-0 flex-1 gap-1">
            <Label for="{uid}-edu-email">{m.org_edu_email_label()}</Label>
            <Input
              id="{uid}-edu-email"
              type="email"
              autocomplete="email"
              placeholder={m.org_edu_email_placeholder()}
              bind:value={eduEmail}
              disabled={eduSending}
              class="text-base md:text-sm roomy:h-touch"
              data-testid="org-edu-email"
            />
          </div>
          <Button
            type="submit"
            variant="outline"
            class="roomy:min-h-touch"
            disabled={eduSending}
            data-testid="org-edu-submit"
          >
            {eduSending ? m.org_edu_sending() : m.org_edu_submit()}
          </Button>
        </div>
        {#if eduProblem}
          <p class="text-xs text-destructive" role="alert" data-testid="org-edu-problem">
            {eduProblem}
          </p>
        {:else if eduSent}
          <p class="text-xs" role="status" data-testid="org-edu-sent">{m.org_edu_sent()}</p>
        {/if}
      </form>
    {/if}

    {#if usage.tiers.length > 0}
      <OrgPlanCalculator
        tiers={usage.tiers}
        initialTier={usage.tier}
        initialBillingMode={usage.billingMode}
        initialSeats={usage.licensedSeats}
        {locale}
      />

      <div class="grid gap-2" data-testid="org-usage-tiers">
        <h3 class="text-sm font-medium">{m.org_usage_tiers_title()}</h3>
        <div class="overflow-x-auto rounded-md border" style="-webkit-overflow-scrolling: touch">
          <table class="w-full border-collapse text-left text-xs">
            <thead class="border-b bg-muted/50 text-muted-foreground">
              <tr>
                <th class="px-3 py-2 font-medium">{m.org_usage_tier_capability()}</th>
                {#each usage.tiers as row (row.tier)}
                  <th class="px-3 py-2 font-medium whitespace-nowrap">
                    <span>{tierName(row.tier)}</span>
                    {#if row.tier === usage.tier}
                      <Badge variant="secondary" class="ml-1">
                        {m.org_usage_tier_current()}
                      </Badge>
                    {/if}
                  </th>
                {/each}
              </tr>
            </thead>
            <tbody class="divide-y">
              <tr>
                <td class="px-3 py-2 text-muted-foreground">{m.org_usage_per_seat_row()}</td>
                {#each usage.tiers as row (row.tier)}
                  <td class="px-3 py-2 whitespace-nowrap tabular-nums">{perSeatText(row)}</td>
                {/each}
              </tr>
              {#each tierCapabilities as [label, format] (label)}
                <tr>
                  <td class="px-3 py-2 text-muted-foreground">{label}</td>
                  {#each usage.tiers as row (row.tier)}
                    <td class="px-3 py-2 whitespace-nowrap tabular-nums">
                      {format(row.entitlements)}
                    </td>
                  {/each}
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      </div>
    {/if}
  {:else}
    <p class="text-sm text-muted-foreground" role="status">{m.app_loading()}</p>
  {/if}
</section>
