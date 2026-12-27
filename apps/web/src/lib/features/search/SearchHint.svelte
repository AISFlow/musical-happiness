<!-- Said while nothing is typed: what the search finds, and the way to forget what was opened last. -->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  interface Props {
    /** Whether bodies are searched, or titles alone. */
    searches: boolean;
    /** Forgets what was opened last; none where nothing of it is shown. */
    onForget?: (() => void) | undefined;
  }

  let { searches, onForget }: Props = $props();
</script>

{#if onForget}
  <button type="button" class="clear" data-testid="search-clear-recent" onclick={onForget}>
    {m.command_clear_recent()}
  </button>
{/if}
<p class="px-2 py-3 text-muted-foreground" data-testid="search-hint">
  {searches ? m.search_hint() : m.search_hint_titles()}
</p>

<style>
  /* Its own rules, not the utilities': the boot's style sheet stays as it is. */
  .clear {
    padding: 0.5rem;
    border-radius: var(--radius-md);
    color: var(--muted-foreground);
    font-size: var(--text-xs);
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .clear:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  /* Roomy as the `roomy:` variant is: the density chosen, or a finger where none is. */
  :global([data-density='comfortable']) .clear {
    min-height: 2.75rem;
  }

  @media (pointer: coarse) {
    :global(html:not([data-density])) .clear {
      min-height: 2.75rem;
    }
  }
</style>
