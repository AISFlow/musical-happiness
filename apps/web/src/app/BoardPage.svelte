<!--
  One board: the header of its view, the view itself, and the card that is
  open over it. Which board, view and card comes from the address; this
  component keeps the store and the address in step.

  The parts are features of their own and meet here (src/lib/README.md):
  `view-header`, the views (`kanban`, `table`, `gallery`, `calendar`, `gantt`, `canvas`),
  `card`, `board-import`, `board-insights` and `automations`. All six board views, the card
  dialog, the spreadsheet import, the insights and the automations are loaded on demand via
  `LazyChunk`.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const kanbanChunk = new LazyChunk(() => import('$lib/features/views/kanban/Kanban.svelte'));
  const tableChunk = new LazyChunk(() => import('$lib/features/views/table/Table.svelte'));
  const galleryChunk = new LazyChunk(() => import('$lib/features/views/gallery/Gallery.svelte'));
  const ganttChunk = new LazyChunk(() => import('$lib/features/views/gantt/Gantt.svelte'));
  const canvasChunk = new LazyChunk(() => import('$lib/features/canvas/CanvasView.svelte'));
  const mapChunk = new LazyChunk(() => import('$lib/features/views/map/BoardMapView.svelte'));
  const calendarChunk = new LazyChunk(() => import('$lib/features/views/calendar/Calendar.svelte'));
  const managedContainerChunk = new LazyChunk(() => import('./ManagedContainer.svelte'));
  const boardCardDialogChunk = new LazyChunk(() => import('./BoardCardDialog.svelte'));
  const importChunk = new LazyChunk(
    () => import('$lib/features/board-import/ImportSpreadsheetDialog.svelte'),
  );
  const insightsChunk = new LazyChunk(
    () => import('$lib/features/board-insights/BoardInsightsDialog.svelte'),
  );
  const automationsChunk = new LazyChunk(
    () => import('$lib/features/automations/AutomationsSheet.svelte'),
  );
  const cardTemplatesChunk = new LazyChunk(
    () => import('$lib/features/card-templates/CardTemplateDialog.svelte'),
  );
</script>

