<!--
  The slots booked through a booking page, for its host: read when shown,
  the latest first, each with when it is on the host's clock, who booked it
  at which address, their note, and whether it was cancelled. Cancelling is
  one press, and the slot's time is free again; the card it became stays.
  The list is narrowed by how a slot stands and by who booked it, and what is
  left of it is saved as a table or as a calendar.
-->
<script lang="ts">
  import { untrack } from 'svelte';
  import { SvelteSet } from 'svelte/reactivity';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { csvBlob } from '$lib/logic/csv.ts';
  import { displayDateTime, displayTime, type DisplayContext } from '$lib/logic/format.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import type { BookedSlot, Bookings } from '$lib/state/booking-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  import {
    bookedCalendar,
    bookedCsv,
    isOf,
    SLOT_FILTERS,
    slotsWith,
    type SlotFilter,
  } from './booked-slots.ts';
  import { hostProblem } from './booking-host.ts';

  interface Props {
    calls: () => Promise<Bookings>;
    workspaceId: string;
    pageId: string;
    context: DisplayContext;
    /** What the page is called, for the files saved. */
    title?: string;
  }

  let { calls, workspaceId, pageId, context, title = m.booking_title() }: Props = $props();

  let slots = $state.raw<BookedSlot[]>();
  let failure = $state('');
  const cancelling = new SvelteSet<string>();
  let loadGen = 0;

  /** The time, by the minute: a slot goes by while the list is open. */
  let now = $state(Date.now());
  $effect(() => {
    const clock = setInterval(() => {
      now = Date.now();
    }, 60_000);
    return () => {
      clearInterval(clock);
    };
  });

  /** The most of a page's bookings the server reads, the latest first (`SLOTS_READ_MAX`). */
  const READ_MAX = 500;

  let filter = $state<SlotFilter>('all');
  let query = $state('');
  const found = $derived(slotsWith(slots ?? [], query));
  const listed = $derived(found.filter((slot) => isOf(filter, slot, now)));

  const FILTER_NAMES: Readonly<Record<SlotFilter, () => string>> = {
    upcoming: m.booking_filter_upcoming,
    past: m.booking_filter_past,
    cancelled: m.booking_slot_cancelled,
    all: m.booking_filter_all,
  };

  const nameWith = (extension: string): string =>
    fileName(`${title} – ${m.booking_slots()}`, extension, 'bookings');

  function saveCsv(): void {
    saveBlob(csvBlob(bookedCsv(listed, context)), nameWith('.csv'));
  }

  function saveCalendar(): void {
    const calendar = bookedCalendar(title, listed, Date.now());
    saveBlob(new Blob([calendar], { type: 'text/calendar;charset=utf-8' }), nameWith('.ics'));
  }

  async function load(wsId: string, currentPageId: string): Promise<void> {
    const gen = ++loadGen;
    try {
      const loaded = await (await calls()).slots(wsId, currentPageId);
      if (gen !== loadGen) return;
      slots = loaded;
      failure = '';
    } catch (error) {
      if (gen !== loadGen) return;
      failure = hostProblem(error);
    }
  }

  $effect(() => {
    const wsId = workspaceId;
    const currentPageId = pageId;
    untrack(() => {
      slots = undefined;
      failure = '';
      void load(wsId, currentPageId);
    });
    return () => {
      loadGen += 1;
    };
  });

  async function cancel(slot: BookedSlot): Promise<void> {
    if (cancelling.has(slot.id)) return;
    const wsId = workspaceId;
    const currentPageId = pageId;
    const gen = loadGen;
    cancelling.add(slot.id);
    failure = '';
    try {
      const cancelled = await (await calls()).cancel(wsId, currentPageId, slot.id);
      if (gen === loadGen) {
        slots = slots?.map((one) => (one.id === cancelled.id ? cancelled : one));
      }
    } catch (error) {
      if (gen === loadGen) failure = hostProblem(error);
    } finally {
      cancelling.delete(slot.id);
    }
  }
