<!--
  One block of the plan of the day: what it is, when it starts and for how long,
  and what can be done with it. The buttons that move it stay where they are at
  either end of the day, so that the focus is not lost there.
-->
<script module lang="ts">
  /** A control of the row the focus goes back to once the row was moved. */
  export type PlanControl = 'start' | 'length' | 'up' | 'down';
</script>

<script lang="ts">
  import ArrowDownIcon from '@lucide/svelte/icons/arrow-down';
  import ArrowUpIcon from '@lucide/svelte/icons/arrow-up';
  import PlayIcon from '@lucide/svelte/icons/play';
  import XIcon from '@lucide/svelte/icons/x';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    blockKey,
    DAY_END_MIN,
    endOf,
    MAX_DURATION_MIN,
    STEP_MIN,
    type TimeBlock,
  } from '$lib/logic/today-time-blocks.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { minutesText, SELECT_CLASS } from './plan-text.ts';

  interface Props {
    block: TimeBlock;
    title: string;
    /** What kind of thing it is, and where. */
    about: string;
    /** It is done, or not on today's list any more. */
    done: boolean;
    /** It is under way by the clock. */
    now: boolean;
    /** What it shares its time with, said in words. */
    overlap: string | undefined;
    first: boolean;
    last: boolean;
    starts: readonly { readonly value: number; readonly label: string }[];
    timeText: (minutes: number) => string;
    /** Whether the plan has the change. */
    onChange: (control: PlanControl, change: Partial<TimeBlock>) => Promise<boolean>;
    onSwap: (control: PlanControl, direction: -1 | 1) => void;
    onSettle: () => void;
    onRemove: () => void;
    /** Starts a focus on it; none for a thing that is not known any more. */
    onFocus: (() => void) | undefined;
  }

  let {
    block,
    title,
    about,
    done,
    now,
    overlap,
    first,
    last,
    starts,
    timeText,
    onChange,
    onSwap,
    onSettle,
    onRemove,
    onFocus,
  }: Props = $props();

  const startsThatFit = $derived(
    starts.filter(({ value }) => value + block.durationMin <= DAY_END_MIN),
  );
  /** The lengths offered: by quarters to two hours, by halves after, and the one it has. */
  const lengths = $derived(
    Array.from({ length: MAX_DURATION_MIN / STEP_MIN }, (_, step) => (step + 1) * STEP_MIN).filter(
      (minutes) => minutes <= 120 || minutes % 30 === 0 || minutes === block.durationMin,
    ),
  );

  /** Changes `what` to the choice made, which the field does not go on showing where it was not. */
  async function choose(
    field: HTMLSelectElement,
    control: PlanControl,
    what: 'startMin' | 'durationMin',
  ): Promise<void> {
    if (!(await onChange(control, { [what]: Number(field.value) })))
      field.value = String(block[what]);
  }
</script>

<li
  class="plan-row"
  data-plan-key={blockKey(block)}
  data-now={now ? '' : undefined}
  data-done={done ? '' : undefined}
  data-testid="plan-block"
>
  <div class="plan-row-what">
    <span class="block truncate text-sm font-medium" {title}>{title}</span>
    <span class="block truncate text-xs text-muted-foreground tabular-nums">
      {m.today_plan_hours({ from: timeText(block.startMin), to: timeText(endOf(block)) })} · {about}
    </span>
    {#if overlap}
      <span class="flex flex-wrap items-center gap-2 text-xs text-destructive">
        <span data-testid="plan-overlap">{overlap}</span>
        <Button
          variant="outline"
          size="xs"
          class="roomy:min-h-touch"
          data-testid="plan-settle"
          onclick={onSettle}
        >
          {m.today_plan_settle()}
        </Button>
      </span>
    {/if}
  </div>
  <div class="plan-row-when">
    <select
      class={SELECT_CLASS}
      aria-label={m.today_plan_start_of({ title })}
      value={String(block.startMin)}
      data-control="start"
      data-testid="plan-start"
      onchange={(event) => void choose(event.currentTarget, 'start', 'startMin')}
    >
      {#each startsThatFit as { value, label } (value)}
        <option value={String(value)}>{label}</option>
      {/each}
    </select>
    <select
      class={SELECT_CLASS}
      aria-label={m.today_plan_length_of({ title })}
      value={String(block.durationMin)}
      data-control="length"
      data-testid="plan-length"
      onchange={(event) => void choose(event.currentTarget, 'length', 'durationMin')}
    >
      {#each lengths as minutes (minutes)}
        <option value={String(minutes)}>{minutesText(minutes)}</option>
      {/each}
    </select>
  </div>
  <div class="plan-row-do">
    {#if onFocus && !done}
      <IconButton label={m.today_plan_focus({ title })} data-testid="plan-focus" onclick={onFocus}>
        <PlayIcon aria-hidden="true" />
      </IconButton>
    {/if}
    <IconButton
      label={m.today_plan_up({ title })}
      aria-disabled={first}
      data-control="up"
      data-testid="plan-up"
      onclick={() => {
        if (!first) onSwap('up', -1);
      }}
    >
      <ArrowUpIcon aria-hidden="true" />
    </IconButton>
    <IconButton
      label={m.today_plan_down({ title })}
      aria-disabled={last}
      data-control="down"
      data-testid="plan-down"
      onclick={() => {
        if (!last) onSwap('down', 1);
      }}
    >
      <ArrowDownIcon aria-hidden="true" />
    </IconButton>
    <IconButton label={m.today_plan_remove({ title })} data-testid="plan-remove" onclick={onRemove}>
      <XIcon aria-hidden="true" />
    </IconButton>
  </div>
</li>
