<!--
  A slot just booked: when it is on both clocks, its invite to save, and its summary to copy.
  Whether the summary could be copied is this booking's own to say: the browser may answer
  once another is shown.
-->
<script lang="ts">
  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { bookingInvite } from '$lib/logic/booking-invite.ts';
  import type { DisplayContext } from '$lib/logic/format.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import type { BookingClaimed, PublicBookingPage } from '$lib/state/booking-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { slotText } from './booking-clock.ts';
  import { hostText } from './booking-zones.ts';

  interface Props {
    claimed: BookingClaimed;
    email: string;
    /** The page as it was when the slot was booked. */
    of: PublicBookingPage;
    /** The clock the guest reads. */
    context: DisplayContext;
    onanother: () => void;
  }

  let { claimed, email, of, context, onanother }: Props = $props();

  const slot = $derived({ start: claimed.slotStart, end: claimed.slotEnd });
  const onHostClock = $derived(hostText(slot, context, claimed.timeZone));
  /** The slot in words, on both clocks: nothing of who booked it, nor the page's address. */
  const summary = $derived(
    [of.title, slotText(slot, context), onHostClock].filter(Boolean).join('\n'),
  );
  let uncopied = $state(false);

  function saveInvite(): void {
    const description = [of.description, onHostClock].filter(Boolean).join('\n\n');
    const invite = bookingInvite(
      { id: claimed.id, title: of.title, description, ...slot },
      Date.now(),
    );
    saveBlob(
      new Blob([invite], { type: 'text/calendar;charset=utf-8' }),
      fileName(of.title, '.ics', 'invite'),
    );
  }
</script>

<div class="grid gap-3" role="status" data-testid="booking-booked">
  <h1 class="text-2xl font-semibold tracking-tight">{m.book_booked_title()}</h1>
  <p class="text-base break-words">{m.book_booked({ slot: slotText(slot, context), email })}</p>
  {#if onHostClock}
    <p class="text-sm text-muted-foreground" data-testid="booking-booked-host">{onHostClock}</p>
  {/if}
  <div class="flex flex-wrap gap-2">
    <Button class="min-h-touch" data-testid="booking-invite" onclick={saveInvite}>
      {m.book_invite()}
    </Button>
    <CopyButton
      text={summary}
      label={m.book_copy()}
      class="min-h-touch"
      testId="booking-copy"
      onCopied={() => {
        uncopied = false;
      }}
      onFailed={() => {
        uncopied = true;
      }}
    />
    <Button variant="outline" class="min-h-touch" onclick={onanother}>{m.book_another()}</Button>
  </div>
  {#if uncopied}
    <p class="text-sm text-destructive" role="alert">{m.book_copy_refused()}</p>
  {/if}
</div>