</script>

<div class="grid gap-2 border-t pt-3" data-testid="booked-slots">
  <h4 class="text-sm font-medium">{m.booking_slots()}</h4>
  {#if slots?.length === 0}
    <p class="text-sm text-muted-foreground">{m.booking_slots_none()}</p>
  {:else if slots}
    <Input
      type="search"
      class="roomy:min-h-touch"
      placeholder={m.booking_slots_search()}
      aria-label={m.booking_slots_search()}
      bind:value={query}
      data-testid="booked-search"
    />
    <div class="chips" role="group" aria-label={m.booking_filter()}>
      {#each SLOT_FILTERS as one (one)}
        <button
          type="button"
          class="chip"
          aria-pressed={filter === one}
          data-testid="booked-filter-{one}"
          onclick={() => {
            filter = one;
          }}
        >
          {FILTER_NAMES[one]()}
          <span class="count">{found.filter((slot) => isOf(one, slot, now)).length}</span>
        </button>
      {/each}
    </div>
    <div class="flex flex-wrap gap-2">
      <Button
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        disabled={listed.length === 0}
        data-testid="booked-csv"
        onclick={saveCsv}
      >
        {m.booking_export_csv()}
      </Button>
      <Button
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        disabled={listed.length === 0}
        data-testid="booked-ics"
        onclick={saveCalendar}
      >
        {m.booking_export_ics()}
      </Button>
    </div>
    {#if slots.length >= READ_MAX}
      <p class="text-sm text-muted-foreground" data-testid="booked-latest">
        {m.booking_slots_latest({ count: READ_MAX })}
      </p>
    {/if}
    {#if listed.length === 0}
      <p class="text-sm text-muted-foreground" role="status" data-testid="booked-no-match">
        {m.booking_slots_no_match()}
      </p>
    {/if}
  {/if}
  <ul class="grid gap-2">
    {#each listed as slot (slot.id)}
      <li
        class="flex items-start justify-between gap-2 text-sm"
        data-testid="booked-slot"
        data-status={slot.status}
      >
        <div class="grid min-w-0 gap-0.5">
          <span class={['tabular-nums', slot.status === 'cancelled' && 'line-through']}>
            {displayDateTime(slot.slotStart, context)}–{displayTime(slot.slotEnd, context)}
          </span>
          <span class="truncate text-muted-foreground">{slot.guestName} · {slot.guestEmail}</span>
          {#if slot.note}
            <span class="break-words whitespace-pre-line text-muted-foreground">{slot.note}</span>
          {/if}
        </div>
        {#if slot.status === 'cancelled'}
          <span class="shrink-0 text-xs text-muted-foreground">{m.booking_slot_cancelled()}</span>
        {:else}
          <Button
            variant="outline"
            size="sm"
            class="shrink-0 roomy:min-h-touch"
            disabled={cancelling.has(slot.id)}
            aria-label={m.booking_slot_cancel({ name: slot.guestName })}
            data-testid="booked-slot-cancel"
            onclick={() => void cancel(slot)}
          >
            {m.booking_cancel_edit()}
          </Button>
        {/if}
      </li>
    {/each}
  </ul>
  <p class="text-sm text-destructive empty:hidden" role="alert">{failure}</p>
</div>

<style>
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    min-block-size: 1.75rem;
    padding-inline: 0.625rem;
    border: 1px solid var(--border);
    border-radius: 999px;
    font-size: 0.8125rem;
    white-space: nowrap;
  }
  .chip:hover {
    background: var(--muted);
  }
  .chip[aria-pressed='true'] {
    border-color: var(--primary);
    background: var(--accent);
    font-weight: 500;
  }
  .chip:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .count {
    color: var(--muted-foreground);
    font-variant-numeric: tabular-nums;
  }
  @media (max-width: 1023px), (pointer: coarse) {
    .chip {
      min-block-size: 44px;
    }
  }
</style>
