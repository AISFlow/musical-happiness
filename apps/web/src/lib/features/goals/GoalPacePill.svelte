<!--
  How a goal keeps pace, as a word on the colour of its state, and beside it the days it has
  left. The light of its last check-in is an outlined badge (`GoalStatusBadge`): that one is
  what its people say, this one what its days and its progress say.
-->
<script lang="ts">
  import type { GoalPace } from '$lib/logic/goal-forecast.ts';

  import { leftText, PACE_LABELS } from './goal-pace-words.ts';

  let { pace }: { pace: GoalPace } = $props();

  const left = $derived(leftText(pace));
</script>

<span class="pill" data-pace={pace.state} data-testid="goal-pace">{PACE_LABELS[pace.state]()}</span>
{#if left}<span>{left}</span>{/if}

<style>
  .pill {
    flex: 0 0 auto;
    padding: 0 0.5rem;
    border-radius: 999px;
    background: var(--option-gray);
    color: var(--foreground);
    font-size: 0.75rem;
    line-height: 1.25rem;
    white-space: nowrap;
  }
  [data-pace='on_track'] {
    background: var(--option-green);
  }
  [data-pace='at_risk'] {
    background: var(--option-yellow);
  }
  [data-pace='behind'] {
    background: var(--option-red);
  }
  [data-pace='completed'] {
    background: var(--option-blue);
  }
</style>
