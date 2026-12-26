<!--
  The pages of a wiki or the chapters and units of a course as a tree
  (`role="tree"`), and making nodes.

  One item of the tree is in the tab order at a time (the shown page/unit, or
  the last one moved to); keyboard navigation follows the ARIA tree pattern.
  Editors can drag nodes (`tree-drag.svelte.ts`), move with Alt+Arrow keys
  (respecting `rules`, such as course depth-2 and chapter-only parenting), or
  use the row menu.

  While its pages are looked through (`TreeHead`) the tree has those found and
  the ones above them, all unfolded, and nothing is moved by its place in it.
-->
<script lang="ts" generics="P extends TreeItem">
  import { tick, type Snippet } from 'svelte';
  import { SvelteSet } from 'svelte/reactivity';

  import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';
  import EllipsisIcon from '@lucide/svelte/icons/ellipsis';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import ActionMenu from '$lib/components/menu/ActionMenu.svelte';
  import type { MenuAction } from '$lib/components/menu/actions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isApplePlatform } from '$lib/keys.ts';
  import { overlayPresentation } from '$lib/layout/presentation.ts';
  import { fingerPointer, page as roomPage, pane } from '$lib/layout/room.svelte.ts';
  import { stepped, type MoveStep, type PagePlace, type TreeRules } from '$lib/logic/page-moves.ts';
  import { pageRows, type PageRow } from '$lib/logic/page-tree.ts';
  import { filterTree } from '$lib/logic/wiki-tree-filter.ts';
  import type { TreeItem, TreeSource } from '$lib/state/tree-source.ts';
  import type { PageDraft } from '$lib/state/wiki-types.ts';

  import MatchedText from './MatchedText.svelte';
  import { viewersByPageOf } from './page-viewers.ts';
  import PageViewers from './PageViewers.svelte';
  import {
    buildTreeActions,
    handleTreeKeydown,
    WIKI_TREE_LABELS,
    type TreeLabels,
  } from './tree-actions.ts';
  import { NARROW_INDENT_MAX, TreeDrag } from './tree-drag.svelte.ts';
  import TreeHead from './TreeHead.svelte';
  import type { TreeOpen } from './tree-open.svelte.ts';

  interface Props {
    wiki: TreeSource<P>;
    /** The page or unit currently shown. */
    currentId: string | undefined;
    open: TreeOpen;
    pageHref: (pageId: string) => string;
    onOpenPage: (pageId: string) => void;
    /** Makes a page or unit as the draft says, and shows it. */
    onCreate: (draft: PageDraft) => void;
    /** Opens the document import dialog (optionally beneath `parentId`; wikis only). */
    onImportDocument?: ((parentId?: string) => void) | undefined;
    /** Asks to rename a chapter (courses only). */
    onRename?: ((page: P) => void) | undefined;
    /** Asks to delete a node; omitted where deletion is unavailable. */
    onDelete?: ((page: P) => void) | undefined;
    /** Moves a node with its descendants; omitted where moving is unavailable. */
    onMove?: ((pageId: string, to: PagePlace) => Promise<unknown>) | undefined;
    /** Asks where to move a node ("Move…"). */
    onMoveTo?: ((page: P) => void) | undefined;
    /** Copies a page with its descendants (wikis only). */
    onDuplicate?: ((page: P) => Promise<string | undefined>) | undefined;
    /** Placement rules (e.g. course depth-2 and chapter-only parenting). */
    rules?: TreeRules<P> | undefined;
    /** Wordings; defaults to wiki pages. */
    labels?: TreeLabels | undefined;
    /** Optional header actions replacing the default "+" button (e.g. "+ Unit" and "+ Chapter"). */
    headerActions?: Snippet | undefined;
    /** Optional leading indicator rendered inside each non-chapter row (e.g. course completion check). */
    itemLeading?: Snippet<[P]> | undefined;
    /** Optional trailing indicator rendered inside each non-chapter row (e.g. study amount/date badge). */
    itemTrailing?: Snippet<[P]> | undefined;
    /** Root `data-testid`; defaults to `page-tree` for wikis. */
    testId?: string;
    /** A creation is under way: no other is asked for meanwhile. */
    busy?: boolean;
    /** Opens a page beside the one shown ("Open in right pane"); left out where none is. */
    onOpenBeside?: ((pageId: string) => void) | undefined;
  }

  let {
    wiki,
    currentId,
    open,
    pageHref,
    onOpenPage,
    onCreate,
    onImportDocument,
    onRename,
    onDelete,
    onMove,
    onMoveTo,
    onDuplicate,
    rules,
    labels = WIKI_TREE_LABELS,
    headerActions,
    itemLeading,
    itemTrailing,
    testId = 'page-tree',
    onOpenBeside,
    busy = false,
  }: Props = $props();

  const alt = isApplePlatform() ? '⌥' : 'Alt+';
  const keys = $derived(!fingerPointer.current);
  const narrow = $derived(pane.measured && !pane.columns);
  const menuPopup = $derived(overlayPresentation(roomPage.stage) === 'sheet' ? 'dialog' : 'menu');
  const indentRem = (depth: number): string =>
    `${0.25 + (narrow ? Math.min(depth, NARROW_INDENT_MAX) : depth) * 0.75}rem`;
  let said = $state('');

  const ROW_MENU_CLASS =
    'absolute top-0 right-0 text-muted-foreground can-hover:opacity-0 can-hover:group-focus-within/page:opacity-100 can-hover:group-hover/page:opacity-100 can-hover:aria-expanded:opacity-100';
  const uid = $props.id();
  const titleOf = (page: P): string => page.title || labels.untitled(page);
  const unasked = (_wiki: TreeSource<P>): string => '';
  /** What the pages are looked through for: nothing yet in another wiki. */
  let query = $derived(unasked(wiki));
  const found = $derived(query.trim() === '' ? undefined : filterTree(wiki.tree, query, titleOf));
  const rows = $derived(found?.rows ?? pageRows(wiki.tree, (pageId) => open.has(pageId)));
  const rowIndexById = $derived(new Map(rows.map((row, index) => [row.page.id, index])));
  const viewersByPage = $derived(viewersByPageOf(wiki));
  let moved = $derived<string | undefined>(currentId);
  const active = $derived(
    [moved, currentId, rows[0]?.page.id].find(
      (pageId) => pageId !== undefined && rowIndexById.has(pageId),
    ),
  );
  // Mount each row's `ActionMenu` only when first opened so large trees render plain icon buttons.
  const menusMade = new SvelteSet<string>();
  let menuOf = $state<string | undefined>(undefined);
  async function openRowMenu(pageId: string, focusButton = false): Promise<void> {
    menusMade.add(pageId);
    await tick();
    if (focusButton) {
      document
        .getElementById(rowId(pageId))
        ?.querySelector<HTMLElement>('[data-page-menu]')
        ?.focus({ preventScroll: true });
    }
    menuOf = pageId;
  }
  const mayMove = $derived(wiki.canEdit && onMove !== undefined && !found);
  const drag = new TreeDrag<P>({
    rows: () => rows,
    pages: () => wiki.pages,
    enabled: () => mayMove,
    rules: () => rules,
    maxVisualDepth: () => (narrow ? NARROW_INDENT_MAX : undefined),
    unfold: (pageId) => {
      open.set([pageId]);
    },
    ondrop: (pageId, to) => {
      void onMove?.(pageId, to);
    },
  });

  const rowId = (pageId: string): string => `${uid}-${pageId}`;
  const draggedTitle = $derived.by(() => {
    const page = wiki.page(drag.dragged);
    return page ? titleOf(page) : '';
  });

  /** Moves a node a step (Alt+Arrow or menu); false when the step goes nowhere. */
  function moveBy(pageId: string, step: MoveStep): boolean {
    const to = stepped(wiki.pages, pageId, step, rules);
    if (!onMove || !to) return false;
    if (to.parentId !== '') open.set([to.parentId]);
    const at = rowIndexById.get(pageId) ?? -1;
    const moving = onMove(pageId, to);
    void focusOn(pageId);
    void moving.then(() => {
      const idx = rowIndexById.get(pageId);
      const row = idx === undefined ? undefined : rows[idx];
      const here = row ? pageId : (rows[at] ?? rows.at(-1))?.page.id;
      if (document.activeElement === document.body) void focusOn(here);
      if (row) {
        said = m.wiki_moved_to({
          title: titleOf(row.page),
          position: row.position,
          count: row.siblings,
          level: row.depth + 1,
        });
      }
    });
    return true;
  }

  async function focusOn(pageId: string | undefined): Promise<void> {
    if (pageId === undefined) return;
    moved = pageId;
    await tick();
    document.getElementById(rowId(pageId))?.focus();
  }

  function onkeydown(event: KeyboardEvent): void {
    handleTreeKeydown(event, {
      rows,
      rowIndexById,
      active,
      canEdit: wiki.canEdit,
      mayMove,
      onMoveBy: (id, step) => {
        moveBy(id, step);
      },
      onOpenMenu: (id) => {
        void openRowMenu(id);
      },
      onFocus: (id) => {
        void focusOn(id);
      },
      onSetOpen: (id, expanded) => {
        open.set([id], expanded);
      },
      onOpenPage,
    });
  }

  function onclick(event: MouseEvent, pageId: string): void {
    moved = pageId;
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    onOpenPage(pageId);
  }

  /** A page just made has no name to be found by: it is shown in the whole tree. */
  function create(draft: PageDraft): void {
    query = '';
    onCreate(draft);
  }

  const actionsOf = (row: PageRow<P>): MenuAction[] =>
    buildTreeActions({
      row,
      labels,
      rules,
      canEdit: wiki.canEdit,
      mayMove,
      keys,
      alt,
      unfold: (id) => {
        open.set([id]);
      },
      onCreate: create,
      onImportUnder: onImportDocument,
      onRename,
      onMoveBy: (id, step) => {
        moveBy(id, step);
      },
      onMoveTo,
      onDuplicate,
      onCopied: (title) => (said = m.wiki_page_copied({ title })),
      onDelete,
      onOpenBeside,
    });
