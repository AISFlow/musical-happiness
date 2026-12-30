<!--
  What a rule did to a card, or would do: each property it sets as the value
  there was and the one there is after, side by side, by the names of its
  options and people; what it comments; whom it tells. One line each, in the
  order of the rule's actions.
-->
<script lang="ts">
  import type { AutomationEffect } from '$lib/state/board-automation-types.ts';

  import { effectText, isEmptyValue, type Names } from './rule-draft.ts';

  let { effects, names }: { effects: readonly AutomationEffect[]; names: Names } = $props();
</script>

{#snippet held(propertyId: string, value: unknown, side: 'before' | 'after')}
  <span class="value {side}" data-side={side} data-empty={isEmptyValue(value) || undefined}>
    {names.value(propertyId, value)}
  </span>
{/snippet}

<!-- Effects have no identity, and the list is never reordered: the place is the key. -->
{#each effects as effect, index (index)}
  <p class="min-w-0 break-words" data-effect={effect.type}>
    {#if effect.type === 'set'}
      <span class="font-medium">{names.property(effect.propertyId)}:</span>
      {@render held(effect.propertyId, effect.before, 'before')} →
      {@render held(effect.propertyId, effect.after, 'after')}
    {:else}
      {effectText(effect, names)}
      {#if effect.type === 'notified'}
        <span class="text-muted-foreground">({effect.userIds.map(names.person).join(', ')})</span>
      {/if}
    {/if}
  </p>
{/each}

<style>
  .value {
    display: inline;
    box-decoration-break: clone;
    -webkit-box-decoration-break: clone;
    padding: 0.0625rem 0.375rem;
    border: 1px solid var(--border);
    border-radius: 0.375rem;
    overflow-wrap: anywhere;
  }
  .before {
    background: var(--muted);
    color: var(--muted-foreground);
  }
  .after {
    border-color: var(--primary);
    background: color-mix(in oklab, var(--primary) 12%, transparent);
    font-weight: 500;
  }
  [data-empty] {
    border-style: dashed;
    font-style: italic;
  }
</style>
