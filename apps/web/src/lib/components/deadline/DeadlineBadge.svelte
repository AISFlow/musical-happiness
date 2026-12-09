<!--
  A deadline whose day ends somewhere other than the reader's zone (UTC, or
  Anywhere on Earth): the zone as a badge, then the moment it ends on the
  reader's clock and how far that is, read again every minute while shown.
-->
<script lang="ts" module>
  import { createSubscriber } from 'svelte/reactivity';

  const tick = createSubscriber((update) => {
    const timer = setInterval(update, 60_000);
    return () => {
      clearInterval(timer);
    };
  });

  /** The clock, read again every minute while a badge shows it. */
  function minuteNow(): number {
    tick();
    return Date.now();
  }
</script>

<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { untilDeadline, type FixedDeadlineMode } from '$lib/logic/deadline.ts';
  import { displayDateTime, type HourCycle } from '$lib/logic/format.ts';

  interface Props {
    mode: FixedDeadlineMode;
    /** When it ends, in milliseconds since the epoch. */
    end: number;
    locale: string;
    /** The reader's time zone, which the moment is shown in. */
    timeZone: string;
    hourCycle?: HourCycle | undefined;
    /** The current moment; the clock, minute by minute, where it is left out. */
    now?: number | undefined;
  }

  let { mode, end, locale, timeZone, hourCycle, now }: Props = $props();

  const label = $derived(mode === 'aoe' ? m.deadline_badge_aoe() : m.deadline_badge_utc());
  const moment = $derived(now ?? minuteNow());
  const time = $derived(
    displayDateTime(end, { locale, timeZone, now: moment, ...(hourCycle ? { hourCycle } : {}) }),
  );
  const until = $derived(untilDeadline(end, moment, locale));
</script>

<span
  class="inline-flex max-w-full min-w-0 items-center gap-1 text-xs text-muted-foreground"
  title={m.deadline_badge_title({ time, until })}
  data-testid="deadline-badge"
  data-mode={mode}
>
  <span class="shrink-0 rounded bg-muted px-1.5 py-0.5 font-medium">{label}</span>
  <span class="min-w-0 truncate">{time} · {until}</span>
</span>
