<!--
  A wiki: its pages as a tree at the left, the page shown at the right.

  Where the pane has room for two columns the tree is one of them. In a
  narrow pane (a phone) the page has the whole width, and the tree is a
  drawer over it, opened by the button at the head of the page and closed by
  choosing a page, by Escape, by a tap beside it and by "back", as the
  sidebar's drawer is.

  A wiki without pages says so, with a way to make the first one for whoever
  may write in it. A page made here is shown with the caret in its title, the
  page it went below opened in the tree. The pages above the page shown are
  open, so that it is in sight.

  The page's headings are its outline (`PageOutline`): beside the page where
  there is room, otherwise behind a button in the bar at the head of the page.
  Where it would be behind the button, the bar's place is kept above a page
  with too few headings for one, so that the page does not move down and up
  as a second heading is written and taken out; it stays at the head as the
  page scrolls only with something in it.
-->
<script lang="ts">
  import { untrack, type Snippet } from 'svelte';
  import type { Attachment } from 'svelte/attachments';

  import ListTreeIcon from '@lucide/svelte/icons/list-tree';
  import XIcon from '@lucide/svelte/icons/x';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { clampWidth, paneWidths, roomMax, TREE_WIDTH } from '$lib/layout/pane-widths.svelte.ts';
  import PaneResizer from '$lib/layout/PaneResizer.svelte';
  import { pane } from '$lib/layout/room.svelte.ts';
  import type { PagePlace } from '$lib/logic/page-moves.ts';
  import { ancestorsOf, PAGE_TITLE_MAX } from '$lib/logic/page-tree.ts';
  import { whileHere } from '$lib/state/here.ts';
  import type { PageStore } from '$lib/state/page.svelte.ts';
  import type { PageDraft, WikiPage, WikiPageDetail } from '$lib/state/wiki-types.ts';
  import type { WikiStore } from '$lib/state/wiki.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { importDocumentDialogChunk, movePageDialogChunk } from './dialog-chunks.ts';
  import OutlineButton from './OutlineButton.svelte';
  import OutlineColumns from './OutlineColumns.svelte';
  import { PageOutline } from './page-outline.svelte.ts';
  import PageTree from './PageTree.svelte';
  import PageView from './PageView.svelte';
  import { TreeDrawer } from './tree-drawer.svelte.ts';
  import { TreeOpen } from './tree-open.svelte.ts';
  import WikiEmpty from './WikiEmpty.svelte';
  import WikiLoadingSkeleton from './WikiLoadingSkeleton.svelte';
  import { splitOpener } from '$lib/state/split-pane.svelte.ts';

  interface Props {
    wiki: WikiStore;
    page: PageStore | undefined;
    pageHref: (pageId: string) => string;
    onOpenPage: (pageId: string) => void;
    /** What a page that is not there shows. */
    missingPage: Snippet;
    /**
     * The body of the page shown, and what goes below it; the body alone, and
     * nothing else, is put in an element with `outlined` attached (its headings).
     */
    body: Snippet<[PageStore, Attachment<HTMLElement>]>;
    /** What the head of the page shown offers to do with it, beside who is on it. */
    pageActions?: Snippet<[PageStore]> | undefined;
    /** What shares the outline's column, for the page shown (its local graph; `OutlineColumns`). */
    aside?: Snippet<[PageStore]> | undefined;
    /** Asks to delete a page; left out where pages are not deleted here. */
    onDelete?: ((page: WikiPage) => void) | undefined;
    /** Something to tell at the head of the page (a page shown was deleted). */
    notice?: string | undefined;
    onDismissNotice?: (() => void) | undefined;
    /** Take the focus when shown: the reader just joined, from a button that is gone. */
    takeFocus?: boolean;
  }

  let {
    wiki,
    page,
    pageHref,
    onOpenPage,
    missingPage,
    body,
    pageActions,
    aside,
    onDelete,
    notice,
    onDismissNotice,
    takeFocus = false,
  }: Props = $props();

  const uid = $props.id();
  const open = $derived(new TreeOpen(wiki.workspace.me?.id ?? '', wiki.wikiId));
  const shown = $derived(page ? (wiki.page(page.pageId) ?? page.meta) : undefined);
  /** A page is shown (and with it what is told at its head, beside its outline). */
  const reading = $derived(!page?.missing && shown !== undefined);
  /** The pages above the page shown, as one key: it changes with the page, not with a rename. */
  const above = $derived(page ? ancestorsOf(wiki.pages, page.pageId).join(' ') : '');
  $effect(() => {
    const ids = above;
    const target = open;
    if (ids !== '')
      untrack(() => {
        target.set(ids.split(' '));
      });
  });

  /** The headings of the page shown. */
  const outline = new PageOutline();

  /** The page made last here: shown with the caret in its title. */
  let made = $state<string | undefined>(undefined);
  /** The tree is a drawer over the page: a narrow pane. */
  const narrow = $derived(pane.measured && !pane.columns);
  /** The tree beside the page leaves the page its room (`roomMax`); the stored width waits for a wider pane. */
  const treeMax = $derived(roomMax(TREE_WIDTH, pane.width));
  const treeWidth = $derived(clampWidth(paneWidths.tree, TREE_WIDTH.min, treeMax));
  const drawer = new TreeDrawer(() => ({ narrow, place: `${wiki.wikiId} ${page?.pageId ?? ''}` }));

  /** Shows a page; chosen in the drawer, the drawer goes and its button has the focus. */
  function show(pageId: string): void {
    if (drawer.out) void drawer.close();
    made = undefined;
    onOpenPage(pageId);
  }

  /** A page is being made: a second click does not make another. */
  let creating = $state(false);
  /** The page "Move…" asks a place for. */
  let moving = $state<string | undefined>(undefined);
  let movingOpen = $state(false);
  /** Document-file import dialog state: closed automatically when switching wikis. */
  const importClosed = (_wikiId: string): boolean => false;
  let importOpen = $derived(importClosed(wiki.wikiId));
  let importParentId = $state('');

  function openImportDialog(parentId = ''): void {
    importParentId = parentId;
    importOpen = true;
  }

  function handleImported(importedPage: WikiPageDetail): void {
    if (importedPage.parentId) {
      open.set([importedPage.parentId, ...ancestorsOf(wiki.pages, importedPage.parentId)]);
    }
    drawer.dismiss();
    made = undefined;
    onOpenPage(importedPage.id);
  }

  /** Moves a page; the page it goes below unfolds, so that it stays in sight. */
  function move(pageId: string, to: PagePlace): Promise<boolean> {
    if (to.parentId !== '') open.set([to.parentId, ...ancestorsOf(wiki.pages, to.parentId)]);
    return wiki.movePage(pageId, to);
  }

  /**
   * Copies a page with those below it, and shows the copy, right after it,
   * open if the page is (the copies below it folded). Gives the copy's title,
   * to be told; undefined when it was refused (told).
   */
  async function duplicate(source: WikiPage): Promise<string | undefined> {
    const copying = wiki;
    // The longest title cut to leave the words of a copy room.
    const room = PAGE_TITLE_MAX - Array.from(m.wiki_page_copy({ title: '' })).length;
    const base = Array.from(source.title || m.wiki_page_untitled())
      .slice(0, room)
      .join('');
    const title = m.wiki_page_copy({ title: base });
    const copy = await whileHere(copying.workspace, () => copying.duplicatePage(source.id, title));
    if (!copy || wiki !== copying) return undefined;
    if (open.has(source.id)) open.set([copy.id]);
    show(copy.id);
    return copy.title;
  }

  async function create(draft: PageDraft): Promise<void> {
    if (creating) return;
    creating = true;
    const making = wiki;
    try {
      const madePage = await whileHere(making.workspace, () => making.createPage(draft));
      // Shown only while its wiki is: the reader may have gone on to another meanwhile.
      if (!madePage || wiki !== making) return;
      if (madePage.parentId) open.set([madePage.parentId]);
      drawer.dismiss();
      made = undefined;
      onOpenPage(madePage.id);
      // The page made takes the caret in its title (`PageView`), not the drawer's button.
      made = madePage.id;
    } finally {
      creating = false;
    }
  }
