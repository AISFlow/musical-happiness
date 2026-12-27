<!--
  The focus timer on the hub of today: what the focus is on, the time left, and
  the lengths of its stretches. It is the reader's one timer
  (`focus-session.svelte.ts`), and goes on wherever they go in the app.

  A screen reader is told when a stretch starts, at five minutes and one minute
  left, and when it is over; the clock itself says nothing as it ticks.
-->
<script lang="ts">
  import './focus-timer.css';

  import PauseIcon from '@lucide/svelte/icons/pause';
  import PlayIcon from '@lucide/svelte/icons/play';
  import RotateCcwIcon from '@lucide/svelte/icons/rotate-ccw';
  import SkipForwardIcon from '@lucide/svelte/icons/skip-forward';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { FOCUSES_BEFORE_LONG, lengthOf, type FocusLengths } from '$lib/logic/pomodoro-timer.ts';
  import { blockKey } from '$lib/logic/today-time-blocks.ts';
  import type { PlanItem } from '$lib/logic/today-plan-items.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Switch } from '$lib/ui/switch/index.js';

  import type { FocusSession } from './focus-session.svelte.ts';
  import { countdown, newsText, phaseName, startName } from './focus-text.ts';
  import FocusLengthPicker from './FocusLengthPicker.svelte';
  import FocusRecords from './FocusRecords.svelte';
  import { itemTitle, SELECT_CLASS } from './plan-text.ts';

  interface Props {
    session: FocusSession;
    /** What of today can be focused on. */
    items: readonly PlanItem[];
  }

  let { session, items }: Props = $props();

  const uid = $props.id();
  const OTHER = 'other';

  const timer = $derived(session.state);
  const running = $derived(timer.status === 'running');
  const spent = $derived(1 - session.remainingMs / lengthOf(timer));

  const choices = $derived(items.filter((item) => !item.done && item.kind !== 'review'));
  /** What it is on, among the choices; a thing that is not listed is named by itself. */
  const chosen = $derived.by(() => {
    const { target } = timer;
    if (!target) return '';
    const key = blockKey(target);
    return choices.some((item) => item.key === key) ? key : OTHER;
  });

  $effect(() => session.show());

  function aimAt(key: string): void {
    const item = choices.find((one) => one.key === key);
    if (item) session.aim(item.target, item.title);
    else if (key === '') session.aim(null);
  }
</script>

<section
  class="focus-timer"
  aria-labelledby="{uid}-title"
  data-phase={timer.phase}
  data-status={timer.status}
  data-testid="focus-timer"
>
  <header class="flex flex-wrap items-baseline justify-between gap-2">
    <h3 id="{uid}-title" class="text-sm font-medium">{m.pomodoro_title()}</h3>
    <p class="text-xs text-muted-foreground tabular-nums" data-testid="focus-round">
      {m.pomodoro_round({
        done: Math.min(timer.focusesDone, FOCUSES_BEFORE_LONG),
        total: FOCUSES_BEFORE_LONG,
      })}
    </p>
  </header>

  <label class="grid min-w-0 gap-1 text-xs text-muted-foreground">
    {m.pomodoro_target()}
    <select
      class={SELECT_CLASS}
      value={chosen}
      data-testid="focus-target"
      onchange={(event) => {
        aimAt(event.currentTarget.value);
      }}
    >
      <option value="">{m.pomodoro_target_none()}</option>
      {#if chosen === OTHER}
        <option value={OTHER}>
          {session.titleOf(timer.target) || m.pomodoro_target_unknown()}
        </option>
      {/if}
      {#each choices as item (item.key)}
        <option value={item.key}>{itemTitle(item)}</option>
      {/each}
    </select>
  </label>

  <div class="focus-clock">
    <p class="text-sm font-medium" data-testid="focus-phase">{phaseName(timer.phase)}</p>
    <p class="focus-clock-time tabular-nums" role="timer" aria-live="off" data-testid="focus-clock">
      {countdown(session.remainingMs)}
    </p>
    <div class="focus-clock-bar" aria-hidden="true" style:--spent={spent}></div>
  </div>

  <div class="flex flex-wrap items-center justify-center gap-2">
    <IconButton
      label={m.pomodoro_reset()}
      data-testid="focus-reset"
      onclick={() => {
        session.reset();
      }}
    >
      <RotateCcwIcon aria-hidden="true" />
    </IconButton>
    <Button
      class="roomy:min-h-touch"
      data-testid="focus-go"
      onclick={() => {
        if (running) session.pause();
        else void session.start();
      }}
    >
      {#if running}
        <PauseIcon class="size-4" aria-hidden="true" />
        {m.pomodoro_pause()}
      {:else}
        <PlayIcon class="size-4" aria-hidden="true" />
        {timer.status === 'paused' ? m.pomodoro_resume() : startName(timer.phase)}
      {/if}
    </Button>
    <IconButton
      label={m.pomodoro_skip()}
      data-testid="focus-skip"
      onclick={() => {
        session.skip();
      }}
    >
      <SkipForwardIcon aria-hidden="true" />
    </IconButton>
  </div>

  <p class="sr-only" role="status" data-testid="focus-news">
    {session.news ? newsText(session.news) : ''}
  </p>
  {#if timer.ended && timer.status === 'idle'}
    <p class="text-center text-sm" data-testid="focus-ended">
      {newsText({ kind: 'ended', phase: timer.ended.phase })}
    </p>
  {/if}
  {#if !session.kept}
    <p class="text-xs text-destructive" role="alert" data-testid="focus-not-kept">
      {m.pomodoro_not_kept()}
    </p>
  {/if}

  <FocusLengthPicker
    lengths={timer.lengths}
    disabled={timer.status !== 'idle'}
    onChoose={(lengths: FocusLengths) => {
      session.choose(lengths);
    }}
  />

  {#if session.tracker}
    <label class="flex items-center justify-between gap-3 text-sm">
      <span class="grid gap-0.5">
        {m.pomodoro_track()}
        <span class="text-xs text-muted-foreground">{m.pomodoro_track_about()}</span>
      </span>
      <Switch
        checked={timer.tracks}
        disabled={running}
        data-testid="focus-track"
        onCheckedChange={(tracks: boolean) => {
          session.track(tracks);
        }}
      />
    </label>
    <FocusRecords {session} />
  {/if}
</section>
