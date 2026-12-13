<!--
  Interactive 6-tier + orthogonal billing mode (`flat` | `per_seat`) calculator on the
  organization settings screen. Driven strictly by the server quote endpoint
  (`POST /org/{orgId}/plan-quote`) and server-owned per-tier flags (`supportsPerSeat`);
  zero Auto-Snap or per-seat pool math runs in the browser.
-->
<script lang="ts">
  import { onDestroy, onMount, untrack } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { humanFileSize } from '$lib/logic/file-size.ts';
  import { parsePositiveSeats } from '$lib/logic/plan-billing.ts';
  import {
    BILLING_MODES,
    type BillingMode,
    type PlanQuote,
    type PlanQuoteRequest,
    type Tier,
    type TierEntitlements,
  } from '$lib/state/plan-types.ts';
  import {
    billingModeName,
    CAPABILITY_NAMES,
    limitText,
    retentionText,
    tierName,
  } from '$lib/state/plan-words.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';

  interface Props {
    tiers: TierEntitlements[];
    initialTier: Tier;
    initialBillingMode: BillingMode;
    initialSeats: number | null;
    locale: string;
    quote: (request: PlanQuoteRequest) => Promise<PlanQuote>;
  }

  let { tiers, initialTier, initialBillingMode, initialSeats, locale, quote }: Props = $props();

  const uid = $props.id();
  const counts = $derived(new Intl.NumberFormat(locale));
  const count = (value: number): string => counts.format(value);

  const init = untrack(() => ({
    tier: initialTier,
    mode: initialBillingMode,
    seats: initialSeats,
  }));
  const SEATS_DEBOUNCE_MS = 200;

  let selectedTier = $state<Tier>(init.tier);
  let billingMode = $state<BillingMode>(init.mode);
  let seatsInput = $state(init.seats?.toString() ?? '1');
  let snappedNotice = $state('');
  let activeQuote = $state.raw<PlanQuote | undefined>(undefined);
  let quoteFailed = $state(false);
  let quoteSeq = 0;
  let seatsTimer: ReturnType<typeof setTimeout> | undefined = undefined;

  function clearSeatsTimer(): void {
    if (seatsTimer !== undefined) {
      clearTimeout(seatsTimer);
      seatsTimer = undefined;
    }
  }

  onDestroy(() => {
    clearSeatsTimer();
    quoteSeq += 1;
  });

  const selectedRow = $derived(tiers.find((row) => row.tier === selectedTier) ?? tiers[0]);
  const perSeatAllowed = $derived(selectedRow?.supportsPerSeat ?? false);
  const parsedSeats = $derived(parsePositiveSeats(seatsInput));
  const seatsInvalid = $derived(
    perSeatAllowed && billingMode === 'per_seat' && parsedSeats === null,
  );

  function fetchQuote(tier: Tier, mode: BillingMode, rawSeats: string): void {
    clearSeatsTimer();
    const row = tiers.find((each) => each.tier === tier);
    const effectiveMode: BillingMode = row?.supportsPerSeat ? mode : 'flat';
    const seats = effectiveMode === 'per_seat' ? parsePositiveSeats(rawSeats) : null;
    activeQuote = undefined;
    quoteFailed = false;
    snappedNotice = '';
    if (effectiveMode === 'per_seat' && seats === null) {
      quoteSeq += 1;
      return;
    }
    const seq = ++quoteSeq;
    const request: PlanQuoteRequest =
      effectiveMode === 'per_seat'
        ? { tier, billingMode: 'per_seat', seats }
        : { tier, billingMode: 'flat' };
    void quote(request).then(
      (result) => {
        if (seq !== quoteSeq) return;
        activeQuote = result;
        quoteFailed = false;
        if (result.snappedToFlat && result.breakEvenSeats !== null) {
          billingMode = 'flat';
          seatsInput = '1';
          snappedNotice = m.plan_auto_snap_notice({
            tier: tierName(tier),
            breakEven: String(result.breakEvenSeats),
          });
        } else {
          billingMode = result.billingMode;
          snappedNotice = '';
        }
      },
      () => {
        if (seq !== quoteSeq) return;
        activeQuote = undefined;
        quoteFailed = true;
        snappedNotice = '';
      },
    );
  }

  onMount(() => {
    fetchQuote(selectedTier, billingMode, seatsInput);
  });

  function onTierChange(nextTier: Tier): void {
    selectedTier = nextTier;
    const nextRow = tiers.find((row) => row.tier === nextTier);
    if (!nextRow?.supportsPerSeat) {
      billingMode = 'flat';
      snappedNotice = '';
      fetchQuote(nextTier, 'flat', seatsInput);
      return;
    }
    fetchQuote(nextTier, billingMode, seatsInput);
  }

  function onBillingChange(nextMode: BillingMode): void {
    if (!perSeatAllowed) {
      billingMode = 'flat';
      snappedNotice = '';
      fetchQuote(selectedTier, 'flat', seatsInput);
      return;
    }
    if (nextMode === 'per_seat') {
      if (parsePositiveSeats(seatsInput) === null) seatsInput = '1';
      billingMode = 'per_seat';
      fetchQuote(selectedTier, 'per_seat', seatsInput);
    } else {
      billingMode = 'flat';
      snappedNotice = '';
      fetchQuote(selectedTier, 'flat', seatsInput);
    }
  }

  function onSeatsChange(value: string): void {
    seatsInput = value;
    clearSeatsTimer();
    quoteSeq += 1;
    activeQuote = undefined;
    quoteFailed = false;
    snappedNotice = '';
    if (billingMode !== 'per_seat') return;
    if (parsePositiveSeats(value) === null) return;
    seatsTimer = setTimeout(() => {
      seatsTimer = undefined;
      fetchQuote(selectedTier, 'per_seat', value);
    }, SEATS_DEBOUNCE_MS);
  }

  const previewRows = $derived.by(() => {
    const ent = seatsInvalid ? undefined : activeQuote?.entitlements;
    if (!ent) return [];
    const names = CAPABILITY_NAMES;
    return [
      [names.maxMembers(), limitText(ent.maxMembers, count)],
      [names.maxStorageBytes(), limitText(ent.maxStorageBytes, humanFileSize)],
      [names.maxFileBytes(), limitText(ent.maxFileBytes, humanFileSize)],
      [names.formSubmissionsPerMonth(), limitText(ent.formSubmissionsPerMonth, count)],
      [names.workspaceMailPerMonth(), limitText(ent.workspaceMailPerMonth, count)],
      [names.trashRetentionDays(), retentionText(ent.trashRetentionDays, counts)],
    ] as const;
  });
