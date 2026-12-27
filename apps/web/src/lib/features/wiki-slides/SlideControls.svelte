<!--
  The bar under the slides: turning them, how far the talk is, where the page
  is parted, the speaker's notes, all slides, the timer, the whole screen and
  the end. Each button says its key in its tooltip. One that does nothing now
  stays where it is and keeps the focus, so that the keys go on being heard.
-->
<script lang="ts">
  import ChevronLeftIcon from '@lucide/svelte/icons/chevron-left';
  import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';
  import LayoutGridIcon from '@lucide/svelte/icons/layout-grid';
  import MaximizeIcon from '@lucide/svelte/icons/maximize';
  import MinimizeIcon from '@lucide/svelte/icons/minimize';
  import NotebookTextIcon from '@lucide/svelte/icons/notebook-text';
  import PauseIcon from '@lucide/svelte/icons/pause';
  import PlayIcon from '@lucide/svelte/icons/play';
  import RotateCcwIcon from '@lucide/svelte/icons/rotate-ccw';
  import XIcon from '@lucide/svelte/icons/x';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';

  import type { FullScreen } from './full-screen.svelte.ts';
  import type { Talk, TalkTimer } from './talk.svelte.ts';

  interface Props {
    talk: Talk;
    timer: TalkTimer;
    screen: FullScreen;
    onEnd: () => void;
  }

  let { talk, timer, screen, onEnd }: Props = $props();

  const first = $derived(talk.at === 0);
  const last = $derived(talk.at === talk.count - 1);
  const timerLabel = $derived(
    timer.running ? m.wiki_slides_timer_pause() : m.wiki_slides_timer_start(),
  );
  const screenLabel = $derived(
    screen.on ? m.wiki_slides_full_screen_leave() : m.wiki_slides_full_screen(),
  );
  const OFF = 'opacity-60';
</script>

{#snippet split(mode: 'rule' | 'headings', label: string)}
  {@const off = mode === 'rule' && !talk.deck.divided}
  <Button
    variant={talk.deck.mode === mode ? 'secondary' : 'ghost'}
    class={[off && OFF]}
    aria-pressed={talk.deck.mode === mode}
    aria-disabled={off || undefined}
    title={off ? m.wiki_slides_split_none() : undefined}
    data-testid="wiki-slides-split-{mode}"
    onclick={() => {
      talk.splitAt(mode);
    }}
  >
    {label}
  </Button>
{/snippet}

<div
  class="progress"
  role="progressbar"
  aria-label={m.wiki_slides_number({ number: talk.at + 1, count: talk.count })}
  aria-valuemin={1}
  aria-valuemax={talk.count}
  aria-valuenow={talk.at + 1}
>
  <div style:width="{((talk.at + 1) / talk.count) * 100}%"></div>
</div>
<div class="bar" data-testid="wiki-slides-controls">
  <div class="group">
    <IconButton
      label={m.wiki_slides_previous()}
      tooltip="{m.wiki_slides_previous()} (←)"
      tooltipSide="top"
      class={[first && OFF]}
      aria-disabled={first || undefined}
      data-testid="wiki-slides-previous"
      onclick={() => {
        talk.turn(-1);
      }}
    >
      <ChevronLeftIcon />
    </IconButton>
    <p class="count" aria-live="polite" data-testid="wiki-slides-count">
      {talk.at + 1} / {talk.count}
    </p>
    <IconButton
      label={m.wiki_slides_next()}
      tooltip="{m.wiki_slides_next()} (→)"
      tooltipSide="top"
      class={[last && OFF]}
      aria-disabled={last || undefined}
      data-testid="wiki-slides-next"
      onclick={() => {
        talk.turn(1);
      }}
    >
      <ChevronRightIcon />
    </IconButton>
  </div>
  <div class="group" role="group" aria-label={m.wiki_slides_split()}>
    {@render split('rule', m.wiki_slides_split_rule())}
    {@render split('headings', m.wiki_slides_split_headings())}
  </div>
  <div class="group">
    <IconButton
      label={m.wiki_slides_notes()}
      tooltip="{m.wiki_slides_notes()} (N)"
      tooltipSide="top"
      variant={talk.notesOpen ? 'secondary' : 'ghost'}
      aria-pressed={talk.notesOpen}
      data-testid="wiki-slides-notes-toggle"
      onclick={() => {
        talk.notesOpen = !talk.notesOpen;
      }}
    >
      <NotebookTextIcon />
    </IconButton>
    <IconButton
      label={m.wiki_slides_grid()}
      tooltip="{m.wiki_slides_grid()} (G)"
      tooltipSide="top"
      data-testid="wiki-slides-grid-open"
      onclick={() => {
        talk.gridOpen = true;
      }}
    >
      <LayoutGridIcon />
    </IconButton>
  </div>
  <div class="group">
    <span
      class="count"
      role="timer"
      aria-label={m.wiki_slides_timer()}
      data-testid="wiki-slides-timer"
    >
      {timer.shown}
    </span>
    <IconButton
      label={timerLabel}
      tooltip="{timerLabel} (T)"
      tooltipSide="top"
      data-testid="wiki-slides-timer-toggle"
      onclick={timer.toggle}
    >
      {#if timer.running}<PauseIcon />{:else}<PlayIcon />{/if}
    </IconButton>
    <IconButton
      label={m.wiki_slides_timer_reset()}
      tooltipSide="top"
      data-testid="wiki-slides-timer-reset"
      onclick={timer.reset}
    >
      <RotateCcwIcon />
    </IconButton>
  </div>
  <div class="group">
    {#if screen.offered}
      <IconButton
        label={screenLabel}
        tooltipSide="top"
        data-testid="wiki-slides-full-screen"
        onclick={screen.toggle}
      >
        {#if screen.on}<MinimizeIcon />{:else}<MaximizeIcon />{/if}
      </IconButton>
    {/if}
    <IconButton
      label={m.wiki_slides_end()}
      tooltip="{m.wiki_slides_end()} (Esc)"
      tooltipSide="top"
      data-testid="wiki-slides-end"
      onclick={onEnd}
    >
      <XIcon />
    </IconButton>
  </div>
</div>

<style>
  .progress {
    height: 3px;
    flex: none;
    background: var(--muted);
  }
  .progress > div {
    height: 100%;
    background: var(--primary);
  }
  .bar {
    display: flex;
    flex: none;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.25rem 1rem;
    padding: 0.375rem 0.75rem calc(0.375rem + var(--safe-bottom));
  }
  .group {
    display: flex;
    align-items: center;
    gap: 0.25rem;
  }
  .count {
    min-width: 3.25rem;
    text-align: center;
    font-size: 0.875rem;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
</style>
