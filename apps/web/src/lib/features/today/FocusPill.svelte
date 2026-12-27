<!--
  The focus timer in the bar while the reader is on another page: the time left
  of the stretch under way, which leads back to the hub of today. It has the
  shape of the time log's own pill beside it (`time/ActiveTimerPill.svelte`).
-->
<script lang="ts">
  import TimerIcon from '@lucide/svelte/icons/timer';

  import { m } from '$lib/i18n/paraglide/messages.js';

  import type { FocusSession } from './focus-session.svelte.ts';
  import { countdown, phaseName } from './focus-text.ts';

  interface Props {
    session: FocusSession;
    href: string;
    onOpen: () => void;
  }

  let { session, href, onOpen }: Props = $props();

  const timer = $derived(session.state);
</script>

<div class="flex w-full items-center border-t py-1 @expanded/pane:contents">
  <a
    {href}
    class="flex min-w-0 shrink-0 items-center gap-1.5 rounded-full border px-2.5 py-1 text-xs hover:bg-muted roomy:min-h-touch"
    aria-label={m.pomodoro_pill_open({ phase: phaseName(timer.phase) })}
    title={phaseName(timer.phase)}
    data-testid="focus-pill"
    onclick={(event) => {
      if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
        return;
      }
      event.preventDefault();
      onOpen();
    }}
  >
    <TimerIcon class="size-3.5" aria-hidden="true" />
    <span class="tabular-nums" class:opacity-60={timer.status === 'paused'}>
      {countdown(session.remainingMs)}
    </span>
  </a>
</div>
