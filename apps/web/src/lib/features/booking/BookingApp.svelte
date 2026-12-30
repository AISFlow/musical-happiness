<!--
  The page of a booking page's address (`/book/<token>`), for whoever holds
  it, signed in or not: the page's title and description, its free slots by
  day on the reader's clock, and, once one is chosen, who books it. The clock
  is of the zone the reader is in, or of the one they pick instead; where the
  host's hours are in another, a slot is told on the host's clock too
  (`booking-zones.ts`, `booking-clock.ts`). Over the days is a line of them to
  jump to one by. A slot booked is told the same way, with its invite to save
  (`booking-invite.ts`) and its words to copy.

  An address that offers no slots (never did, turned off, given a new token,
  or of an organization whose public links are off) says only that it is not
  there: the server answers all of them alike. A slot that is free no more
  (booked, too near one that is, or of a day that is full), or no longer
  offered, says so and reads the slots again;
  what was typed is kept. A reading asked for again stops the one before it.
  The page is narrow and scrolls as a whole; nothing in it is wider than a
  phone.
-->
<script lang="ts">
  import { untrack } from 'svelte';

  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import { bookingInvite } from '$lib/logic/booking-invite.ts';
  import type { CalendarDate } from '$lib/logic/dates.ts';
  import { displayDayLong, displayTime, type DisplayContext } from '$lib/logic/format.ts';
  import { regional } from '$lib/regional.ts';
  import { fileName, saveBlob } from '$lib/save.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import type {
    BookingClaimed,
    OpenSlot,
    PublicBookingPage,
    PublicBookings,
  } from '$lib/state/booking-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import { slotText } from './booking-clock.ts';
  import { BOOKING_LIMITS, guestProblem, isKnownZone } from './booking-slots.ts';
  import { daysOnClocks, isSameZone, zonesToChoose } from './booking-zones.ts';
  import BookingDays from './BookingDays.svelte';

  interface Props {
    /** The calls of a page's address, fetched with the page. */
    bookings: Promise<PublicBookings>;
    token: string;
  }

  let { bookings, token }: Props = $props();
  const uid = $props.id();

  const locale = getLocale();
  const here = regional(locale);
  /** The zone times are shown in: where the reader is, until they pick another. */
  let timeZone = $state(here.timeZone);
  const contextIn = (zone: string): DisplayContext => ({
    locale,
    timeZone: zone,
    hourCycle: here.hourCycle,
  });
  const context = $derived(contextIn(timeZone));

  let page = $state.raw<PublicBookingPage>();
  let failed = $state<'missing' | 'failed'>();
  let chosen = $state.raw<OpenSlot>();
  let name = $state('');
  let email = $state('');
  let note = $state('');
  let sending = $state(false);
  let problem = $state('');
  /** The slot booked, and the page as it was then. */
  let booked = $state.raw<{ claimed: BookingClaimed; email: string; of: PublicBookingPage }>();
  /** The browser let the summary of the slot booked not be copied. */
  let uncopied = $state(false);
  nameWindow(() => [page?.title || m.app_name()]);

  const days = $derived(page ? daysOnClocks(page.slots, context, page.timeZone) : []);
  /** When the slot chosen starts, as its button says it. */
  const chosenStart = $derived.by(() => {
    const at = chosen?.start;
    if (at === undefined) return '';
    const told = days.flatMap(({ slots }) => slots).find(({ slot }) => slot.start === at);
    return told?.guest ?? displayTime(at, context);
  });

  const zones = $derived(
    zonesToChoose(
      [here.timeZone, ...(page ? [page.timeZone] : [])],
      timeZone,
      page?.slots[0]?.start ?? Date.now(),
      locale,
    ),
  );

  const dayId = (day: CalendarDate): string => `${uid}-${day}`;

  /** Goes to the slots of `day`, whose heading takes the focus: what is tabbed to next is them. */
  function jumpTo(day: CalendarDate): void {
    const heading = document.getElementById(dayId(day));
    if (!heading) return;
    heading.focus({ preventScroll: true });
    const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    heading.scrollIntoView({ behavior: still ? 'auto' : 'smooth', block: 'start' });
  }

  /**
   * A slot on the clock of the host, whose hours are in `hostZone`; nothing where that is
   * the clock shown, or one this browser cannot tell.
   */
  const hostText = (slot: OpenSlot, hostZone: string): string | undefined =>
    isSameZone(hostZone, timeZone) || !isKnownZone(hostZone)
      ? undefined
      : m.book_host_time({ slot: slotText(slot, contextIn(hostZone)) });

  /** The slot booked in words, on both clocks: nothing of who booked it, nor the page's address. */
  function summaryOf({ claimed, of }: NonNullable<typeof booked>): string {
    const slot = { start: claimed.slotStart, end: claimed.slotEnd };
    return [of.title, slotText(slot, context), hostText(slot, claimed.timeZone)]
      .filter(Boolean)
      .join('\n');
  }

  /** Saves the invite of the slot booked. */
  function saveInvite({ claimed, of }: NonNullable<typeof booked>): void {
    const slot = { start: claimed.slotStart, end: claimed.slotEnd };
    const said = [of.description, hostText(slot, claimed.timeZone)];
    const invite = bookingInvite(
      { id: claimed.id, title: of.title, description: said.filter(Boolean).join('\n\n'), ...slot },
      Date.now(),
    );
    saveBlob(
      new Blob([invite], { type: 'text/calendar;charset=utf-8' }),
      fileName(of.title, '.ics', 'invite'),
    );
  }

  let reading: AbortController | undefined;

  async function read(currentToken = token, currentBookings = bookings): Promise<void> {
    reading?.abort();
    const mine = new AbortController();
    reading = mine;
    failed = undefined;
    try {
      const loaded = await (await currentBookings).read(currentToken, mine.signal);
      if (reading !== mine) return;
      page = loaded;
      // A slot chosen that is no longer offered is chosen no more.
      if (chosen && !loaded.slots.some((slot) => slot.start === chosen?.start)) chosen = undefined;
    } catch (error) {
      if (reading !== mine) return;
      const missing = isBackendError(error) && error.status === 404;
      if (missing) page = undefined;
      failed = missing ? 'missing' : 'failed';
    }
  }

  $effect(() => {
    const currentToken = token;
    const currentBookings = bookings;
    untrack(() => {
      page = undefined;
      chosen = undefined;
      booked = undefined;
      problem = '';
      void read(currentToken, currentBookings);
    });
    return () => {
      reading?.abort();
      reading = undefined;
    };
  });

  async function book(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const slot = chosen;
    const of = page;
    if (!slot || !of || sending) return;
    sending = true;
    problem = '';
    try {
      const claimed = await (
        await bookings
      ).claim(token, { slotStart: slot.start, name: name.trim(), email: email.trim(), note });
      booked = { claimed, email: email.trim(), of };
      uncopied = false;
      chosen = undefined;
      note = '';
    } catch (error) {
      const { said, stale } = guestProblem(error);
      problem = said;
      if (stale) await read();
    } finally {
      sending = false;
    }
  }
