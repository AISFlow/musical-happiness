<!--
  Global top-bar pill for the single running personal timer.
  Clicking the pill navigates to the tracked card/unit (or My time when targetless);
  the stop button stops the timer immediately.

  Below a pane of `expanded` the bar has no room for it beside its tools: it has a
  row of its own under them, where it says its kind and target from `columns` on.
  From `expanded` it stands in the bar and leaves the room to the title there: the
  dot, the clock and the stop button, from `header` the target too (where a finger
  needs larger buttons, from `wide`), from `wide` the kind. What does not show is
  in the link's name.
-->
<script lang="ts">
  import SquareIcon from '@lucide/svelte/icons/square';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { formatTimerClock } from '$lib/logic/time.ts';
  import type { TimeEntry } from '$lib/state/time-types.ts';

  import { KIND_BADGE_CLASS, kindLabel, pillTargetLabel } from './time-labels.ts';

  interface Props {
    entry: TimeEntry;
    elapsedMs: number;
    busy: boolean;
    href: string;
    onOpen: () => void;
    onStop: () => void;
  }

  let { entry, elapsedMs, busy, href, onOpen, onStop }: Props = $props();

  const label = $derived(pillTargetLabel(entry));
  const clock = $derived(formatTimerClock(elapsedMs));

  function handleOpen(event: MouseEvent): void {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    onOpen();
  }
</script>

<div class="flex w-full items-center border-t py-1 @expanded/pane:contents">
  <div
    data-testid="active-timer-pill"
    class="flex max-w-full shrink-0 items-center overflow-hidden rounded-full border border-destructive/40 bg-destructive/10 text-xs text-foreground @expanded/pane:max-w-44 @wide/pane:max-w-72"
  >
    <a
      {href}
      data-testid="active-timer-link"
      aria-label={m.time_pill_open({ target: label })}
      title={label}
      class="flex min-w-0 items-center gap-1.5 py-1 pr-1.5 pl-2.5 transition-colors hover:bg-destructive/15 focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-ring roomy:min-h-touch"
      onclick={handleOpen}
    >
      <span class="relative flex size-2 shrink-0" aria-hidden="true">
        <span
          class="absolute inline-flex size-full animate-ping rounded-full bg-destructive opacity-75 motion-reduce:hidden"
        ></span>
        <span class="relative inline-flex size-2 rounded-full bg-destructive"></span>
      </span>
      <span
        class={[
          'hidden shrink-0 rounded-full border px-1.5 py-0 text-[0.6875rem] leading-4 font-medium @columns/pane:inline-block @expanded/pane:hidden @wide/pane:inline-block',
          KIND_BADGE_CLASS[entry.kind],
        ]}
        data-testid="active-timer-kind"
      >
        {kindLabel(entry.kind)}
      </span>
      <span
        class="hidden min-w-0 truncate font-medium @columns/pane:block @expanded/pane:hidden @header/pane:block roomy:@expanded/pane:@max-wide/pane:hidden"
        data-testid="active-timer-title"
      >
        {label}
      </span>
      <span
        class="shrink-0 font-mono text-[0.75rem] font-semibold text-destructive tabular-nums"
        data-testid="active-timer-elapsed"
      >
        {clock}
      </span>
    </a>
    <button
      type="button"
      data-testid="active-timer-stop"
      aria-label={m.time_stop_timer()}
      title={m.time_stop_timer()}
      disabled={busy}
      class="grid size-7 shrink-0 place-items-center border-l border-destructive/25 text-destructive transition-colors hover:bg-destructive/20 focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-ring disabled:opacity-50 roomy:size-touch"
      onclick={onStop}
    >
      <SquareIcon class="size-3 fill-current" aria-hidden="true" />
    </button>
  </div>
</div>
