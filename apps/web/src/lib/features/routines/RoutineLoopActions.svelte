<!--
  What a routine of today is taken on with: a place in the reader's plan of today, once and
  while it is not done yet, and their focus timer. Planned, the first says so and does nothing
  more: the plan itself is changed on the page of today.
-->
<script lang="ts">
  import CalendarCheckIcon from '@lucide/svelte/icons/calendar-check';
  import CalendarPlusIcon from '@lucide/svelte/icons/calendar-plus';
  import TimerIcon from '@lucide/svelte/icons/timer';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    title: string;
    done: boolean;
    planned: boolean;
    /** Waiting for its turn at the plan, and not disabled: that would drop the focus. */
    planning: boolean;
    onPlan: () => void;
    onFocus: () => void;
  }

  let { title, done, planned, planning, onPlan, onFocus }: Props = $props();
</script>

<div class="loop">
  {#if planned || !done}
    <Button
      variant="outline"
      size="sm"
      class={['roomy:min-h-touch', !planned && 'aria-disabled:opacity-50']}
      aria-busy={planning}
      aria-disabled={planned || planning ? 'true' : undefined}
      data-testid="routine-plan"
      onclick={() => {
        if (!planned) onPlan();
      }}
    >
      {#if planned}
        <CalendarCheckIcon aria-hidden="true" />
        {m.routine_planned_today()}
      {:else}
        <CalendarPlusIcon aria-hidden="true" />
        {m.routine_plan_today()}
      {/if}
      <span class="sr-only">{title}</span>
    </Button>
  {/if}
  <Button
    variant="outline"
    size="sm"
    class="roomy:min-h-touch"
    data-testid="routine-focus"
    onclick={onFocus}
  >
    <TimerIcon aria-hidden="true" />
    {m.routine_focus()}
    <span class="sr-only">{title}</span>
  </Button>
</div>

<style>
  .loop {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
</style>
