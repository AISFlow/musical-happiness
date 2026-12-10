<!--
  The preview of an inline citation (CitationPreviewHost.svelte reads it):
  each key of the group, with the paper it names for the reader (its title,
  authors, year, venue and DOI) and a button that opens it in the library, or
  the words that no paper the reader sees has the key. It stands below the
  citation, or above it where there is no room below, within the window; the
  pointer may move onto it to press, and the keyboard into it (its host moves
  the focus); the focus leaving it closes it.
-->
<script lang="ts" module>
  import type { LibraryItemView } from '$lib/state/library-types.ts';

  /** One key of a citation, and the paper it names for the reader, if any. */
  export interface CitedKey {
    readonly key: string;
    readonly locator?: string | undefined;
    readonly item?: LibraryItemView | null | undefined;
    /** The reader's own private item of the key, which the key does not name here. */
    readonly shadowedOwn?: LibraryItemView | null | undefined;
  }
</script>

<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import { citationByline } from './citation-byline.ts';

  interface Props {
    /** Where the citation is on screen. */
    rect: DOMRect;
    /** What it is drawn in: the dialog of the citation, or the page's body. */
    within: HTMLElement;
    id: string;
    status: 'loading' | 'ready' | 'failed';
    cited: readonly CitedKey[];
    onOpen: (item: LibraryItemView) => void;
    onEnter: () => void;
    onLeave: () => void;
    onFocusOut: () => void;
  }

  let { rect, within, id, status, cited, onOpen, onEnter, onLeave, onFocusOut }: Props = $props();

  const WIDTH = 360;
  const GAP = 6;
  const MARGIN = 8;

  let height = $state(0);
  /**
   * Where the window's corner is for what is drawn fixed in `within`: a dialog moved
   * by a transform is the box such a child is placed in, not the window.
   */
  let origin = $state({ x: 0, y: 0 });

  const place = $derived.by(() => {
    const width = Math.min(WIDTH, window.innerWidth - 2 * MARGIN);
    const left = Math.min(Math.max(MARGIN, rect.left), window.innerWidth - width - MARGIN);
    const below = rect.bottom + GAP;
    const above = rect.top - GAP - height;
    const top = below + height > window.innerHeight - MARGIN && above > MARGIN ? above : below;
    return { left: left - origin.x, top: top - origin.y, width };
  });

  const label = $derived(cited.map((each) => `@${each.key}`).join('; '));

  /**
   * Moves the preview into `within`: the dialog of a card, whose hold on the focus
   * would take the focus back from anything outside it, or else the page's body, so
   * that nothing it is drawn in clips it. The preview takes the pointer back where a
   * dialog keeps the page from it (`pointer-events`), and a card stays open when it
   * is pressed (`data-citation-preview`, CardDialog.svelte).
   */
  function drawnIn(node: HTMLElement): () => void {
    within.append(node);
    const probe = document.createElement('div');
    probe.style.cssText = 'position:fixed;left:0;top:0;width:0;height:0;visibility:hidden';
    within.append(probe);
    const corner = probe.getBoundingClientRect();
    probe.remove();
    origin = { x: corner.left, y: corner.top };
    return () => {
      node.remove();
    };
  }

  function focusLeft(event: FocusEvent): void {
    const to = event.relatedTarget;
    if (!(to instanceof Node && event.currentTarget instanceof Node)) return;
    if (!event.currentTarget.contains(to)) onFocusOut();
  }
</script>

<div
  class="citation"
  role="dialog"
  tabindex="-1"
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
  onfocusout={focusLeft}
  {@attach drawnIn}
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
            {#if citationByline(item) !== ''}<p class="muted">{citationByline(item)}</p>{/if}
            {#if item.doi}<p class="muted">DOI: {item.doi}</p>{/if}
            {#if each.shadowedOwn}
              <p class="muted" data-testid="citation-preview-shadowed">
                {m.library_citation_shadowed({
                  title:
                    each.shadowedOwn.title || each.shadowedOwn.citekey || each.shadowedOwn.itemKey,
                })}
              </p>
            {/if}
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
  .open:focus-visible,
  .citation:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
</style>
