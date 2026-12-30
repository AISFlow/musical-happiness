<!--
  The table of contents of a published site: a wiki's pages under one another, or a
  board's cards, each a link to its page; the one open is marked. A branch folds. Above
  them are the headings of the page open, on a screen with no room for them beside it.
-->
<script lang="ts">
  import { tick } from 'svelte';
  import { MediaQuery, SvelteSet } from 'svelte/reactivity';

  import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { pageRows, type PageTreeNode } from '$lib/logic/page-tree.ts';

  import SiteOutline from './SiteOutline.svelte';
  import type { PageSections } from './page-sections.svelte.ts';
  import type { OutlineHeading } from './site-outline.ts';
  import type { SiteEntry } from './site-view.svelte.ts';

  interface Props {
    tree: PageTreeNode<SiteEntry>[];
    /** The page or the card open, if any. */
    current: string | undefined;
    hrefOf: (id: string) => string;
    /** The sections of the page open. */
    sections: PageSections;
    /** Whether the contents cover the page, as a drawer does. */
    covers: boolean;
    onopen: (id: string) => void;
    /** Closes contents that cover the page, which then takes the focus. */
    onclose: () => void;
  }

  let { tree, current, hrefOf, sections, covers, onopen, onclose }: Props = $props();

  const folded = new SvelteSet<string>();
  const rows = $derived(pageRows(tree, (id) => !folded.has(id)));

  function toggle(id: string): void {
    if (folded.has(id)) folded.delete(id);
    else folded.add(id);
  }

  /** Whether the article lists its headings beside itself (SiteArticle.svelte). */
  const beside = new MediaQuery('min-width: 90rem');

  /** Goes to a section of the page open; contents that cover the page are closed for it. */
  async function goTo(heading: OutlineHeading): Promise<void> {
    const covered = covers;
    if (covered) {
      onclose();
      // The page takes the focus once nothing covers it.
      await tick();
    }
    sections.reveal(heading, covered);
  }
</script>

{#if sections.headings.length > 1 && !beside.current}
  <section class="sections" aria-label={m.site_on_this_page()} data-testid="site-contents-outline">
    <SiteOutline
      headings={sections.headings}
      reading={sections.reading}
      onpick={(heading: OutlineHeading) => void goTo(heading)}
    />
  </section>
{/if}

<ul class="contents" role="list">
  {#each rows as row (row.page.id)}
    <li class="row" style:--depth={row.depth}>
      {#if row.hasChildren}
        <button
          type="button"
          class="fold"
          aria-expanded={row.open}
          aria-label={row.open ? m.site_contents_fold() : m.site_contents_unfold()}
          onclick={() => {
            toggle(row.page.id);
          }}
        >
          <ChevronRightIcon class={['size-4', row.open && 'rotate-90']} aria-hidden="true" />
        </button>
      {:else}
        <span class="fold" aria-hidden="true"></span>
      {/if}
      <a
        class="entry"
        href={hrefOf(row.page.id)}
        aria-current={row.page.id === current ? 'page' : undefined}
        data-testid="site-entry"
        onclick={(event: MouseEvent) => {
          if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) return;
          event.preventDefault();
          onopen(row.page.id);
        }}
      >
        {#if row.page.icon}<span aria-hidden="true">{row.page.icon}</span>{/if}
        <span class="title">{row.page.title || m.site_untitled()}</span>
      </a>
    </li>
  {/each}
</ul>

<style>
  .sections {
    max-block-size: 40dvh;
    overflow-y: auto;
    padding: 0.75rem;
    border-block-end: 1px solid var(--border);
  }
  .contents {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 1px;
    padding: 0.5rem;
    margin: 0;
    list-style: none;
  }
  .row {
    display: flex;
    align-items: center;
    padding-inline-start: calc(var(--depth) * 0.875rem);
  }
  .fold {
    display: inline-grid;
    place-items: center;
    flex: none;
    inline-size: 1.75rem;
    block-size: 1.75rem;
    border-radius: 6px;
    color: var(--muted-foreground);
  }
  button.fold:hover {
    background: var(--muted);
  }
  .entry {
    display: flex;
    flex: 1;
    min-inline-size: 0;
    align-items: center;
    gap: 0.375rem;
    min-block-size: 2rem;
    padding: 0.25rem 0.5rem;
    border-radius: 6px;
    color: var(--muted-foreground);
    text-decoration: none;
    word-break: keep-all;
  }
  .entry:hover {
    background: var(--muted);
    color: var(--foreground);
  }
  .entry[aria-current='page'] {
    background: var(--muted);
    color: var(--foreground);
    font-weight: 500;
  }
  .title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .fold:focus-visible,
  .entry:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  @media (max-width: 1023px), (pointer: coarse) {
    .entry,
    .fold {
      min-block-size: 44px;
    }
    .fold {
      inline-size: 44px;
    }
  }
</style>