</script>

<div class="grid gap-3 rounded-md border p-3" data-testid="org-plan-calculator">
  <div class="grid gap-1">
    <h3 class="text-sm font-medium">{m.org_plan_calc_title()}</h3>
    <p class="text-xs text-muted-foreground">{m.org_plan_calc_lead()}</p>
  </div>

  <div class="grid items-end gap-3 sm:grid-cols-2">
    <div class="grid gap-1">
      <Label for="{uid}-tier">{m.org_plan_calc_tier()}</Label>
      <select
        id="{uid}-tier"
        class="h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
        value={selectedTier}
        data-testid="plan-calc-tier"
        onchange={(event) => {
          onTierChange(event.currentTarget.value as Tier);
        }}
      >
        {#each tiers as row (row.tier)}
          <option value={row.tier}>{tierName(row.tier)}</option>
        {/each}
      </select>
    </div>

    <div class="grid gap-1">
      <Label for="{uid}-billing">{m.org_plan_calc_billing()}</Label>
      <select
        id="{uid}-billing"
        class="h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:opacity-50 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
        value={billingMode}
        disabled={!perSeatAllowed}
        data-testid="plan-calc-billing"
        onchange={(event) => {
          onBillingChange(event.currentTarget.value as BillingMode);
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
      <div class="grid gap-1">
        <Label for="{uid}-seats">{m.org_plan_calc_seats()}</Label>
        <Input
          id="{uid}-seats"
          inputmode="numeric"
          autocomplete="off"
          aria-invalid={seatsInvalid}
          aria-describedby={seatsInvalid ? `${uid}-seats-error` : undefined}
          bind:value={() => seatsInput, onSeatsChange}
          data-testid="plan-calc-seats"
          class="text-base md:text-sm roomy:h-touch"
        />
      </div>
    {:else if perSeatAllowed && selectedRow?.perSeatBreakEvenSeats !== null && selectedRow?.perSeatBreakEvenSeats !== undefined}
      <p class="text-xs text-muted-foreground">
        {m.plan_billing_break_even({
          max: String(selectedRow.perSeatBreakEvenSeats - 1),
          breakEven: String(selectedRow.perSeatBreakEvenSeats),
        })}
      </p>
    {:else}
      <p class="text-xs text-muted-foreground">{m.plan_billing_flat_only()}</p>
    {/if}
  </div>

  {#if seatsInvalid}
    <p
      id="{uid}-seats-error"
      class="text-xs text-destructive"
      role="alert"
      data-testid="plan-calc-seats-error"
    >
      {m.org_plan_calc_seats_invalid()}
    </p>
  {/if}

  {#if quoteFailed}
    <div class="flex items-center gap-3" data-testid="plan-calc-error">
      <p class="min-w-0 flex-1 text-xs text-destructive" role="alert">
        {m.org_plan_calc_quote_failed()}
      </p>
      <Button
        size="sm"
        variant="outline"
        class="roomy:min-h-touch"
        onclick={() => {
          fetchQuote(selectedTier, billingMode, seatsInput);
        }}
      >
        {m.app_retry()}
      </Button>
    </div>
  {/if}

  {#if snappedNotice}
    <p
      class="rounded-md border border-primary/30 bg-primary/10 px-3 py-2 text-xs text-foreground"
      role="status"
      data-testid="plan-calc-auto-snap"
    >
      {snappedNotice}
    </p>
  {/if}

  {#if previewRows.length > 0 && selectedRow}
    <div class="grid gap-1.5 border-t pt-2" data-testid="plan-calc-preview">
      <div class="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
        <span class="font-medium text-foreground">{m.org_plan_calc_preview()}</span>
        <span>{m.org_plan_calc_full_features({ tier: tierName(selectedRow.tier) })}</span>
      </div>
      <dl class="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-xs">
        {#each previewRows as [label, value] (label)}
          <dt class="text-muted-foreground">{label}</dt>
          <dd class="tabular-nums">{value}</dd>
        {/each}
      </dl>
    </div>
  {/if}
</div>
