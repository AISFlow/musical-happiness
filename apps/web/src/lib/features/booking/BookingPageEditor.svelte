<!--
  The settings of a booking page, in place in its list: what its guests read
  (title, description), and when it offers slots: weekly hours in a time zone,
  how long a slot is, how many days ahead, the minutes kept free around each
  and the most bookings of a day (`booking-room.ts`), set for all of its hours
  at once. Saving waits for the server's answer; a refusal is told by the list.
  Hours that end before they start cannot be saved.
-->
<script lang="ts">
  import PlusIcon from '@lucide/svelte/icons/plus';
  import XIcon from '@lucide/svelte/icons/x';
  import { untrack } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BookingPageSettings, BookingWindow } from '$lib/state/booking-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import { roomOf, ROOM_LIMITS, withRoom, type RoomMember } from './booking-room.ts';
  import {
    BOOKING_LIMITS,
    settingsOf,
    WEEKDAYS,
    windowsHold,
    zoneChoices,
  } from './booking-slots.ts';

  interface Props {
    settings: BookingPageSettings;
    locale: string;
    onSave: (settings: BookingPageSettings) => Promise<void>;
    onCancel: () => void;
  }

  let { settings, locale, onSave, onCancel }: Props = $props();
  const uid = $props.id();

  const SELECT =
    'min-h-touch w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base fine:md:text-sm';

  interface WindowRow extends BookingWindow {
    key: number;
  }

  let nextWindowKey = 0;
  const withKey = (window: BookingWindow): WindowRow => ({ ...window, key: ++nextWindowKey });

  // The draft starts from what the page holds and is the editor's own from then on.
  let draft = $state(
    untrack(() => {
      const base = settingsOf(settings);
      return { ...base, windows: base.windows.map(withKey) };
    }),
  );
  /** The room every one of its hours keeps, as far as they keep the same. */
  let room = $state(untrack(() => roomOf(settings.windows)));
  let saving = $state(false);

  const zones = $derived(zoneChoices(draft.timeZone));
  const holds = $derived(windowsHold(draft.windows));
  const weekdayName = (weekday: number): string =>
    // 2024-01-01 was a Monday: the weekday's name in the reader's language.
    new Intl.DateTimeFormat(locale, { weekday: 'long', timeZone: 'UTC' }).format(
      Date.UTC(2024, 0, weekday),
    );

  function addWindow(): void {
    const last = draft.windows.at(-1);
    // The hours before go on to the next day, with the room they keep.
    const next: BookingWindow = last
      ? { ...last, weekday: (last.weekday % 7) + 1 }
      : { weekday: 1, start: '14:00', end: '16:00' };
    draft.windows.push(withKey(next));
  }

  function removeWindow(key: number): void {
    const at = draft.windows.findIndex((row) => row.key === key);
    if (at !== -1) draft.windows.splice(at, 1);
  }

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (saving || !holds) return;
    saving = true;
    try {
      const windows = $state.snapshot(draft.windows).map((window) => withRoom(window, room));
      await onSave(settingsOf({ ...$state.snapshot(draft), windows }));
    } finally {
      saving = false;
    }
  }
</script>

