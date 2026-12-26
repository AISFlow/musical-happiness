<!--
  "Copy schedule", in the row above a calendar and a Gantt chart: puts the dated
  cards of the days in view on the clipboard as a Markdown list (schedule.ts).
  What came of it is said over the top of the page for a while.
-->
<script lang="ts">
  import ClipboardListIcon from '@lucide/svelte/icons/clipboard-list';
  import { onDestroy } from 'svelte';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { copyWhenRead } from '$lib/editor/copy-text.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { CopyStatus } from '$lib/logic/view-copy-status.svelte.ts';

  import type { ScheduleCopy } from './schedule.ts';

  interface Props {
    /** The schedule of the days in view, worked out as it is asked for. */
    schedule: () => ScheduleCopy;
  }

  let { schedule }: Props = $props();

  const copying = new CopyStatus();
  onDestroy(() => {
    copying.stop();
  });

  function copy(): void {
    const { text, count } = schedule();
    void copying.copy(Promise.resolve(text), copyWhenRead, {
      copied: m.calendar_schedule_copied({ count }),
      refused: m.table_copy_refused(),
    });
  }
</script>

<IconButton
  label={m.calendar_copy_schedule()}
  data-testid="copy-schedule"
  data-print-hide
  class="shrink-0"
  onclick={copy}
>
  <ClipboardListIcon aria-hidden="true" />
</IconButton>
<div
  class="pointer-events-none fixed inset-x-0 top-[calc(var(--safe-top)+0.5rem)] z-60 flex justify-center px-3"
  data-print-hide
>
  <p
    role="status"
    data-testid="copy-schedule-status"
    class={copying.said
      ? 'rounded-full bg-foreground px-3 py-1 text-center text-sm font-medium text-background shadow-lg'
      : 'sr-only'}
  >
    {copying.said}
  </p>
</div>