</script>

<div
  class="relative flex h-full min-h-0 outline-none"
  tabindex="-1"
  data-testid="wiki-screen"
  data-narrow={narrow ? '' : undefined}
  {@attach (element: HTMLElement) => {
    if (takeFocus) element.focus();
  }}
>
  {#if drawer.out}
    <button
      type="button"
      tabindex="-1"
      aria-label={m.wiki_close_tree()}
      data-testid="page-tree-scrim"
      class="absolute inset-0 z-20 animate-in cursor-default scrim duration-200 fade-in-0"
      onclick={() => void drawer.close()}
    ></button>
  {/if}

  <!-- The tree: a column beside the page, or a drawer over it, kept in the document when away. -->
  <div
    id="{uid}-tree"
    bind:this={drawer.panel}
    data-testid="page-tree-panel"
    role={drawer.out ? 'dialog' : undefined}
    aria-modal={drawer.out ? 'true' : undefined}
    aria-label={drawer.out ? m.wiki_pages() : undefined}
    inert={narrow && !drawer.out}
    style:width={narrow ? undefined : `${treeWidth}px`}
    class={[
      'flex min-h-0 flex-col bg-background',
      narrow
        ? 'absolute inset-y-0 left-0 z-30 w-[min(18rem,85%)] border-r shadow-lg'
        : 'shrink-0 border-r',
      narrow &&
        (drawer.out
          ? '[transition:translate_200ms_ease-out]'
          : 'invisible -translate-x-full [transition:translate_200ms_ease-in,visibility_0s_200ms]'),
    ]}
    onkeydown={drawer.onkeydown}
  >
    {#if drawer.out}
      <div class="flex shrink-0 justify-end px-1 pt-1">
        <IconButton label={m.wiki_close_tree()} onclick={() => void drawer.close()}>
          <XIcon />
        </IconButton>
      </div>
    {/if}
    <PageTree
      {wiki}
      currentId={page?.pageId}
      {open}
      {pageHref}
      onOpenPage={show}
      onOpenBeside={splitOpener(wiki.workspace).open}
      onCreate={(draft: PageDraft) => void create(draft)}
      onImportDocument={(parentId?: string) => {
        openImportDialog(parentId ?? '');
      }}
      {onDelete}
      onMove={move}
      onMoveTo={(chosen: WikiPage) => {
        [moving, movingOpen] = [chosen.id, true];
      }}
      onDuplicate={duplicate}
      busy={creating}
    />
  </div>

  <!-- Shown whenever the tree is beside the page, a compact page too (a phone on its side). -->
  <PaneResizer
    testId="wiki-tree-resizer"
    visible={!narrow}
    label={m.wiki_resize_tree()}
    value={treeWidth}
    min={TREE_WIDTH.min}
    max={treeMax}
    onChange={(px: number) => {
      paneWidths.setTreeWidth(px);
    }}
    onReset={() => {
      paneWidths.resetTreeWidth();
    }}
  />

  <div
    class="@container/doc min-w-0 flex-1 overflow-y-auto overscroll-contain"
    inert={drawer.out}
    {@attach outline.follow}
  >
    {#if narrow || outline.mode === 'button' || (reading && outline.where === 'button')}
      <div
        data-print-hide
        class={[
          'top-0 z-10 flex min-h-9 items-center gap-1 px-2 py-1 roomy:min-h-[calc(var(--spacing-touch)+0.5rem)]',
          (narrow || outline.mode === 'button') && 'sticky bg-background/95',
        ]}
        {@attach outline.bar}
      >
        {#if narrow}
          <Button
            bind:ref={drawer.opener}
            variant="ghost"
            size="sm"
            class="text-muted-foreground roomy:min-h-touch"
            data-testid="open-page-tree"
            aria-haspopup="dialog"
            aria-expanded={drawer.out}
            aria-controls="{uid}-tree"
            onclick={() => void drawer.open()}
          >
            <ListTreeIcon aria-hidden="true" />
            {m.wiki_pages()}
          </Button>
        {/if}
        <div class="min-w-0 flex-1"></div>
        {#if outline.mode === 'button'}
          <OutlineButton {outline} id="{uid}-outline" />
        {/if}
      </div>
    {/if}
    {#if notice && !reading}{@render told(notice)}{/if}
    {#if wiki.pagesReady && wiki.pages.length === 0}
      <WikiEmpty
        canEdit={wiki.canEdit}
        busy={creating}
        onCreate={() => void create({})}
        onImport={() => {
          openImportDialog();
        }}
      />
    {:else if page?.missing}
      {@render missingPage()}
    {:else if page && shown}
      <OutlineColumns
        {outline}
        id="{uid}-outline"
        wide={paneWidths.wideContent}
        aside={aside ? pageAside : undefined}
      >
        {#if notice}{@render told(notice)}{/if}
        {#key page}
          <PageView
            {wiki}
            store={page}
            page={shown}
            autofocus={made === page.pageId}
            body={outlinedBody}
            actions={pageActions}
            {pageHref}
            onOpenPage={show}
          />
        {/key}
      </OutlineColumns>
    {:else if !wiki.pagesReady}
      <WikiLoadingSkeleton tree={false} />
    {/if}
  </div>
</div>

{#snippet told(text: string)}
  <div
    class={[
      'mt-4 flex items-center gap-2 rounded-lg border bg-muted px-3 py-2',
      paneWidths.wideContent ? 'mx-4 @columns/pane:mx-8' : 'mx-auto max-w-3xl',
    ]}
    role="status"
    data-testid="wiki-notice"
  >
    <p class="min-w-0 flex-1">{text}</p>
    {#if onDismissNotice}
      <IconButton label={m.ui_close()} onclick={onDismissNotice}>
        <XIcon />
      </IconButton>
    {/if}
  </div>
{/snippet}

{#snippet pageAside()}
  {#if page}{@render aside?.(page)}{/if}
{/snippet}

{#snippet outlinedBody(store: PageStore)}
  {@render body(store, outline.source)}
{/snippet}

<LazyDialog chunk={movePageDialogChunk} bind:open={movingOpen}>
  {#snippet children(MovePageDialog)}
    <MovePageDialog
      bind:open={movingOpen}
      {wiki}
      pageId={moving}
      onMove={(pageId: string, to: PagePlace) => void move(pageId, to)}
    />
  {/snippet}
</LazyDialog>

<LazyDialog chunk={importDocumentDialogChunk} bind:open={importOpen}>
  {#snippet children(Dialog)}
    <Dialog
      bind:open={importOpen}
      {wiki}
      initialParentId={importParentId}
      onImported={handleImported}
    />
  {/snippet}
</LazyDialog>
