<!--
  The slots booked through a booking page, for its host: read when shown,
  the latest first, each with when it is on the host's clock, who booked it
  at which address, their note, and whether it was cancelled. Cancelling is
  one press, and the slot's time is free again; the card it became stays.
-->
<script lang="ts">
  import { untrack } from 'svelte';
  import { SvelteSet } from 'svelte/reactivity';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { displayDateTime, displayTime, type DisplayContext } from '$lib/logic/format.ts';
  import type { BookedSlot, Bookings } from '$lib/state/booking-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { hostProblem } from './booking-slots.ts';

  interface Props {
    calls: () => Promise<Bookings>;
    workspaceId: string;
    pageId: string;
    context: DisplayContext;
  }

  let { calls, workspaceId, pageId, context }: Props = $props();

  let slots = $state.raw<BookedSlot[]>();
  let failure = $state('');
  const cancelling = new SvelteSet<string>();
  let loadGen = 0;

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
  {/if}
  <ul class="grid gap-2">
    {#each slots ?? [] as slot (slot.id)}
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
