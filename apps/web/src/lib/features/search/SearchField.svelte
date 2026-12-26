<!--
  The field of the search, a combobox that keeps the focus while the arrow keys
  choose among its rows, and beside it, where there are commands, the button
  that lists them alone: as `>` typed at the head of the field does.
-->
<script lang="ts">
  import SearchIcon from '@lucide/svelte/icons/search';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { MAX_SEARCH_CHARS } from '$lib/state/content-search.ts';

  import type { CommandPalette } from './command-palette.svelte.ts';

  interface Props {
    value: string;
    /** Whether bodies are searched too, and not titles alone. */
    searches: boolean;
    commands: CommandPalette | undefined;
    /** The list the field chooses in, and the row chosen; none where it is empty. */
    listId: string;
    activeId: string | undefined;
    onType: (text: string) => void;
    onToggle: () => void;
    onkeydown: (event: KeyboardEvent) => void;
  }

  let { value, searches, commands, listId, activeId, onType, onToggle, onkeydown }: Props =
    $props();

  let field = $state<HTMLInputElement | null>(null);

  export function focus(): void {
    field?.focus();
  }

  export function select(): void {
    field?.select();
  }

  const placeholder = $derived.by(() => {
    if (commands?.on) return m.command_placeholder();
    return searches ? m.search_placeholder() : m.search_placeholder_titles();
  });
</script>

<div class="bar">
  <div class="field relative">
    <SearchIcon
      class="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground"
      aria-hidden="true"
    />
    <input
      bind:this={field}
      type="search"
      role="combobox"
      data-testid="search-field"
      aria-label={commands?.on ? m.command_field() : m.search_field()}
      aria-expanded={activeId !== undefined}
      aria-controls={listId}
      aria-autocomplete="list"
      aria-activedescendant={activeId}
      autocomplete="off"
      spellcheck="false"
      enterkeyhint="go"
      maxlength={MAX_SEARCH_CHARS}
      {placeholder}
      {value}
      class="h-10 w-full min-w-0 rounded-lg border border-input-border bg-transparent pr-2.5 pl-8.5 text-base outline-none placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 dark:bg-input/30 roomy:h-touch"
      oninput={(event) => {
        onType(event.currentTarget.value);
      }}
      {onkeydown}
    />
  </div>
  {#if commands}
    <button
      type="button"
      class="mode"
      data-testid="command-mode"
      title={m.command_mode_hint()}
      aria-pressed={commands.on}
      onclick={() => {
        onToggle();
        field?.focus();
      }}
    >
      <span aria-hidden="true">&gt;</span>
      {m.command_mode()}
    </button>
  {/if}
</div>

<style>
  /* Its own rules, not the utilities': the boot's style sheet stays as it is. */
  .bar {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }

  .field {
    flex: 1;
    min-width: 0;
  }

  .mode {
    flex: none;
    height: 2.5rem;
    padding: 0 0.625rem;
    border: 1px solid var(--input-border);
    border-radius: var(--radius-lg);
    color: var(--muted-foreground);
    font-size: var(--text-xs);
  }

  .mode[aria-pressed='true'] {
    border-color: var(--primary);
    background-color: var(--primary);
    color: var(--primary-foreground);
  }

  .mode:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  /* As high as the field beside it, whose `roomy:` is this: the density chosen, or a finger. */
  :global([data-density='comfortable']) .mode {
    min-height: 2.75rem;
  }

  @media (pointer: coarse) {
    :global(html:not([data-density])) .mode {
      min-height: 2.75rem;
    }
  }
</style>