</script>

<div
  class="flex min-h-0 flex-1 flex-col"
  data-testid={testId}
  data-settling={wiki.settling ? '' : undefined}
>
  <TreeHead
    id="{uid}-title"
    {labels}
    pages={wiki.pages.length}
    found={found?.matches.size ?? 0}
    bind:query
    canEdit={wiki.canEdit}
    {busy}
    actions={headerActions}
    onNew={() => {
      create({});
    }}
    onImport={onImportDocument &&
      (() => {
        onImportDocument('');
      })}
    onEnter={() => void focusOn(rows.find(({ page }) => found?.matches.has(page.id))?.page.id)}
  />
  {#if rows.length > 0}
    <ul
      role="tree"
      aria-labelledby="{uid}-title"
      class={[
        'min-h-0 flex-1 overflow-y-auto overscroll-contain px-2 pb-[calc(0.75rem+var(--safe-bottom)+var(--keyboard))]',
        drag.dragged && 'select-none',
      ]}
      {onkeydown}
      {@attach drag.attach}
    >
      {#each rows as row (row.page.id)}
        {@const page = row.page}
        {@const title = titleOf(page)}
        {@const isChapter = page.kind === 'chapter'}
        {@const rowViewers = isChapter ? undefined : viewersByPage.get(page.id)}
        {@const mark = drag.mark?.pageId === page.id ? drag.mark : undefined}
        <li
          id={rowId(page.id)}
          role="treeitem"
          aria-label={title}
          aria-describedby={rowViewers && rowViewers.length > 0
            ? `${rowId(page.id)}-viewers`
            : undefined}
          aria-level={row.depth + 1}
          aria-setsize={row.siblings}
          aria-posinset={row.position}
          aria-expanded={row.hasChildren ? row.open : undefined}
          aria-selected={page.id === currentId}
          tabindex={page.id === active ? 0 : -1}
          data-page={page.id}
          data-kind={page.kind}
          data-drop={mark?.zone}
          aria-keyshortcuts={mayMove
            ? 'Alt+ArrowUp Alt+ArrowDown Alt+ArrowLeft Alt+ArrowRight'
            : undefined}
          class={[
            'group/page relative rounded-md outline-none focus-visible:ring-2 focus-visible:ring-ring',
            mayMove && 'select-none [-webkit-touch-callout:none]',
            drag.dragged === page.id && 'opacity-50',
          ]}
          onfocus={(event: FocusEvent) => {
            if (event.target === event.currentTarget) moved = page.id;
          }}
        >
          <div
            class={[
              'flex min-h-8 items-center gap-1 rounded-md hover:bg-muted roomy:min-h-touch',
              wiki.canEdit ? 'pr-9 roomy:pr-12' : 'pr-2',
              isChapter && 'font-semibold text-foreground',
              page.id === currentId && 'bg-muted font-medium',
              mark?.zone === 'inside' && 'bg-primary/10 ring-2 ring-primary ring-inset',
            ]}
            style:padding-left={indentRem(row.depth)}
          >
            {#if row.hasChildren}
              <button
                type="button"
                tabindex="-1"
                aria-label={row.open ? m.wiki_fold({ title }) : m.wiki_unfold({ title })}
                class="grid size-6 shrink-0 place-items-center rounded-sm text-muted-foreground hover:bg-accent roomy:size-9"
                onclick={() => {
                  open.set([page.id], !row.open);
                }}
              >
                <ChevronRightIcon
                  class={['size-4 transition-transform', row.open && 'rotate-90']}
                  aria-hidden="true"
                />
              </button>
            {:else if isChapter}
              <span
                class="grid size-6 shrink-0 place-items-center text-muted-foreground/50 roomy:size-9"
                aria-hidden="true"
              >
                <ChevronRightIcon class="size-4" />
              </span>
            {:else}
              <span class="size-6 shrink-0 roomy:size-9" aria-hidden="true"></span>
            {/if}
            {#if isChapter}
              <button
                type="button"
                tabindex="-1"
                data-drag-handle
                class="flex min-w-0 flex-1 items-center gap-1.5 self-stretch py-1 text-left"
                onclick={() => {
                  moved = page.id;
                  if (row.hasChildren) open.set([page.id], !row.open);
                }}
              >
                <span class={['min-w-0 truncate text-sm', !page.title && 'text-muted-foreground']}>
                  {title}
                </span>
              </button>
            {:else}
              <a
                href={pageHref(page.id)}
                tabindex="-1"
                draggable="false"
                class="flex min-w-0 flex-1 items-center gap-1.5 self-stretch py-1"
                onclick={(event: MouseEvent) => {
                  onclick(event, page.id);
                }}
              >
                {@render itemLeading?.(page)}
                {#if page.icon}
                  <span class="shrink-0" aria-hidden="true" data-testid="tree-icon">
                    {page.icon}
                  </span>
                {/if}
                <span class={['min-w-0 flex-1 truncate', !page.title && 'text-muted-foreground']}>
                  <MatchedText text={title} {query} />
                </span>
                {@render itemTrailing?.(page)}
              </a>
              <PageViewers
                {wiki}
                pageId={page.id}
                viewers={rowViewers ?? []}
                of={labels.viewersOf ?? 'page'}
                id="{rowId(page.id)}-viewers"
              />
            {/if}
          </div>
          {#if mark && mark.zone !== 'inside'}
            <div
              class={[
                'pointer-events-none absolute right-1 h-0.5 rounded-full bg-primary',
                mark.zone === 'before' ? '-top-px' : '-bottom-px',
              ]}
              style:left={indentRem(mark.depth)}
              data-testid="drop-line"
              aria-hidden="true"
            ></div>
          {/if}
          {#if wiki.canEdit}
            {#if menusMade.has(page.id)}
              <ActionMenu
                bind:open={
                  () => menuOf === page.id,
                  (shown: boolean) => {
                    menuOf = shown ? page.id : undefined;
                    if (!shown) void focusOn(page.id);
                  }
                }
                {title}
                actions={actionsOf(row)}
              >
                {#snippet trigger(props: Record<string, unknown>)}
                  <IconButton
                    {...props}
                    tabindex={-1}
                    data-page-menu
                    label={labels.menuLabel(page, title)}
                    class={ROW_MENU_CLASS}
                  >
                    <EllipsisIcon />
                  </IconButton>
                {/snippet}
              </ActionMenu>
            {:else}
              <IconButton
                tabindex={-1}
                data-page-menu
                aria-haspopup={menuPopup}
                aria-expanded="false"
                label={labels.menuLabel(page, title)}
                class={ROW_MENU_CLASS}
                onclick={() => void openRowMenu(page.id, true)}
              >
                <EllipsisIcon />
              </IconButton>
            {/if}
          {/if}
        </li>
      {/each}
    </ul>
  {:else if found}
    <p class="px-3 text-sm text-muted-foreground">{m.wiki_filter_none()}</p>
  {/if}
  <p class="sr-only" aria-live="polite">{said}</p>
  {#if drag.dragged && drag.at}
    <div
      class="pointer-events-none fixed z-50 max-w-64 truncate rounded-md border bg-popover px-2 py-1 text-sm shadow-md"
      style:left="{drag.at.x + 12}px"
      style:top="{drag.at.y + 8}px"
      data-testid="drag-chip"
      aria-hidden="true"
    >
      {draggedTitle}
    </div>
  {/if}
</div>