<script lang="ts">
  import { tick, untrack } from 'svelte';

  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { pageBannerChunk } from '$lib/components/page-banner/banner-chunk.ts';
  import type { CoverMenu } from '$lib/components/page-banner/cover-menu.ts';
  import AcademicRnrStudioHost from '$lib/features/academic-rnr/AcademicRnrStudioHost.svelte';
  import CardAiAutofillAction from '$lib/features/ai/CardAiAutofillAction.svelte';
  import { instantiateBoardCardTemplate } from '$lib/features/card-templates/instantiate.ts';
  import ViewHeader from '$lib/features/view-header/ViewHeader.svelte';
  import { boardAppearanceMenu } from '$lib/features/view-header/view-export.ts';
  import WikiJoin from '$lib/features/wiki/WikiJoin.svelte';
  import { focusAdrift } from '$lib/focus.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { pane } from '$lib/layout/room.svelte.ts';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import { propertiesThatMeetFilterGroup } from '$lib/logic/filter.ts';
  import { provideBoardAutofillOpener } from '$lib/state/board-autofill.svelte.ts';
  import { boardPresence } from '$lib/state/board-presence.svelte.ts';
  import { newCardDraft } from '$lib/state/card-drafts.ts';
  import { whileHere } from '$lib/state/here.ts';
  import { newCardMaker } from '$lib/state/new-card.ts';
  import { pageAppearanceHost } from '$lib/state/page-appearance-host.ts';
  import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
  import { isOwnSpace } from '$lib/state/workspace-types.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import LazyView from './LazyView.svelte';
  import { referencePlaces } from './reference-places.ts';
  import { cardIdOf, isSharedRoute, workspaceIdOf, type Router } from './router.svelte.ts';

  let { workspace, router }: { workspace: Workspace; router: Router } = $props();

  const autofillOpener = provideBoardAutofillOpener();

  $effect.pre(() => {
    referenceTitles(workspace).places = referencePlaces(router);
  });

  const routeBoardId = $derived(
    router.route.kind === 'board' || router.route.kind === 'shared'
      ? router.route.boardId
      : undefined,
  );
  const routeViewId = $derived(
    router.route.kind === 'board' || router.route.kind === 'shared'
      ? router.route.viewId
      : undefined,
  );
  const routeCardId = $derived(cardIdOf(router.route));
  const routeWorkspaceId = $derived(workspaceIdOf(router.route));
  const routeReadToken = $derived(
    router.route.kind === 'shared' ? router.route.readToken : undefined,
  );

  // Open the board the address names.
  $effect(() => {
    const boardId = routeBoardId;
    if (boardId && workspace.board?.boardId !== boardId) void workspace.openBoard(boardId);
  });

  const board = $derived(workspace.board?.boardId === routeBoardId ? workspace.board : undefined);
  const bannerHost = $derived(
    !isSharedRoute(router.route) && board?.board?.workspaceId
      ? pageAppearanceHost(workspace, board.board.workspaceId, 'container', board.boardId, board)
      : undefined,
  );
  // No banner until the board has a cover (the views keep their room): "…" puts one on.
  let boardBanner = $state<{ coverMenu: () => CoverMenu }>();
  const boardAppearance = $derived(
    bannerHost && board ? boardAppearanceMenu(board, boardBanner?.coverMenu()) : undefined,
  );
  $effect(() => {
    if (bannerHost) {
      untrack(() => {
        pageBannerChunk.ensure();
      });
    }
  });
  const view = $derived(board?.view(routeViewId));
  const shownCard = $derived(routeCardId ? board?.cardsById.get(routeCardId) : undefined);
  nameWindow(() => [
    shownCard && (shownCard.title || m['KanbanCard.untitled']()),
    board?.board && (board.board.title || m['Sidebar.untitled-board']()),
  ]);

  // The values of the board's formulas and rollups, read while it has any.
  const computes = $derived(
    board?.board?.cardProperties.some(({ type }) => type === 'formula' || type === 'rollup') ??
      false,
  );
  $effect(() => {
    if (!board || !computes) return undefined;
    const computed = board.computed;
    // Holding them reads them: what that reading consults is no reason to hold them again.
    return untrack(() => computed.retain());
  });

  // The card the reader is on, before the visit starts: the visit is told once, with it.
  $effect(() => {
    if (board) boardPresence(board).setCard(routeCardId);
  });

  // Deep-linked cards start fetching the card dialog immediately; otherwise warm it once the
  // board is ready and the browser is idle so the first card press does not wait on the network.
  $effect(() => {
    if (routeCardId !== undefined) {
      untrack(() => {
        boardCardDialogChunk.ensure();
      });
      return undefined;
    }
    if (board?.status !== 'ready' || board.missing || boardCardDialogChunk.value) {
      return undefined;
    }
    if (typeof requestIdleCallback === 'function') {
      const handle = requestIdleCallback(() => {
        boardCardDialogChunk.ensure();
      });
      return () => {
        cancelIdleCallback(handle);
      };
    }
    const timer = setTimeout(() => {
      boardCardDialogChunk.ensure();
    }, 200);
    return () => {
      clearTimeout(timer);
    };
  });
  $effect(() => {
    const shown = board;
    if (shown?.status === 'ready' && !shown.missing) {
      return untrack(() => boardPresence(shown).start());
    }
    return undefined;
  });

  let page = $state<HTMLElement>();
  /** The spreadsheet import, from "…" of the view. */
  let importOpen = $state(false);
  /** The journal R&R studio, from "…" of the view. */
  let rnrOpen = $state(false);
  /**
   * The board's insights, from the header of the view: for every reader, a public link's too.
   * Going to another board closes them, and an opening still waiting for its chunk is let go:
   * asked for on one board, they never open on the next.
   */
  let insightsOpen = $derived(routeBoardId ? false : false);
  /** The board's automations, from "…" of the view: closed, and let go, on another board. */
  let automationsOpen = $derived(routeBoardId ? false : false);
  let templatesOpen = $derived(routeBoardId ? false : false);
  let templatesVersion = $state(0);
  const cardTemplatesOffered = $derived(
    !isSharedRoute(router.route) &&
      workspace.backend.boardCardTemplates !== undefined &&
      board?.canEdit === true &&
      board.board?.isTemplate !== true,
  );
  /**
   * Whether "…" opens the automations: for the board's admins, on a board of a shared
   * organization that is no template, where the backend has them and not by a public link.
   */
  const automationsOffered = $derived(
    !isSharedRoute(router.route) &&
      workspace.backend.boardAutomations !== undefined &&
      board?.canShare === true &&
      !isOwnSpace(workspace.info) &&
      board.board?.isTemplate !== true,
  );

  /** Joins the open board shown, then puts the focus on the board, where the button was. */
  async function join(): Promise<void> {
    if (!board || !(await board.join())) return;
    await tick();
    page?.focus();
  }

  /** The view shown last: not reactive, it tells a view that went from one never shown. */
  let shownId: string | undefined;
  $effect(() => {
    if (view) shownId = view.id;
  });

  // An address without a view, or with one that is gone, shows the first view. A view that
  // goes while it is shown (deleted from its own list, or by someone else) takes the page
  // with it, and the focus if it was there: that goes to the button of the views, which
  // names the view shown now.
  $effect(() => {
    if (board?.status !== 'ready' || view) return;
    if (routeViewId && board.revalidating) return;
    const first = board.orderedViews[0];
    if (!first) return;
    const went = shownId !== undefined && routeViewId === shownId;
    router.go({ ...router.route, viewId: first.id }, { replace: true });
    if (went) void tick().then(focusViews);
  });

  function focusViews(): void {
    const button = page?.querySelector<HTMLElement>('[data-tool="views"]');
    if (focusAdrift(button)) button?.focus();
  }

  /** What the reader typed into the search of the view, kept on its history entry for the same account. */
  const search = $derived(
    view &&
      (router.route.kind === 'board' || router.route.kind === 'shared') &&
      (isSharedRoute(router.route)
        ? router.boardSearchUser === undefined
        : workspace.me !== undefined && router.boardSearchUser === workspace.me.id)
      ? router.boardSearch
      : '',
  );

  const filteredCards = $derived(board && view ? board.filteredCardsOf(view) : []);
  const cards = $derived(board ? board.narrowCards(filteredCards, search) : []);

  const cardHref = (cardId: string): string =>
    router.href({
      workspaceId: routeWorkspaceId,
      boardId: routeBoardId,
      viewId: routeViewId,
      readToken: routeReadToken,
      cardId,
    });
  const openCard = (cardId: string, options?: { replace?: boolean }): void => {
    router.openCard(cardId, options);
  };

  /**
   * A new card that the view will show: made the view's way where it has one
   * (a day on a calendar or a Gantt chart), else with the values the view's
   * filter asks for.
   */
  async function addCard(): Promise<void> {
    if (!board?.board || !view) return;
    const maker = newCardMaker(view.id);
    if (maker) {
      await maker();
      return;
    }
    const properties = propertiesThatMeetFilterGroup(
      view.fields.filter,
      board.board.cardProperties,
      workspace.me?.id,
    );
    const card = await whileHere(board, async () =>
      board.createCard(await newCardDraft(board, view, properties)),
    );
    if (card) openCard(card.id);
  }
