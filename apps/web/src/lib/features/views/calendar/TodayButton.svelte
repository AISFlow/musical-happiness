<!--
  "Today", in the row above a calendar and a Gantt chart: brings today into
  view. It is always there; while today is not among the days in view it stands
  out, and a screen reader hears which day it goes to.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { CalendarDate } from '$lib/logic/dates.ts';
  import type { Days } from '$lib/logic/dependencies.ts';
  import { displayDay } from '$lib/logic/format.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    /** Today on the reader's calendar. */
    today: CalendarDate;
    /** The days in view; undefined before that is known. */
    shown: Days | undefined;
    locale: string;
    testId: string;
    ontoday: () => void;
  }

  let { today, shown, locale, testId, ontoday }: Props = $props();

  const away = $derived(shown !== undefined && (today < shown.first || today > shown.last));
</script>

<Button
  variant={away ? 'default' : 'outline'}
  data-testid={testId}
  data-away={away ? '' : undefined}
  aria-label={away ? m.calendar_today_jump({ day: displayDay(today, locale) }) : undefined}
  class="roomy:h-touch roomy:px-3"
  onclick={ontoday}
>
  {m.calendar_today()}
</Button>
