<!--
  The headings of a long article, folded under one line until asked for: each goes to its
  place in the text (`onGo`). Buttons, not links to `#…`: the hash of the address is the
  highlight a card leads back to.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import type { OutlineEntry } from './reader-outline.ts';

  interface Props {
    entries: readonly OutlineEntry[];
    onGo: (at: number) => void;
  }

  let { entries, onGo }: Props = $props();

  /** Headings of the third level stand in only where one of the second is above them. */
  const nested = $derived(entries.some((entry) => entry.level === 2));
</script>

<details class="toc" data-testid="reader-outline">
  <summary>{m.reader_outline({ count: entries.length })}</summary>
  <nav aria-label={m.reader_outline_label()}>
    <ol>
      {#each entries as entry (entry.at)}
        <li class={[nested && entry.level === 3 && 'under']}>
          <button
            type="button"
            data-testid="reader-outline-entry"
            onclick={() => {
              onGo(entry.at);
            }}
          >
            {entry.text}
          </button>
        </li>
      {/each}
    </ol>
  </nav>
</details>

<style>
  .toc {
    margin-top: 0.75rem;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    font-size: 0.875rem;
  }

  summary {
    display: list-item;
    padding: 0.375rem 0.75rem;
    border-radius: var(--radius);
    color: var(--muted-foreground);
    font-weight: 500;
    cursor: pointer;
  }

  ol {
    max-height: 16rem;
    margin: 0;
    padding: 0 0.375rem 0.375rem;
    overflow-y: auto;
    overscroll-behavior: contain;
    list-style: none;
  }

  .under {
    padding-inline-start: 1rem;
  }

  button {
    display: block;
    width: 100%;
    padding: 0.3125rem 0.375rem;
    border-radius: calc(var(--radius) - 2px);
    line-height: 1.4;
    overflow-wrap: anywhere;
    text-align: start;
    cursor: pointer;
  }

  button:hover,
  summary:hover {
    background: var(--muted);
  }

  button:focus-visible,
  summary:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }

  /* Room for a finger (`>= 44px`), as the density asks for it. */
  :global([data-density='comfortable']) .toc :is(button, summary) {
    min-height: 2.75rem;
    padding-block: 0.6875rem;
  }

  @media (pointer: coarse) {
    :global(html:not([data-density])) .toc :is(button, summary) {
      min-height: 2.75rem;
      padding-block: 0.6875rem;
    }
  }
</style>
