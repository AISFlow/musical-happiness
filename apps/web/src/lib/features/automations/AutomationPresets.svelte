<!--
  The templates a new rule may start from, each with the sentence of what it
  would do on this board, or with what the board lacks for it: that one is off.
  Pressing one fills in the rule under them, which nothing saves yet. What it
  took the place of, where somebody had written in it, is offered back.
-->
<script lang="ts">
  import { tick } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';

  import type { Preset, PresetRule } from './presets.ts';
  import type { RuleParts } from './rule-summary.ts';

  interface Props {
    presets: readonly Preset[];
    /** What a rule does, in words. */
    sentence: (rule: RuleParts) => string;
    onStart: (rule: PresetRule) => void;
    /** Brings back what the template took the place of; none where nothing was lost. */
    onUndo?: (() => void) | undefined;
  }

  let { presets, sentence, onStart, onUndo }: Props = $props();

  /** What came of the last press, for the status line. */
  let said = $state('');
  let status = $state<HTMLElement | null>(null);
  let result = $state<HTMLElement | null>(null);

  async function start(preset: Preset): Promise<void> {
    if (!preset.rule) return;
    onStart(preset.rule);
    said = m.automations_preset_used({ name: preset.title });
    await tick();
    // On a phone the list fills the screen: what was filled in is under it. jsdom has no scrolling.
    if (typeof result?.scrollIntoView === 'function') result.scrollIntoView({ block: 'nearest' });
  }
</script>

<div class="start">
  <details class="presets" open data-testid="automation-presets">
    <summary class="text-sm font-semibold">{m.automations_presets()}</summary>
    <p class="text-sm text-muted-foreground">{m.automations_presets_lead()}</p>
    <ul>
      {#each presets as preset (`${preset.id} ${preset.part ?? ''} ${preset.option ?? ''}`)}
        <li>
          <button
            type="button"
            class="preset"
            disabled={!preset.rule}
            data-testid="automation-preset"
            data-preset={preset.id}
            onclick={() => void start(preset)}
          >
            <span class="text-sm font-medium">{preset.title}</span>
            <span class="text-sm text-muted-foreground">
              {preset.rule ? sentence(preset.rule) : preset.needs}
            </span>
          </button>
        </li>
      {/each}
    </ul>
  </details>
  <!-- Out of the list, and there from the start: said also while the list is folded. -->
  <div class="result" bind:this={result}>
    <p
      bind:this={status}
      class="text-sm"
      role="status"
      tabindex="-1"
      data-testid="automation-preset-said"
    >
      {said}
    </p>
    {#if onUndo}
      <Button
        variant="outline"
        class="min-h-touch"
        data-testid="automation-preset-undo"
        onclick={() => {
          onUndo();
          said = m.automations_preset_undone();
          // The button goes with what it brought back: the focus stays here.
          status?.focus();
        }}
      >
        {m.automations_preset_undo()}
      </Button>
    {/if}
  </div>
</div>

<style>
  .start {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
  }
  .presets {
    min-width: 0;
    padding: 0 0.75rem;
    border: 1px solid var(--border);
    border-radius: 0.625rem;
  }
  .presets[open] {
    padding-bottom: 0.75rem;
  }
  summary {
    display: list-item;
    padding: 0.75rem 0;
    line-height: 1.25rem;
    cursor: pointer;
  }
  ul {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.375rem;
    margin-top: 0.5rem;
  }
  .preset {
    display: grid;
    gap: 0.125rem;
    width: 100%;
    min-height: 2.75rem;
    padding: 0.5rem 0.625rem;
    border: 1px solid var(--border);
    border-radius: 0.5rem;
    text-align: start;
    overflow-wrap: anywhere;
  }
  .preset:hover:enabled {
    border-color: var(--input-border);
    background: var(--accent);
  }
  .preset:disabled {
    border-style: dashed;
    cursor: default;
  }
  .preset:disabled > :first-child {
    color: var(--muted-foreground);
  }
  summary:focus-visible,
  .preset:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  .result {
    /* Scrolled to, it shows the start of the rule under it as well. */
    scroll-margin-block-end: 14rem;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
  }
  /* Kept in the page while empty, as a live region made with its words is often not read. */
  .result:has(p:not(:empty)) {
    margin-top: 0.5rem;
  }
</style>
