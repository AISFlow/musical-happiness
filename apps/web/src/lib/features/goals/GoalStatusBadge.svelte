<!--
  Where a goal stands, as a traffic light: a dot of its colour and its word,
  so that the colour is never the only sign.
-->
<script lang="ts">
  import { toneOf } from '$lib/logic/goal-view.ts';
  import type { CheckinStatus, GoalStatus } from '$lib/state/goal-types.ts';

  import { statusLabel } from './goal-labels.ts';

  let { status }: { status: GoalStatus | CheckinStatus } = $props();
</script>

<span class="badge" data-tone={toneOf(status)} data-testid="goal-status-badge">
  <span class="dot" aria-hidden="true"></span>{statusLabel(status)}
</span>

<style>
  .badge {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    flex: 0 0 auto;
    border-radius: 999px;
    border: 1px solid var(--border);
    padding: 0.125rem 0.5rem;
    font-size: 0.75rem;
    line-height: 1.25rem;
    white-space: nowrap;
  }
  .dot {
    flex: 0 0 auto;
    width: 0.5rem;
    height: 0.5rem;
    border-radius: 999px;
    background: var(--muted-foreground);
  }
  [data-tone='green'] .dot {
    background: var(--option-green);
  }
  [data-tone='yellow'] .dot {
    background: var(--option-yellow);
  }
  [data-tone='red'] .dot {
    background: var(--option-red);
  }
  [data-tone='blue'] .dot {
    background: var(--option-blue);
  }
</style>
