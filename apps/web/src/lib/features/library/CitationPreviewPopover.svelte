<!--
  The preview of an inline citation (CitationPreviewHost.svelte reads it):
  each key of the group, with the paper it names for the reader (its title,
  authors, year, venue and DOI) and a button that opens it in the library, or
  the words that no paper the reader sees has the key. It stands below the
  citation, or above it where there is no room below, within the window; the
  pointer may move onto it to press.
-->
<script lang="ts" module>
  import type { LibraryItemView } from '$lib/state/library-types.ts';

  /** One key of a citation, and the paper it names for the reader, if any. */
  export interface CitedKey {
    readonly key: string;
    readonly locator?: string | undefined;
    readonly item?: LibraryItemView | null | undefined;
  }
</script>

<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import { formatAuthors } from './snippet.ts';

  interface Props {
    /** Where the citation is on screen. */
    rect: DOMRect;
    id: string;
    status: 'loading' | 'ready' | 'failed';
    cited: readonly CitedKey[];
    onOpen: (item: LibraryItemView) => void;
    onEnter: () => void;
    onLeave: () => void;
  }

  let { rect, id, status, cited, onOpen, onEnter, onLeave }: Props = $props();

  const WIDTH = 360;
  const GAP = 6;
  const MARGIN = 8;

  let height = $state(0);

  const place = $derived.by(() => {
    const width = Math.min(WIDTH, window.innerWidth - 2 * MARGIN);
    const left = Math.min(Math.max(MARGIN, rect.left), window.innerWidth - width - MARGIN);
    const below = rect.bottom + GAP;
    const above = rect.top - GAP - height;
    const top = below + height > window.innerHeight - MARGIN && above > MARGIN ? above : below;
    return { left, top, width };
  });

  const label = $derived(cited.map((each) => `@${each.key}`).join('; '));

  /**
   * Moves the preview to the page's body: a card's dialog is above the workspace,
   * and what is under one is out of reach (as ReaderScreen's notice). The dialog
   * keeps the body from the pointer while it is open: the preview takes it back
   * (`pointer-events`), and the card stays open when it is pressed
   * (`data-citation-preview`, CardDialog.svelte).
   */
  function topLayer(node: HTMLElement): () => void {
    document.body.append(node);
    return () => {
      node.remove();
    };
  }

  function byline(item: LibraryItemView): string {
    return [formatAuthors(item.authors), item.year ? String(item.year) : '', item.venue ?? '']
      .filter((part) => part !== '')
      .join(' · ');
  }
</script>

<div
  class="citation"
  role="group"
  {id}
  aria-label={m.library_citation_preview({ citation: label })}
  data-testid="citation-preview"
  data-citation-preview
  style:left="{place.left}px"
  style:top="{place.top}px"
  style:width="{place.width}px"
  bind:clientHeight={height}
  onpointerenter={onEnter}
  onpointerleave={onLeave}
  {@attach topLayer}
>
  {#if status === 'loading'}
    <p class="muted" role="status">{m.library_citation_loading()}</p>
  {:else if status === 'failed'}
    <p class="muted" role="alert">{m.library_citation_failed()}</p>
  {:else}
    <ul>
      {#each cited as each, index (index)}
        <li data-testid="citation-preview-key">
          <p class="key">@{each.key}{each.locator ? `, ${each.locator}` : ''}</p>
          {#if each.item}
            {@const item = each.item}
            <p class="title">{item.title || item.citekey || item.itemKey}</p>
            {#if byline(item) !== ''}<p class="muted">{byline(item)}</p>{/if}
            {#if item.doi}<p class="muted">DOI: {item.doi}</p>{/if}
            <button
              type="button"
              class="open"
              data-testid="citation-preview-open"
              onclick={() => {
                onOpen(item);
              }}
            >
              {m.library_citation_open()}
            </button>
          {:else}
            <p class="muted" data-testid="citation-preview-unknown">
              {m.library_citation_unknown({ key: each.key })}
            </p>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .citation {
    position: fixed;
    z-index: 60;
    pointer-events: auto;
    max-height: min(24rem, calc(100dvh - 1rem));
    overflow-y: auto;
    overscroll-behavior: contain;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--popover);
    color: var(--popover-foreground);
    padding: 0.75rem 1rem;
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
  }
  p {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .key {
    font-size: 0.75rem;
    color: var(--muted-foreground);
  }
  .title {
    margin: 0.125rem 0 0.25rem;
    font-weight: 600;
  }
  .muted {
    font-size: 0.8125rem;
    color: var(--muted-foreground);
  }
  .open {
    margin-top: 0.375rem;
    min-height: 2rem;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--background);
    color: var(--foreground);
    padding: 0.25rem 0.75rem;
    font-size: 0.8125rem;
    cursor: pointer;
  }
  .open:hover {
    background: var(--muted);
  }
  .open:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
</style>
