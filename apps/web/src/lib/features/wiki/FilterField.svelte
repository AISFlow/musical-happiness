<!--
  A box that narrows a list as it is typed in: how much is left of the list is
  told at its end (`count`), beside a button that empties it, as Escape does.
-->
<script lang="ts">
  import SearchIcon from '@lucide/svelte/icons/search';
  import XIcon from '@lucide/svelte/icons/x';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';
  import { Input } from '$lib/ui/input/index.js';

  interface Props {
    value: string;
    label: string;
    /** What is left of the list, while something is typed. */
    count: string;
    testId: string;
    /** Enter or the down arrow: on to the list. */
    onEnter?: (() => void) | undefined;
  }

  let { value = $bindable(), label, count, testId, onEnter }: Props = $props();

  let field = $state<HTMLElement | null>(null);

  function clear(): void {
    value = '';
    field?.focus();
  }

  function onkeydown(event: KeyboardEvent): void {
    // While an input method is composing (Hangul, kana), these keys are its own.
    if (isComposing(event)) return;
    if (event.key === 'Escape' && value !== '') {
      // Once for the box; what it is in (a drawer) is closed by the next.
      event.preventDefault();
      event.stopPropagation();
      clear();
    } else if (onEnter && (event.key === 'Enter' || event.key === 'ArrowDown')) {
      event.preventDefault();
      onEnter();
    }
  }
</script>

<div class="field" role="search">
  <span class="glass" aria-hidden="true"><SearchIcon /></span>
  <Input
    bind:ref={field}
    bind:value
    type="text"
    inputmode="search"
    enterkeyhint="search"
    autocomplete="off"
    spellcheck="false"
    aria-label={label}
    placeholder={label}
    data-testid={testId}
    class="roomy:min-h-touch"
    {onkeydown}
  />
  <span class="count" role="status" data-testid="{testId}-count">
    {value.trim() === '' ? '' : count}
  </span>
  {#if value !== ''}
    <IconButton label={m.wiki_filter_clear()} data-testid="{testId}-clear" onclick={clear}>
      <XIcon />
    </IconButton>
  {/if}
</div>

<style>
  .field {
    position: relative;
    display: flex;
    min-width: 0;
    align-items: center;
    gap: 0.25rem;
  }
  .field :global(input) {
    flex: 1 1 auto;
    padding-inline-start: 2rem;
  }
  .glass {
    position: absolute;
    inset-inline-start: 0.5rem;
    display: grid;
    color: var(--muted-foreground);
    pointer-events: none;
  }
  .glass :global(svg) {
    width: 1rem;
    height: 1rem;
  }
  .count {
    flex: none;
    font-size: 0.75rem;
    color: var(--muted-foreground);
    font-variant-numeric: tabular-nums;
  }
  .count:empty {
    display: none;
  }
</style>