</script>

<svelte:window
  onpagehide={() => {
    router.flushBoardSearch();
    void board?.openCard?.settleBody();
  }}
/>

{#if !board || board.status === 'idle' || board.status === 'loading'}
  <div class="grid h-full place-items-center p-6">
    <p class="text-muted-foreground" role="status">{m.app_loading()}</p>
  </div>
{:else if board.missing}
  <!-- Not there, or there to be managed only: ManagedContainer tells which. -->
  {@const store = board}
  <LazyView chunk={managedContainerChunk}>
    {#snippet children(ManagedContainer)}
      <ManagedContainer
        {workspace}
        {store}
        shown={() => workspace.board === store}
        {router}
        onJoined={() => {
          void tick().then(() => page?.focus());
        }}
      />
    {/snippet}
  </LazyView>
{:else if board.status === 'failed'}
  <div class="grid h-full place-items-center p-6 text-center">
    <p class="text-muted-foreground" role="alert">{m.app_problem_load()}</p>
  </div>
{:else if view}
  {@const shownBoard = board}
  {@const shownView = view}
  {@const instantiateTemplate = (templateId: string) =>
    void instantiateBoardCardTemplate(shownBoard, templateId, openCard)}
  <div
    bind:this={page}
    class="relative flex h-full min-h-0 flex-col outline-none"
    tabindex="-1"
    data-testid="board-page"
    style:--fab-room={board.canEdit && !pane.row ? '5rem' : undefined}
  >
    <div data-print-document-title data-testid="print-document-title" class="hidden">
      {shownBoard.board?.title || m['Sidebar.untitled-board']()} · {shownView.title}
    </div>
    {#if board.joinable && !board.joinsOnWrite}
      <WikiJoin
        kind="board"
        joining={board.joining}
        role={board.board?.minimumRole}
        onJoin={() => void join()}
      />
    {/if}
    {#if bannerHost && shownBoard.board?.workspaceId && pageBannerChunk.value}
      {@const PageBannerHeader = pageBannerChunk.value}
      <PageBannerHeader
        bind:this={boardBanner}
        host={bannerHost}
        workspaceId={shownBoard.board.workspaceId}
        targetKind="container"
        targetId={shownBoard.boardId}
        editable={shownBoard.canEdit}
        manageIcon={false}
        offerWhenUnset={false}
        class="shrink-0 px-4 pt-2"
      />
    {/if}
    <ViewHeader
      {board}
      {view}
      bind:search={
        () => search,
        (value: string) => {
          router.setBoardSearch(value, workspace.me?.id);
        }
      }
      viewHref={(viewId: string) => router.href({ ...router.route, viewId, cardId: undefined })}
      onOpenView={(viewId: string) => {
        router.openView(viewId);
      }}
      onAddCard={() => void addCard()}
      exportCards={isSharedRoute(router.route) ? undefined : () => cards}
      {cardHref}
      onImportSpreadsheet={isSharedRoute(router.route)
        ? undefined
        : () => {
            importChunk.ensure();
            importOpen = true;
          }}
      onOpenRnrStudio={isSharedRoute(router.route)
        ? undefined
        : () => {
            rnrOpen = true;
          }}
      onOpenInsights={() => {
        insightsChunk.ensure();
        insightsOpen = true;
      }}
      onOpenAutomations={automationsOffered
        ? () => {
            automationsChunk.ensure();
            automationsOpen = true;
          }
        : undefined}
      appearance={boardAppearance}
      onInstantiateTemplate={cardTemplatesOffered ? instantiateTemplate : undefined}
      onOpenCardTemplates={cardTemplatesOffered
        ? () => {
            cardTemplatesChunk.ensure();
            templatesOpen = true;
          }
        : undefined}
      {templatesVersion}
    />
    <div class="min-h-0 flex-1">
      {#if view.fields.viewType === 'board'}
        <LazyView chunk={kanbanChunk}>
          {#snippet children(Kanban)}
            <Kanban board={shownBoard} view={shownView} {cards} {cardHref} onOpenCard={openCard} />
          {/snippet}
        </LazyView>
      {:else if view.fields.viewType === 'table'}
        <LazyView chunk={tableChunk}>
          {#snippet children(Table)}
            <Table board={shownBoard} view={shownView} {cards} {cardHref} onOpenCard={openCard} />
          {/snippet}
        </LazyView>
      {:else if view.fields.viewType === 'gallery'}
        <LazyView chunk={galleryChunk}>
          {#snippet children(Gallery)}
            <Gallery board={shownBoard} view={shownView} {cards} {cardHref} onOpenCard={openCard} />
          {/snippet}
        </LazyView>
      {:else if view.fields.viewType === 'gantt'}
        <!-- Another Gantt view starts with today in sight: where it is scrolled to is not this one's. -->
        <LazyView chunk={ganttChunk}>
          {#snippet children(Gantt)}
            {#key shownView.id}
              <Gantt board={shownBoard} view={shownView} {cards} {cardHref} onOpenCard={openCard} />
            {/key}
          {/snippet}
        </LazyView>
      {:else if view.fields.viewType === 'canvas'}
        <!-- Another canvas starts where it was last looked at; what this one moved is flushed first. -->
        <LazyView chunk={canvasChunk}>
          {#snippet children(Canvas)}
            {#key shownView.id}
              <Canvas board={shownBoard} view={shownView} {cards} onOpenCard={openCard} />
            {/key}
          {/snippet}
        </LazyView>
      {:else if view.fields.viewType === 'map'}
        <LazyView chunk={mapChunk}>
          {#snippet children(BoardMapView)}
            {#key shownView.id}
              <BoardMapView
                board={shownBoard}
                view={shownView}
                {cards}
                {cardHref}
                onOpenCard={openCard}
              />
            {/key}
          {/snippet}
        </LazyView>
      {:else}
        <!-- Another calendar view starts at today: its month and day are not this one's. -->
        <LazyView chunk={calendarChunk}>
          {#snippet children(Calendar)}
            {#key shownView.id}
              <Calendar
                board={shownBoard}
                view={shownView}
                {cards}
                {cardHref}
                onOpenCard={openCard}
              />
            {/key}
          {/snippet}
        </LazyView>
      {/if}
    </div>
  </div>
  <LazyDialog
    chunk={boardCardDialogChunk}
    backEntry={false}
    bind:open={
      () => routeCardId !== undefined,
      (open: boolean) => {
        if (!open) router.closeCard();
      }
    }
  >
    {#snippet children(BoardCardDialog)}
      <BoardCardDialog
        {workspace}
        board={shownBoard}
        view={shownView}
        {router}
        cardId={routeCardId}
        {cardHref}
        onOpenCard={openCard}
      />
    {/snippet}
  </LazyDialog>
  <AcademicRnrStudioHost bind:open={rnrOpen} {board} />
  <CardAiAutofillAction board={shownBoard} opener={autofillOpener} />
  <LazyDialog chunk={insightsChunk} bind:open={insightsOpen}>
    {#snippet children(BoardInsightsDialog)}
      <BoardInsightsDialog
        bind:open={insightsOpen}
        board={shownBoard}
        view={shownView}
        viewCards={cards}
        onOpenCard={openCard}
      />
    {/snippet}
  </LazyDialog>
  <LazyDialog chunk={automationsChunk} bind:open={automationsOpen}>
    {#snippet children(AutomationsSheet)}
      <AutomationsSheet bind:open={automationsOpen} {workspace} board={shownBoard} />
    {/snippet}
  </LazyDialog>
  <LazyDialog chunk={cardTemplatesChunk} bind:open={templatesOpen}>
    {#snippet children(CardTemplateDialog)}
      <CardTemplateDialog
        bind:open={templatesOpen}
        {workspace}
        board={shownBoard}
        onChanged={() => {
          templatesVersion += 1;
        }}
        onInstantiate={instantiateTemplate}
      />
    {/snippet}
  </LazyDialog>
  <LazyDialog chunk={importChunk} bind:open={importOpen}>
    {#snippet children(ImportSpreadsheetDialog)}
      <ImportSpreadsheetDialog
        bind:open={importOpen}
        {board}
        onOpenBoard={(boardId: string, viewId: string) => {
          if (routeWorkspaceId)
            router.go({ kind: 'board', workspaceId: routeWorkspaceId, boardId, viewId });
        }}
      />
    {/snippet}
  </LazyDialog>
{/if}
