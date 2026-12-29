<!--
  Above the goals, how those listed keep pace: a bar of their shares, and a pill for each pace
  one of them is at, which lists those alone. Pressed again, or by "All" of the toolbar, the
  list has all of them back.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { PACE_STATES, type PaceState } from '$lib/logic/goal-forecast.ts';

  import { PACE_LABELS } from './goal-pace-words.ts';

  interface Props {
    counts: Readonly<Record<PaceState, number>>;
    chosen: PaceState | undefined;
    onPace: (pace: PaceState | undefined) => void;
  }

  let { counts, chosen, onPace }: Props = $props();

  const uid = $props.id();
  // The one chosen stays, for it to be pressed again, when the last goal at it has gone.
  const shown = $derived(PACE_STATES.filter((pace) => counts[pace] > 0 || pace === chosen));
</script>

{#if shown.length > 0}
  <section class="strip" aria-labelledby="{uid}-label" data-testid="goal-pace-strip">
    <h2 id="{uid}-label">{m.goal_pace_label()}</h2>
    <div class="bar" aria-hidden="true">
      {#each shown as pace (pace)}
        <span data-pace={pace} style:flex-grow={counts[pace]}></span>
      {/each}
    </div>
    <div class="pills" role="group" aria-label={m.goal_pace_filter()}>
      {#each shown as pace (pace)}
        <button
          type="button"
          aria-pressed={chosen === pace}
          data-testid="goal-pace-{pace}"
          onclick={() => {
            onPace(chosen === pace ? undefined : pace);
          }}
        >
          <span class="dot" data-pace={pace} aria-hidden="true"></span>
          {PACE_LABELS[pace]()}
          <span class="n">{counts[pace]}</span>
        </button>
      {/each}
    </div>
  </section>
{/if}

<style>
  .strip {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.375rem 0.75rem;
    margin-top: 0.625rem;
  }
  h2 {
    margin: 0;
    color: var(--muted-foreground);
    font-size: 0.75rem;
    font-weight: 500;
  }
  .bar {
    display: flex;
    flex: 1 1 6rem;
    gap: 2px;
    max-width: 16rem;
    height: 0.5rem;
    overflow: hidden;
    border-radius: 999px;
  }
  .bar span {
    flex: 0 1 0;
  }
  .pills {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem;
  }
  button {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    min-height: 2.75rem;
    padding: 0 0.875rem;
    border: 1px solid var(--border);
    border-radius: 999px;
    font-size: 0.875rem;
  }
  button[aria-pressed='true'] {
    border-color: var(--primary);
    background: var(--primary);
    color: var(--primary-foreground);
  }
  button:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .dot {
    flex: 0 0 auto;
    width: 0.5rem;
    height: 0.5rem;
    border-radius: 999px;
  }
  .n {
    font-variant-numeric: tabular-nums;
    opacity: 0.75;
  }
  [data-pace] {
    background: var(--option-gray);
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
