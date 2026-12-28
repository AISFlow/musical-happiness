<!--
  A wiki's screen (`children`) with, where asked, a second page of the wiki
  beside the page shown (WikiSplitPane.svelte): a Cmd/Ctrl+click on a page of
  the tree or on a reference to a page of the wiki opens it so, as do the
  others that ask `splitOpener` (a transclusion's "open", a node of the local
  graph, the tree's "open in right pane"). A page of another wiki, a card or
  a unit opens as it would otherwise.

  Side by side the two scroll and take the focus apart, and a handle between
  them sizes the one beside: half the room at first, less on a wide screen
  (1600px and more), where it is docked as a rail. On a narrow screen (a phone)
  the two are tabs, one shown at a time, each kept as it was.

  Which page is beside is not in the address: it is the screen's, closed when
  the wiki changes, and not shown while it is the page shown.

  It also gives the pages of the wiki what shows one as slides.
-->
<script lang="ts">
  import { tick, untrack, type Snippet } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';

  import { REFERENCE_ID_ATTRIBUTE } from '$lib/editor/drawing.ts';
  import { REFERENCE_SELECTOR } from '$lib/editor/reference-chip.ts';
  import { provideSlidesChunk } from '$lib/features/wiki/dialog-chunks.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { paneCovered } from '$lib/layout/over-pane.svelte.ts';
  import { clampWidth } from '$lib/layout/pane-widths.svelte.ts';
  import PaneResizer from '$lib/layout/PaneResizer.svelte';
  import { asksBeside, splitOpener } from '$lib/state/split-pane.svelte.ts';
  import type { WikiStore } from '$lib/state/wiki.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import type { Router } from './router.svelte.ts';
  import { wikiSlidesChunk } from './wiki-slides-chunk.ts';
  import WikiSplitPane from './WikiSplitPane.svelte';

  interface Props {
    workspace: Workspace;
    wiki: WikiStore;
    router: Router;
    children: Snippet;
  }

  let { workspace, wiki, router, children }: Props = $props();

  provideSlidesChunk(wikiSlidesChunk);

  /** The narrowest each of the two is drawn side by side, in pixels. */
  const NARROWEST = 320;

  const narrow = new MediaQuery('max-width: 1023px');
  const wide = new MediaQuery('min-width: 1600px');

  /** The page asked to be beside, and of which wiki. */
  let asked = $state.raw<{ wikiId: string; pageId: string } | undefined>();
  /** Target page of an in-flight `swap()`, guarding `asked` until `shownId` updates. */
  let swappingTo: string | undefined;
  /** Previous `shownId`, to switch back from the `beside` tab when main-pane navigation happens. */
  let lastShownId: string | undefined;
  /** The width of the screen, and the one the handle gave the page beside; none until moved. */
  let width = $state(0);
  let chosen = $state<number | undefined>();
  /** Of the two as tabs, the one shown. */
  let tab = $state<'shown' | 'beside'>('shown');
  let shownPane = $state<HTMLElement>();

  const shownId = $derived(wiki.openPage?.pageId);
  const besideId = $derived(
    // A page gone from the wiki (to the trash, by anyone) is not beside any more.
    asked?.wikiId === wiki.wikiId &&
      asked.pageId !== shownId &&
      (!wiki.pagesReady || wiki.page(asked.pageId) !== undefined)
      ? asked.pageId
      : undefined,
  );
  const tabbed = $derived(besideId !== undefined && narrow.current);
  const widest = $derived(Math.max(NARROWEST, width - NARROWEST));
  const besideWidth = $derived(
    clampWidth(chosen ?? Math.round(width * (wide.current ? 0.4 : 0.5)), NARROWEST, widest),
  );

  function titleOf(id: string | undefined): string {
    return (id === undefined ? undefined : wiki.page(id)?.title) || m.wiki_page_untitled();
  }

  /** Opens a page of this wiki beside the one shown; says whether it is one. */
  function openBeside(id: string): boolean {
    if (!wiki.page(id)) return false;
    swappingTo = undefined;
    if (id !== shownId) {
      asked = { wikiId: wiki.wikiId, pageId: id };
      tab = 'beside';
      // As tabs, the pane that held the focus is hidden now: it goes to the tab shown.
      if (narrow.current) {
        void tick().then(() => document.getElementById('wiki-split-tab-beside')?.focus());
      }
    }
    return true;
  }

  async function close(): Promise<void> {
    swappingTo = undefined;
    asked = undefined;
    tab = 'shown';
    await tick();
    shownPane?.focus();
  }

  function swap(): void {
    const [next, was] = [besideId, shownId];
    if (next === undefined || was === undefined) return;
    swappingTo = next;
    asked = { wikiId: wiki.wikiId, pageId: was };
    tab = 'shown';
    router.openPage(next);
  }

  /** A Cmd/Ctrl+click on a page of the tree or on a reference to a page opens it beside. */
  function clicked(event: MouseEvent): void {
    if (event.button !== 0 || !asksBeside(event) || event.shiftKey || event.altKey) return;
    const target = event.target instanceof Element ? event.target : null;
    const id =
      target?.closest('[role="treeitem"][data-page]')?.getAttribute('data-page') ??
      target?.closest(REFERENCE_SELECTOR)?.getAttribute(REFERENCE_ID_ATTRIBUTE);
    if (!id || !openBeside(id)) return;
    event.preventDefault();
    event.stopPropagation();
  }

  /** Keeps `width` the workbench's own while the two are side by side, and only then. */
  function measured(element: HTMLElement): () => void {
    let last = element.clientWidth;
    width = last;
    let frameId: number | undefined;
    let pending: number | undefined;
    const deliver = (next: number): void => {
      if (Math.abs(next - last) < 1) return;
      last = next;
      width = next;
    };
    const watch = new ResizeObserver((entries) => {
      const next = entries.at(-1)?.contentBoxSize[0]?.inlineSize ?? element.clientWidth;
      if (frameId === undefined && Math.abs(next - last) < 1) return;
      if (typeof requestAnimationFrame === 'undefined') {
        deliver(next);
        return;
      }
      pending = next;
      if (frameId !== undefined) return;
      frameId = requestAnimationFrame(() => {
        frameId = undefined;
        const measuredWidth = pending;
        pending = undefined;
        if (measuredWidth !== undefined) deliver(measuredWidth);
      });
    });
    watch.observe(element);
    return () => {
      watch.disconnect();
      if (frameId !== undefined) cancelAnimationFrame(frameId);
      frameId = undefined;
      pending = undefined;
    };
  }

  function tabKey(event: KeyboardEvent): void {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
    event.preventDefault();
    tab = tab === 'shown' ? 'beside' : 'shown';
    void tick().then(() => document.getElementById(`wiki-split-tab-${tab}`)?.focus());
  }

  $effect.pre(() => {
    const opener = splitOpener(workspace);
    opener.open = openBeside;
    return () => {
      if (opener.open === openBeside) opener.open = undefined;
    };
  });

  // Clear `asked` once invalidated so a closed/trashed/navigated split page never resurrects later.
  $effect(() => {
    const currentShown = shownId;
    if (
      swappingTo !== undefined &&
      (currentShown === swappingTo || (wiki.pagesReady && wiki.page(swappingTo) === undefined))
    ) {
      swappingTo = undefined;
    }
    if (!asked) return;
    const wrongWiki = asked.wikiId !== wiki.wikiId;
    const samePage = asked.pageId === currentShown && swappingTo === undefined;
    const gone = wiki.pagesReady && wiki.page(asked.pageId) === undefined;
    if (wrongWiki || samePage || gone) {
      asked = undefined;
      tab = 'shown';
      swappingTo = undefined;
    }
  });

  // The shell says of the pages in sight alone that they are copies (OfflineStatus.svelte).
  $effect(() => {
    const of = wiki;
    if (besideId === undefined) return;
    if (!tabbed) of.pagesInSight = [shownId, besideId];
    else of.pagesInSight = [tab === 'shown' ? shownId : besideId];
    return () => {
      of.pagesInSight = undefined;
    };
  });

  // In tabbed mode, navigating the main pane while viewing `beside` switches focus to the `shown` tab.
  $effect(() => {
    const currentShown = shownId;
    const moved = lastShownId !== undefined && currentShown !== lastShownId;
    lastShownId = currentShown;
    if (moved && untrack(() => tab) === 'beside') {
      tab = 'shown';
    }
  });
</script>

<div
  class="workbench"
  {@attach besideId !== undefined && !tabbed && measured}
  onclickcapture={clicked}
  data-testid="wiki-workbench"
  data-split={besideId === undefined ? undefined : tabbed ? 'tabs' : 'columns'}
>
  {#if tabbed}
    <div
      class="tabs"
      role="tablist"
      tabindex="-1"
      inert={paneCovered()}
      aria-label={m.wiki_split_panes()}
      onkeydown={tabKey}
    >
      {#each [['shown', shownId], ['beside', besideId]] as const as [name, id] (name)}
        <button
          type="button"
          role="tab"
          class="tab"
          id="wiki-split-tab-{name}"
          aria-selected={tab === name}
          aria-controls="wiki-split-{name}"
          tabindex={tab === name ? 0 : -1}
          data-testid="wiki-split-tab-{name}"
          onclick={() => {
            tab = name;
          }}
        >
          {titleOf(id)}
        </button>
      {/each}
    </div>
  {/if}
  <div class="panes">
    <div
      class="pane"
      id="wiki-split-shown"
      role={tabbed ? 'tabpanel' : undefined}
      aria-labelledby={tabbed ? 'wiki-split-tab-shown' : undefined}
      hidden={tabbed && tab !== 'shown'}
      tabindex="-1"
      bind:this={shownPane}
    >
      {@render children()}
    </div>
    {#if besideId !== undefined}
      {#if !tabbed}
        <PaneResizer
          testId="wiki-split-resizer"
          visible
          label={m.wiki_split_resize()}
          value={besideWidth}
          min={NARROWEST}
          max={widest}
          dragFactor={-1}
          onChange={(px: number) => {
            chosen = px;
          }}
          onReset={() => {
            chosen = undefined;
          }}
        />
      {/if}
      <div
        class={['pane', 'beside', !tabbed && 'docked']}
        id="wiki-split-beside"
        role={tabbed ? 'tabpanel' : undefined}
        aria-labelledby={tabbed ? 'wiki-split-tab-beside' : undefined}
        hidden={tabbed && tab !== 'beside'}
        style:width={tabbed ? undefined : `${besideWidth}px`}
      >
        <WikiSplitPane
          {workspace}
          {wiki}
          pageId={besideId}
          onSwap={swap}
          onClose={() => void close()}
        />
      </div>
    {/if}
  </div>
</div>

<style>
  .workbench {
    display: flex;
    height: 100%;
    min-height: 0;
    flex: 1 1 auto;
    flex-direction: column;
  }
  .panes {
    display: flex;
    min-height: 0;
    flex: 1 1 auto;
  }
  .pane {
    min-width: 0;
    min-height: 0;
    flex: 1 1 0;
    outline: none;
  }
  .pane[hidden] {
    display: none;
  }
  .beside.docked {
    flex: 0 0 auto;
    border-inline-start: 1px solid var(--border);
  }
  .tabs {
    display: flex;
    flex: none;
    gap: 0.25rem;
    overflow: hidden;
    border-block-end: 1px solid var(--border);
    padding: 0.25rem 0.5rem;
  }
  .tab {
    min-width: 0;
    min-height: 2.75rem;
    flex: 1 1 0;
    overflow: hidden;
    border-radius: var(--radius-md);
    padding: 0 0.75rem;
    font-size: 0.875rem;
    font-weight: 500;
    white-space: nowrap;
    text-overflow: ellipsis;
    color: var(--muted-foreground);
  }
  .tab[aria-selected='true'] {
    background: var(--muted);
    color: var(--foreground);
  }
  .tab:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: -2px;
  }
</style>
