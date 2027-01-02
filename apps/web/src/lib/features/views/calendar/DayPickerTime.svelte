<!--
  The time below the days of `DayPicker.svelte`: the All-day / Timed mode switcher, the start
  and end wall-clock times, and Apply once something of them was changed.
-->
<script lang="ts">
  import TimeFields from '$lib/components/properties/parts/TimeFields.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { HourCycle } from '$lib/logic/format.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    timeOn: boolean;
    startInstant: number;
    endInstant: number;
    zone: string;
    hourCycle: HourCycle;
    locale: string;
    /** The time or the mode was changed, and is not applied yet. */
    dirty: boolean;
    setTimeMode: (timed: boolean) => void;
    updateStartTime: (hour: number, minute: number) => void;
    updateEndTime: (hour: number, minute: number) => void;
    applyDraft: () => void;
  }

  const {
    timeOn,
    startInstant,
    endInstant,
    zone,
    hourCycle,
    locale,
    dirty,
    setTimeMode,
    updateStartTime,
    updateEndTime,
    applyDraft,
  }: Props = $props();
</script>

<div class="flex flex-col gap-1.5 border-t px-1 pt-1.5 pb-1">
  <div
    role="group"
    aria-label={m.calendar_timegrid_mode()}
    data-testid="day-picker-mode"
    class="grid grid-cols-2 rounded-md border p-0.5"
  >
    <Button
      variant={!timeOn ? 'secondary' : 'ghost'}
      size="sm"
      aria-pressed={!timeOn}
      data-testid="day-picker-mode-allday"
      class="h-7 text-xs roomy:h-9"
      onclick={() => {
        setTimeMode(false);
      }}
    >
      {m.calendar_timegrid_all_day()}
    </Button>
    <Button
      variant={timeOn ? 'secondary' : 'ghost'}
      size="sm"
      aria-pressed={timeOn}
      data-testid="day-picker-mode-timed"
      class="h-7 text-xs roomy:h-9"
      onclick={() => {
        setTimeMode(true);
      }}
    >
      {m.calendar_timegrid_timed()}
    </Button>
  </div>

  {#if timeOn}
    <TimeFields
      label={m.property_date_start_time()}
      instant={startInstant}
      timeZone={zone}
      {hourCycle}
      {locale}
      onChange={updateStartTime}
    />
    <TimeFields
      label={m.property_date_end_time()}
      instant={endInstant}
      timeZone={zone}
      {hourCycle}
      {locale}
      onChange={updateEndTime}
    />
    <p class="px-2 text-xs text-muted-foreground">
      {m.property_date_time_zone({ timeZone: zone })}
    </p>
  {/if}

  {#if dirty}
    <div class="flex justify-end px-1 pt-0.5">
      <Button
        size="sm"
        data-testid="day-picker-apply"
        class="h-8 px-3 roomy:h-touch"
        onclick={applyDraft}
      >
        {m.calendar_timegrid_apply()}
      </Button>
    </div>
  {/if}
</div>
