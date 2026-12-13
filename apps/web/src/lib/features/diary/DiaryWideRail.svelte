<!--
  Persistent contextual calendar rail docked beside the diary prose column on
  wide monitors (`>= 90rem / 1440px`), keeping written-day navigation and streak
  visible while preserving comfortable 48rem reading line length.
-->
<script lang="ts">
  import { untrack } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { CalendarDate } from '$lib/logic/dates.ts';
  import { dateIn, yearOf, type MonthDay } from '$lib/logic/diary-days.ts';
  import { streakOf } from '$lib/logic/diary-streak.ts';
  import type { DiaryCalendar } from '$lib/state/diary-calendar.svelte.ts';

  import WrittenDays from './WrittenDays.svelte';

  interface Props {
    calendar: DiaryCalendar;
    monthDay: MonthDay;
    today: CalendarDate;
    locale: string;
    weekStart: number;
    onPick: (date: CalendarDate) => void;
  }

  let { calendar, monthDay, today, locale, weekStart, onPick }: Props = $props();

  const wide = new MediaQuery('min-width: 90rem');
  const opening = $derived(
    [yearOf(today), yearOf(today) - 1]
      .map((year) => dateIn(year, monthDay))
      .find((date) => date !== undefined && date <= today) ?? today,
  );
  const streak = $derived(streakOf(calendar.runs, today));

  $effect(() => {
    if (!wide.current) return;
    const target = opening;
    untrack(() => void calendar.showMonth(target));
  });
</script>

{#if wide.current}
  <aside
    class="diary-wide-rail"
    aria-label={m.diary_pick_day()}
    data-testid="diary-wide-rail"
    data-print-hide
  >
    <WrittenDays {calendar} {streak} {opening} {today} {locale} {weekStart} {onPick} docked />
  </aside>
{/if}