</script>

{#snippet retry()}
  <Button variant="outline" class="min-h-touch justify-self-start" onclick={() => void read()}>
    {m.book_retry()}
  </Button>
{/snippet}

<main
  class="min-h-[calc(100dvh-var(--safe-top))] px-4 pt-8 pb-[calc(2rem+var(--safe-bottom))] sm:pt-12 sm:pb-[calc(3rem+var(--safe-bottom))]"
>
  <div class="mx-auto grid w-full max-w-xl gap-6" data-testid="booking-page">
    {#if booked}
      {@const done = booked}
      {@const slot = { start: done.claimed.slotStart, end: done.claimed.slotEnd }}
      {@const onHostClock = hostText(slot, done.claimed.timeZone)}
      <div class="grid gap-3" role="status" data-testid="booking-booked">
        <h1 class="text-2xl font-semibold tracking-tight">{m.book_booked_title()}</h1>
        <p class="text-base break-words">
          {m.book_booked({ slot: slotText(slot, context), email: done.email })}
        </p>
        {#if onHostClock}
          <p class="text-sm text-muted-foreground" data-testid="booking-booked-host">
            {onHostClock}
          </p>
        {/if}
        <div class="flex flex-wrap gap-2">
          <Button
            class="min-h-touch"
            data-testid="booking-invite"
            onclick={() => {
              saveInvite(done);
            }}
          >
            {m.book_invite()}
          </Button>
          <CopyButton
            text={summaryOf(done)}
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
          <Button
            variant="outline"
            class="min-h-touch"
            onclick={() => {
              booked = undefined;
              void read();
            }}
          >
            {m.book_another()}
          </Button>
        </div>
        {#if uncopied}
          <p class="text-sm text-destructive" role="alert">{m.book_copy_refused()}</p>
        {/if}
      </div>
    {:else if page}
      {@const shown = page}
      <header class="grid gap-2">
        <h1 class="text-2xl font-semibold tracking-tight break-words">{shown.title}</h1>
        {#if shown.description}
          <p class="text-base break-words whitespace-pre-line text-muted-foreground">
            {shown.description}
          </p>
        {/if}
        <label class="grid min-w-0 gap-1 text-sm">
          {m.book_zone_label()}
          <select
            class="min-h-touch w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base fine:md:text-sm"
            bind:value={timeZone}
            data-testid="booking-zone"
          >
            <optgroup label={m.book_zones_common()}>
              {#each zones.common as { zone, text } (zone)}
                <option value={zone}>{text}</option>
              {/each}
            </optgroup>
            <optgroup label={m.book_zones_others()}>
              {#each zones.others as zone (zone)}
                <option value={zone}>{zone}</option>
              {/each}
            </optgroup>
          </select>
        </label>
        <p class="text-sm text-muted-foreground" data-testid="booking-zones">
          {m.book_zone({ zone: timeZone })}
          {#if shown.timeZone !== timeZone}{m.book_host_zone({ zone: shown.timeZone })}{/if}
        </p>
      </header>
      {#if failed === 'failed'}
        <div class="grid gap-2 rounded-lg border p-3">
          <p class="text-sm text-destructive" role="alert">{m.book_load_failed()}</p>
          {@render retry()}
        </div>
      {/if}
      {#if days.length === 0}
        <p class="text-muted-foreground" data-testid="booking-none">{m.book_none()}</p>
      {:else}
        <section class="slots grid gap-4" aria-labelledby="{uid}-choose">
          <h2 id="{uid}-choose" class="text-sm font-semibold text-muted-foreground">
            {m.book_choose()}
          </h2>
          {#if days.length > 1}
            <BookingDays {days} {locale} onjump={jumpTo} />
          {/if}
          {#each days as group (group.day)}
            <div class="grid gap-2">
              <h3 id={dayId(group.day)} class="text-sm font-medium" tabindex="-1">
                {displayDayLong(group.day, locale)}
              </h3>
              <div class="flex flex-wrap gap-2">
                {#each group.slots as { slot, guest, host } (slot.start)}
                  <div class="slot">
                    <Button
                      variant={chosen?.start === slot.start ? 'default' : 'outline'}
                      size="sm"
                      class="min-h-touch tabular-nums"
                      aria-pressed={chosen?.start === slot.start}
                      aria-describedby={host ? `${uid}-host-${slot.start}` : undefined}
                      data-testid="booking-slot"
                      data-start={slot.start}
                      onclick={() => {
                        chosen = slot;
                        problem = '';
                      }}
                    >
                      {guest}
                    </Button>
                    {#if host}
                      <span
                        id="{uid}-host-{slot.start}"
                        class="host text-muted-foreground"
                        data-testid="booking-slot-host-start"
                      >
                        {m.book_host_start({ time: host })}
                      </span>
                    {/if}
                  </div>
                {/each}
              </div>
            </div>
          {/each}
        </section>
      {/if}
      {#if chosen}
        {@const slot = chosen}
        {@const onHostClock = hostText(slot, shown.timeZone)}
        <form class="grid gap-3 rounded-lg border p-4" onsubmit={book} data-testid="booking-form">
          <div class="grid gap-1">
            <p class="font-medium">{slotText(slot, context)}</p>
            {#if onHostClock}
              <p class="text-sm text-muted-foreground" data-testid="booking-slot-host">
                {onHostClock}
              </p>
            {/if}
          </div>
          <div class="grid gap-1">
            <Label for="{uid}-name">{m.book_name()}</Label>
            <Input
              id="{uid}-name"
              bind:value={name}
              required
              maxlength={BOOKING_LIMITS.nameChars}
              autocomplete="name"
              class="min-h-touch text-base"
              data-testid="booking-name"
            />
          </div>
          <div class="grid gap-1">
            <Label for="{uid}-email">{m.book_email()}</Label>
            <Input
              id="{uid}-email"
              type="email"
              bind:value={email}
              required
              maxlength={BOOKING_LIMITS.emailChars}
              autocomplete="email"
              class="min-h-touch text-base"
              data-testid="booking-email"
            />
          </div>
          <div class="grid gap-1">
            <Label for="{uid}-note">{m.book_note()}</Label>
            <Textarea
              id="{uid}-note"
              bind:value={note}
              maxlength={BOOKING_LIMITS.noteChars}
              class="min-h-16 text-base"
              data-testid="booking-note"
            />
          </div>
          <Button type="submit" class="min-h-touch" disabled={sending} data-testid="booking-submit">
            {sending ? m.book_sending() : m.book_submit({ time: chosenStart })}
          </Button>
        </form>
      {/if}
      <p class="text-sm text-destructive empty:hidden" role="alert" data-testid="booking-problem">
        {problem}
      </p>
    {:else if failed === 'missing'}
      <div class="grid gap-2" data-testid="booking-missing">
        <h1 class="text-xl font-semibold">{m.book_missing_title()}</h1>
        <p class="text-muted-foreground">{m.book_missing()}</p>
      </div>
    {:else if failed === 'failed'}
      <div class="grid gap-3">
        <p role="alert">{m.book_load_failed()}</p>
        {@render retry()}
      </div>
    {:else}
      <p class="text-muted-foreground" role="status">{m.book_loading()}</p>
    {/if}
  </div>
</main>

<style>
  /* Clipped, not hidden: that would make it what the line of the days sticks to. */
  main {
    overflow-x: clip;
  }
  /* No wider for the days in one line than the page is. */
  .slots {
    grid-template-columns: minmax(0, 1fr);
  }
  /* A day jumped to, and a slot gone back to by keys, stay clear of that line. */
  :global(:root:has([data-testid='booking-page'])) {
    scroll-padding-block-start: 5.5rem;
  }
  h3:focus {
    outline: none;
  }
  .slot {
    display: grid;
    gap: 0.125rem;
  }
  .host {
    text-align: center;
    font-size: 0.75rem;
    font-variant-numeric: tabular-nums;
  }
</style>