{#snippet roomField(member: RoomMember, label: string, none: string, min: number, max: number)}
  <div class="grid content-start gap-1">
    <Label for="{uid}-{member}">{label}</Label>
    <Input
      id="{uid}-{member}"
      type="number"
      bind:value={
        () => room[member].value,
        (value: number | null) => {
          room[member] = { value, varies: false };
        }
      }
      placeholder={room[member].varies ? m.booking_room_varies() : none}
      {min}
      {max}
      step="1"
      class="min-h-touch text-base fine:md:text-sm"
      data-testid="booking-editor-{member}"
    />
  </div>
{/snippet}

<form class="grid gap-3 border-t pt-3" onsubmit={save} data-testid="booking-editor">
  <div class="grid gap-1">
    <Label for="{uid}-title">{m.booking_field_title()}</Label>
    <Input
      id="{uid}-title"
      bind:value={draft.title}
      required
      maxlength={BOOKING_LIMITS.titleChars}
      class="min-h-touch text-base fine:md:text-sm"
      data-testid="booking-editor-title"
    />
  </div>
  <div class="grid gap-1">
    <Label for="{uid}-description">{m.booking_field_description()}</Label>
    <Textarea
      id="{uid}-description"
      bind:value={draft.description}
      maxlength={BOOKING_LIMITS.descriptionChars}
      class="min-h-16 text-base fine:md:text-sm"
    />
  </div>
  <label class="grid min-w-0 gap-1 text-sm">
    {m.booking_field_time_zone()}
    <select class={SELECT} bind:value={draft.timeZone} data-testid="booking-editor-zone">
      {#each zones as zone (zone)}
        <option value={zone}>{zone}</option>
      {/each}
    </select>
  </label>
  <div class="grid grid-cols-2 gap-3">
    <div class="grid gap-1">
      <Label for="{uid}-minutes">{m.booking_field_slot_minutes()}</Label>
      <Input
        id="{uid}-minutes"
        type="number"
        bind:value={draft.slotMinutes}
        min={BOOKING_LIMITS.slotMinutes.min}
        max={BOOKING_LIMITS.slotMinutes.max}
        step="1"
        required
        class="min-h-touch text-base fine:md:text-sm"
        data-testid="booking-editor-minutes"
      />
    </div>
    <div class="grid gap-1">
      <Label for="{uid}-days">{m.booking_field_days_ahead()}</Label>
      <Input
        id="{uid}-days"
        type="number"
        bind:value={draft.daysAhead}
        min={BOOKING_LIMITS.daysAhead.min}
        max={BOOKING_LIMITS.daysAhead.max}
        required
        class="min-h-touch text-base fine:md:text-sm"
        data-testid="booking-editor-days"
      />
    </div>
  </div>
  <div class="grid grid-cols-2 gap-3">
    {@render roomField(
      'bufferBeforeMinutes',
      m.booking_field_buffer_before(),
      '0',
      0,
      ROOM_LIMITS.bufferMinutes,
    )}
    {@render roomField(
      'bufferAfterMinutes',
      m.booking_field_buffer_after(),
      '0',
      0,
      ROOM_LIMITS.bufferMinutes,
    )}
    {@render roomField(
      'maxBookingsPerDay',
      m.booking_field_per_day(),
      m.booking_per_day_none(),
      1,
      ROOM_LIMITS.perDay,
    )}
  </div>
  <p class="text-xs text-muted-foreground">{m.booking_room_hint()}</p>
  <fieldset class="grid gap-2">
    <legend class="text-sm font-medium">{m.booking_windows()}</legend>
    {#each draft.windows as window (window.key)}
      <div class="flex flex-wrap items-end gap-2" data-testid="booking-window">
        <!-- The day takes a line of its own where the clocks leave it no room, as on a phone. -->
        <label class="grid gap-1 text-xs text-muted-foreground" style="flex: 1 0 8rem">
          {m.booking_window_weekday()}
          <select class={SELECT} bind:value={window.weekday}>
            {#each WEEKDAYS as weekday (weekday)}
              <option value={weekday}>{weekdayName(weekday)}</option>
            {/each}
          </select>
        </label>
        <div class="flex items-end gap-2">
          <label class="grid gap-1 text-xs text-muted-foreground">
            {m.booking_window_start()}
            <Input type="time" bind:value={window.start} required class="min-h-touch text-base" />
          </label>
          <label class="grid gap-1 text-xs text-muted-foreground">
            {m.booking_window_end()}
            <Input type="time" bind:value={window.end} required class="min-h-touch text-base" />
          </label>
          <IconButton
            label={m.booking_window_remove()}
            onclick={() => {
              removeWindow(window.key);
            }}
          >
            <XIcon aria-hidden="true" />
          </IconButton>
        </div>
      </div>
    {/each}
    {#if draft.windows.length < BOOKING_LIMITS.windows}
      <Button
        variant="outline"
        size="sm"
        class="justify-self-start roomy:min-h-touch"
        data-testid="booking-window-add"
        onclick={addWindow}
      >
        <PlusIcon aria-hidden="true" />
        {m.booking_window_add()}
      </Button>
    {/if}
    {#if !holds}
      <p class="text-sm text-destructive" role="alert">{m.booking_window_invalid()}</p>
    {/if}
  </fieldset>
  <div class="flex justify-end gap-2">
    <Button variant="ghost" class="roomy:min-h-touch" onclick={onCancel}>
      {m.booking_cancel_edit()}
    </Button>
    <Button
      type="submit"
      class="roomy:min-h-touch"
      disabled={saving || !holds}
      data-testid="booking-editor-save"
    >
      {m.booking_save()}
    </Button>
  </div>
</form>
