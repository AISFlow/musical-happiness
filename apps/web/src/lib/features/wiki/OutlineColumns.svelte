<!--
  A page with its outline beside it, at its right, where the page's column
  has room for both: the page keeps its width while the room allows (in the
  middle, moved to the left only as far as the outline needs), and gives up
  some of it where the room is short; the outline stays in sight as the page
  scrolls, no taller than what shows of the column. Its head folds it away
  (`PageOutline.setFolded`), the focus going to the button that puts it back.

  The page is laid out for the outline beside it wherever the outline would
  stand there, also while the page has too few headings for one: it does not
  move as a second heading is written or taken out. Its element is the same
  in either layout: an editor in it is not made anew when the outline comes,
  goes or is folded.

  What stands with the outline (`aside`, the page's local graph) shares its
  column: on a wide screen (1440px and more) below it, in sight; on a
  narrower one behind a tab beside the outline's (`목차 | 로컬 그래프`); alone
  where the page has too few headings for an outline. Where the column has no
  room (a phone, a page beside another), it is below the page, folded until
  opened, and drawn only once opened.
-->
<script lang="ts">
  import PanelRightCloseIcon from '@lucide/svelte/icons/panel-right-close';
  import { tick, type Snippet } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';

  import OutlineNav from './OutlineNav.svelte';
  import type { PageOutline } from './page-outline.svelte.ts';
  import './wiki-wide.css';

  interface Props {
    outline: PageOutline;
    /** The identifier of the outline; the button that puts it back is told it (`OutlineButton`). */
    id: string;
    /** Expands the page column across the full available width instead of capping at `outline.page` rem. */
    wide?: boolean;
    /** What shares the outline's column: the page's local graph. */
    aside?: Snippet | undefined;
    children: Snippet;
  }

  let { outline, id, wide = false, aside, children }: Props = $props();

  /** A screen wide enough to keep what is aside in sight below the outline. */
  const roomy = new MediaQuery('min-width: 1440px');
  /** The tab shown in the column where what is aside is behind one. */
  let tab = $state<'outline' | 'aside'>('outline');
  /** What is aside is opened below the page, where the column has no room. */
  let belowOpen = $state(false);

  /** Laid out for the outline beside the page. */
  const laidOut = $derived(outline.where === 'side');
  const beside = $derived(outline.mode === 'side');
  /** The column at the right is drawn: for the outline, or for what is aside where there is room. */
  const column = $derived(beside || (laidOut && aside !== undefined));
  /** What is aside is behind a tab beside the outline's. */
  const tabbed = $derived(beside && aside !== undefined && !roomy.current);
  const columnsTemplate = $derived.by(() => {
    if (!laidOut) return undefined;
    if (wide) {
      return column ? `0px minmax(0, 1fr) ${outline.side}rem` : '0px minmax(0, 1fr) 0px';
    }
    return `minmax(0, 1fr) min(${outline.page}rem, 100% - ${outline.side}rem) minmax(${outline.side}rem, 1fr)`;
  });

  async function fold(): Promise<void> {
    outline.setFolded(true);
    await tick();
    document.getElementById(`${id}-button`)?.focus();
  }

  /** The arrow keys move between the two tabs, and the focus with them. */
  function tabKey(event: KeyboardEvent): void {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
    event.preventDefault();
    tab = tab === 'outline' ? 'aside' : 'outline';
    void tick().then(() => document.getElementById(`${id}-tab-${tab}`)?.focus());
  }
</script>

{#snippet foldButton()}
  <IconButton
    label={m.wiki_outline_fold()}
    class="text-muted-foreground"
    data-testid="fold-page-outline"
    onclick={() => void fold()}
  >
    <PanelRightCloseIcon />
  </IconButton>
{/snippet}

{#snippet tabs()}
  <div class="tabs" role="tablist" tabindex="-1" onkeydown={tabKey}>
    {#each [['outline', m.wiki_outline()], ['aside', m.graph_local_title()]] as const as [name, label] (name)}
      <button
        type="button"
        role="tab"
        class="tab"
        id="{id}-tab-{name}"
        aria-selected={tab === name}
        aria-controls={name === 'outline' ? id : `${id}-aside`}
        tabindex={tab === name ? 0 : -1}
        data-testid="outline-tab-{name}"
        onclick={() => {
          tab = name;
        }}
      >
        {label}
      </button>
    {/each}
  </div>
{/snippet}

<div data-outline-columns class={[laidOut && 'grid']} style:grid-template-columns={columnsTemplate}>
  {#if column}
    <div
      class="side wiki-wide-aside sticky top-0 col-start-3 row-start-1 flex min-h-0 max-w-64 flex-col self-start pt-6 pr-4 pb-4"
      style:max-height="{outline.height}px"
      data-testid={beside ? 'page-outline-beside' : 'page-aside-column'}
    >
      {#if beside && (!tabbed || tab === 'outline')}
        <OutlineNav {outline} {id} class="flex-1">
          {#snippet head()}
            <div class="flex shrink-0 items-center gap-1 pb-1 pl-2.5">
              {#if tabbed}
                {@render tabs()}
              {:else}
                <p class="min-w-0 flex-1 truncate text-xs font-medium text-muted-foreground">
                  {m.wiki_outline()}
                </p>
              {/if}
              {@render foldButton()}
            </div>
          {/snippet}
        </OutlineNav>
      {/if}
      {#if aside && (!tabbed || tab === 'aside')}
        <section
          id="{id}-aside"
          class={['aside', beside && !tabbed && 'below']}
          role={tabbed ? 'tabpanel' : undefined}
          aria-labelledby={tabbed ? `${id}-tab-aside` : undefined}
          aria-label={tabbed ? undefined : m.graph_local_title()}
          data-testid="page-aside"
        >
          {#if tabbed}
            <div class="flex shrink-0 items-center gap-1 pb-1 pl-2.5">
              {@render tabs()}
              {@render foldButton()}
            </div>
          {:else}
            <p
              class="min-w-0 flex-1 truncate pb-1 pl-2.5 text-xs font-medium text-muted-foreground"
            >
              {m.graph_local_title()}
            </p>
          {/if}
          {@render aside()}
        </section>
      {/if}
    </div>
  {/if}
  <div class={[laidOut && 'col-start-2 row-start-1 min-w-0']} {@attach outline.holder}>
    {@render children()}
    {#if aside && !column}
      <details class="under" data-testid="page-aside-below" bind:open={belowOpen}>
        <summary class="summary">{m.graph_local_title()}</summary>
        {#if belowOpen}{@render aside()}{/if}
      </details>
    {/if}
  </div>
</div>

<style>
  .tabs {
    display: flex;
    min-width: 0;
    flex: 1 1 auto;
    gap: 0.25rem;
  }
  .tab {
    min-height: 2rem;
    border-radius: var(--radius-sm);
    padding: 0 0.375rem;
    font-size: 0.75rem;
    font-weight: 500;
    color: var(--muted-foreground);
  }
  .tab[aria-selected='true'] {
    background: var(--muted);
    color: var(--foreground);
  }
  .tab:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }
  @media (pointer: coarse) {
    .tab {
      min-height: 2.75rem;
    }
  }
  .aside {
    display: flex;
    flex: none;
    flex-direction: column;
    padding-inline-start: 0.25rem;
  }
  .under {
    max-width: 48rem;
    margin: 0.5rem auto 2rem;
    padding-inline: 1rem;
  }
  .summary {
    display: flex;
    min-height: 2.75rem;
    align-items: center;
    cursor: pointer;
    font-size: 0.875rem;
    font-weight: 500;
    color: var(--muted-foreground);
  }
  .summary:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 2px;
  }
  @media print {
    .under,
    .side {
      display: none;
    }
  }
  .below {
    margin-block-start: 0.75rem;
    border-block-start: 1px solid var(--border);
    padding-block-start: 0.75rem;
  }
</style>
