<!--
  How steadily a routine was kept in the last 12 weeks: a cell for each week, shaded by how much
  of what the week asks for was done, and a bar for each day of the week, as tall as how often
  the day was kept. Beside the grass of the year, which shows each day, it says which weeks met
  their target and which days of the week slip. Nothing here is pressed: the weeks are a list
  that says each of them in words, and the days of the week one picture that says them all.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { addDays } from '$lib/logic/routine-days.ts';
  import { consistencyOf } from '$lib/logic/routine-consistency.ts';
  import type { RoutineView } from '$lib/state/routine-types.ts';

  import { dateText } from './routine-text.ts';

  interface Props {
    routine: RoutineView;
    today: string;
    /** The day the routine was made, on the reader's clock. */
    madeOn: string;
    locale: string;
  }

  let { routine, today, madeOn, locale }: Props = $props();

  const kept = $derived(consistencyOf(routine, today, madeOn));
  const weekdayName = $derived(
    new Intl.DateTimeFormat(locale, { weekday: 'short', timeZone: 'UTC' }),
  );
  const weekdays = $derived(
    kept.weekdays.map(({ done, days }, at) => {
      const percent = days > 0 ? Math.round((done / days) * 100) : undefined;
      // 2001-01-01 was a Monday. A day that has not come by yet was not missed.
      const name = weekdayName.format(Date.UTC(2001, 0, 1 + at));
      return { name, percent, text: `${name} ${percent === undefined ? '–' : `${percent}%`}` };
    }),
  );
  const met = $derived(kept.weeks.filter(({ level }) => level === 4).length);
  const summary = $derived(
    [
      kept.rate === undefined ? '' : m.routine_consistency_rate({ percent: kept.rate }),
      kept.run > 0 ? m.routine_consistency_run({ count: kept.run }) : '',
      kept.best > 0 ? m.routine_consistency_longest({ count: kept.best }) : '',
    ]
      .filter(Boolean)
      .join(' · '),
  );

  function weekText({ monday, done, before }: (typeof kept.weeks)[number]): string {
    const date = dateText(monday, locale, false);
    return before
      ? m.routine_consistency_before({ date })
      : m.routine_consistency_week({ date, done, target: routine.targetDaysPerWeek });
  }
</script>

<section aria-label={m.routine_consistency()} data-testid="routine-consistency">
  <div class="head">
    <h4>{m.routine_consistency()}</h4>
    <p data-testid="routine-consistency-summary">{summary}</p>
  </div>
  <div
    class="weeks"
    role="list"
    aria-label={m.routine_consistency_weeks({ title: routine.title, met })}
  >
    {#each kept.weeks as week (week.monday)}
      {@const text = weekText(week)}
      <span
        role="listitem"
        class={[
          `l${week.level}`,
          week.before && 'before',
          addDays(week.monday, 6) >= today && 'now',
        ]}
        aria-label={text}
        title={text}
      ></span>
    {/each}
  </div>
  <div
    class="weekdays"
    role="img"
    aria-label={m.routine_consistency_weekdays({
      days: weekdays.map(({ text }) => text).join(', '),
    })}
  >
    {#each weekdays as { name, percent, text } (name)}
      <span class="weekday" title={text}>
        <span class="bar"><span style:height="{percent ?? 0}%"></span></span>
        <span class="name">{name}</span>
      </span>
    {/each}
  </div>
</section>

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.375rem;
    min-width: 0;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 0.125rem 0.75rem;
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }

  h4 {
    font-weight: 500;
  }

  .head p {
    font-variant-numeric: tabular-nums;
  }

  .weeks {
    display: grid;
    grid-template-columns: repeat(12, minmax(0, 1fr));
    gap: 3px;
  }

  .weeks span {
    height: 0.75rem;
    border-radius: 3px;
  }

  .weeks .before {
    border: 1px dashed var(--border);
    background: none;
  }

  .weeks .now {
    box-shadow: 0 0 0 1px var(--foreground);
  }

  .weekdays {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: 3px;
  }

  .weekday {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 2px;
  }

  .bar {
    display: flex;
    height: 1.25rem;
    align-items: flex-end;
    overflow: hidden;
    border-radius: 3px;
    background: var(--grass-empty);
  }

  .bar span {
    width: 100%;
    background: var(--grass-3);
  }

  .name {
    overflow: hidden;
    color: var(--muted-foreground);
    font-size: 0.6875rem;
    text-align: center;
    white-space: nowrap;
  }

  .l0 {
    background: var(--grass-empty);
  }

  .l1 {
    background: var(--grass-1);
  }

  .l2 {
    background: var(--grass-2);
  }

  .l3 {
    background: var(--grass-3);
  }

  .l4 {
    background: var(--grass-4);
  }
</style>
