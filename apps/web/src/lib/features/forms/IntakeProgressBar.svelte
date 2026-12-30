<!--
  How many of the answers an intake form needs are given, over the form and in sight while
  it scrolls.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import type { IntakeProgress } from './intake-progress.ts';

  let { progress }: { progress: IntakeProgress } = $props();

  const text = $derived(
    m.intake_progress({
      answered: String(progress.answeredRequired),
      total: String(progress.totalRequired),
    }),
  );
</script>

<div class="progress">
  <div
    class="h-1.5 w-full overflow-hidden rounded-full bg-muted"
    role="progressbar"
    aria-label={m.intake_progress_label()}
    aria-valuemin={0}
    aria-valuemax={progress.totalRequired}
    aria-valuenow={progress.answeredRequired}
    aria-valuetext={text}
    data-testid="intake-progress"
  >
    <div
      class="given h-full rounded-full bg-primary transition-[width] duration-200 motion-reduce:transition-none"
      style:--given="{progress.percent}%"
    ></div>
  </div>
  <!-- The bar says it to a screen reader. -->
  <p class="text-xs text-muted-foreground" aria-hidden="true">{text}</p>
</div>

<style>
  .progress {
    position: sticky;
    inset-block-start: 0;
    z-index: 1;
    display: grid;
    gap: 0.25rem;
    padding-block: 0.5rem;
    background: var(--background);
    font-variant-numeric: tabular-nums;
  }
  .given {
    inline-size: var(--given);
  }
</style>
