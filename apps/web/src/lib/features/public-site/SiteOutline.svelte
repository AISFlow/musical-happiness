<!--
  The headings of the page open on a published site, each a button that goes to its
  section, and which of them is being read. A page with many has a field that narrows
  them, whose Enter goes to the first one left.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';
  import { hasText } from '$lib/logic/wiki-text-match.ts';

  import type { OutlineHeading } from './site-outline.ts';

  interface Props {
    headings: readonly OutlineHeading[];
    /** Which of the headings is being read, from 1; 0 for none. */
    reading: number;
    onpick: (heading: OutlineHeading) => void;
  }

  let { headings, reading, onpick }: Props = $props();

  /** From this many headings on, they can be narrowed. */
  const MANY = 6;

  let query = $state('');
  const narrows = $derived(headings.length >= MANY);
  const shown = $derived(
    narrows ? headings.filter((heading) => hasText(heading.text, query)) : headings,
  );
  const read = $derived(headings[reading - 1]);

  function onkeydown(event: KeyboardEvent): void {
    if (isComposing(event)) return;
    const [first] = shown;
    if (event.key === 'Enter' && first) {
      event.preventDefault();
      onpick(first);
    } else if (event.key === 'Escape' && query !== '') {
      // The words go first; pressed again, the key is the page's, which closes the contents.
      event.stopPropagation();
      event.preventDefault();
      query = '';
    }
  }
</script>

<div class="top">
  <p class="name">{m.site_on_this_page()}</p>
  {#if read}
    <p class="place" data-testid="site-outline-place">
      {m.site_outline_place({ place: String(reading), count: String(headings.length) })}
    </p>
  {/if}
</div>
{#if narrows}
  <input
    type="search"
    placeholder={m.site_outline_filter()}
    aria-label={m.site_outline_filter()}
    data-testid="site-outline-filter"
    bind:value={query}
    {onkeydown}
  />
{/if}
{#if shown.length > 0}
  <ul role="list">
    {#each shown as heading (heading.at)}
      <li style:--indent={Math.max(0, heading.level - 1)}>
        <button
          type="button"
          aria-current={heading === read ? 'location' : undefined}
          onclick={() => {
            onpick(heading);
          }}
        >
          {heading.text}
        </button>
      </li>
    {/each}
  </ul>
{:else}
  <p class="none" role="status">{m.site_outline_none()}</p>
{/if}

<style>
  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 0 0.5rem;
    margin-block-end: 0.5rem;
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }
  .name {
    font-weight: 500;
  }
  .place {
    font-variant-numeric: tabular-nums;
  }
  input {
    inline-size: 100%;
    min-block-size: 2.25rem;
    margin-block-end: 0.5rem;
    padding-inline: 0.625rem;
    border: 1px solid var(--input-border);
    border-radius: 8px;
    background: var(--background);
    color: var(--foreground);
    /* Smaller, and iOS zooms the page in on it. */
    font-size: 1rem;
  }
  input:focus-visible,
  button:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
  ul {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  button {
    inline-size: 100%;
    padding: 0.25rem 0.5rem;
    padding-inline-start: calc(0.5rem + var(--indent) * 0.75rem);
    border-radius: 6px;
    color: var(--muted-foreground);
    text-align: start;
    word-break: keep-all;
    overflow-wrap: anywhere;
  }
  button:hover {
    background: var(--muted);
    color: var(--foreground);
  }
  button[aria-current] {
    color: var(--foreground);
    font-weight: 500;
  }
  .none {
    padding-inline: 0.5rem;
    color: var(--muted-foreground);
    font-size: 0.875rem;
  }
  @media (pointer: fine) and (min-width: 1024px) {
    input {
      font-size: 0.875rem;
    }
  }
  @media (max-width: 1023px), (pointer: coarse) {
    input,
    button {
      min-block-size: 44px;
    }
  }
</style>
