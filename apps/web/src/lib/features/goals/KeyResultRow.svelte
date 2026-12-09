<!--
  A key result of the goal on the page. One kept by hand is moved with a
  slider or typed in, each value sent when it is let go (`GoalsStore.setValue`,
  one at a time); one read from a board or from time says it is live, and
  links to the board for a reader who reads it. A reader who cannot read the
  source is told that the value is the one last synced, and nothing of it.
-->
<script lang="ts">
  import Trash2Icon from '@lucide/svelte/icons/trash-2';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { keyResultFigure, sliderStep, wholePercent } from '$lib/logic/goal-view.ts';
  import type { KeyResultView } from '$lib/state/goal-types.ts';

  import { sourceLabel } from './goal-labels.ts';

  interface Props {
    kr: KeyResultView;
    /** The address of a board or course, for a live key result the reader reads the source of. */
    containerHref: (containerId: string) => string;
    onOpenContainer: (containerId: string) => void;
    onValue: (value: number) => void;
    onRemove: () => void;
  }

  let { kr, containerHref, onOpenContainer, onValue, onRemove }: Props = $props();

  const uid = $props.id();
  /** The value shown: the stored one, or the one being moved to until it is saved. */
  let value = $derived(kr.currentValue);
  /** The value last sent to the server, or the stored one; lets reverting mid-flight send. */
  let lastCommitted = $derived(kr.currentValue);
  const low = $derived(Math.min(kr.startValue, kr.targetValue));
  const high = $derived(Math.max(kr.startValue, kr.targetValue));
  const percent = $derived(wholePercent(kr.progressPercent));
  const manual = $derived(kr.sourceKind === 'manual');

  function commit(next: number): void {
    if (!Number.isFinite(next) || next === lastCommitted) return;
    value = next;
    lastCommitted = next;
    onValue(next);
  }
</script>

<li class="kr" data-testid="key-result" data-kr-id={kr.id}>
  <div class="top">
    <span class="title" id="{uid}-title">{kr.title}</span>
    <span class="figure">{keyResultFigure({ ...kr, currentValue: value }, getLocale())}</span>
    <button
      type="button"
      class="remove"
      aria-label={m.goals_kr_delete({ title: kr.title })}
      onclick={onRemove}
    >
      <Trash2Icon class="size-4" aria-hidden="true" />
    </button>
  </div>
  <div class="bar" aria-hidden="true"><span class="fill" style:width="{percent}%"></span></div>
  {#if manual}
    <div class="controls">
      <input
        type="range"
        min={low}
        max={high}
        step={sliderStep(kr.startValue, kr.targetValue)}
        {value}
        aria-labelledby="{uid}-title"
        aria-valuetext={keyResultFigure({ ...kr, currentValue: value }, getLocale())}
        data-testid="key-result-slider"
        oninput={(event) => {
          value = event.currentTarget.valueAsNumber;
        }}
        onchange={(event) => {
          commit(event.currentTarget.valueAsNumber);
        }}
      />
      <input
        type="number"
        class="quick"
        step="any"
        {value}
        aria-label={m.goals_kr_value({ title: kr.title })}
        data-testid="key-result-input"
        onchange={(event) => {
          commit(event.currentTarget.valueAsNumber);
        }}
      />
    </div>
  {:else if kr.sourceReadable}
    <p class="source">
      <span class="live" data-testid="key-result-live">{m.goals_kr_live()}</span>
      {#if kr.sourceContainerId && kr.sourceTitle}
        {@const sourceId = kr.sourceContainerId}
        <a
          href={containerHref(sourceId)}
          onclick={(event: MouseEvent) => {
            if (event.defaultPrevented || event.button !== 0) return;
            if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
            event.preventDefault();
            onOpenContainer(sourceId);
          }}
        >
          {kr.sourceTitle}
        </a>
      {/if}
      <span>{sourceLabel(kr.sourceKind)}</span>
    </p>
  {:else}
    <p class="source" data-testid="key-result-snapshot">{m.goals_kr_hidden_source()}</p>
  {/if}
</li>

<style>
  .kr {
    display: grid;
    gap: 0.375rem;
    padding: 0.625rem 0;
    border-bottom: 1px solid var(--border);
  }
  .top {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }
  .title {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .figure {
    font-variant-numeric: tabular-nums;
    font-size: 0.875rem;
    color: var(--muted-foreground);
    white-space: nowrap;
  }
  .remove {
    display: inline-grid;
    place-items: center;
    width: 2.75rem;
    height: 2.75rem;
    margin: -0.5rem -0.5rem -0.5rem 0;
    border-radius: var(--radius);
    color: var(--muted-foreground);
  }
  .remove:hover {
    background: var(--accent);
    color: var(--foreground);
  }
  .bar {
    height: 0.375rem;
    border-radius: 999px;
    background: var(--muted);
    overflow: hidden;
  }
  .fill {
    display: block;
    height: 100%;
    background: var(--primary);
  }
  .controls {
    display: flex;
    align-items: center;
    gap: 0.75rem;
  }
  input[type='range'] {
    flex: 1;
    min-width: 0;
    min-height: 2.75rem;
    accent-color: var(--primary);
  }
  .quick {
    width: 6rem;
    min-height: 2.75rem;
    padding: 0 0.5rem;
    border: 1px solid var(--input-border);
    border-radius: var(--radius);
    background: var(--background);
    font-variant-numeric: tabular-nums;
  }
  .source {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.25rem 0.5rem;
    margin: 0;
    font-size: 0.75rem;
    color: var(--muted-foreground);
  }
  .source a {
    display: inline-flex;
    align-items: center;
    min-height: 2.75rem;
    color: var(--primary);
    text-decoration: underline;
  }
  .live {
    border-radius: 999px;
    padding: 0 0.5rem;
    background: var(--option-green);
    color: var(--foreground);
    font-weight: 500;
  }
</style>
