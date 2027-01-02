<!--
  The dialogs of a wiki's page (`WikiPage.svelte`): the versions of the page shown, the
  question before a page is deleted, the pages in the trash, the wiki's members and links,
  and its settings. Each is fetched as it is opened.
-->
<script lang="ts">
  import ConfirmDialog from '$lib/components/confirm/ConfirmDialog.svelte';
  import LazyDialog from '$lib/components/lazy-dialog/LazyDialog.svelte';
  import { shareDialogChunk, trashDialogChunk } from '$lib/features/shell/dialog-chunks.ts';
  import { wikiSettingsDialogChunk } from '$lib/features/wiki/dialog-chunks.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { withDescendants } from '$lib/logic/page-tree.ts';
  import type { Trash } from '$lib/state/trash.svelte.ts';
  import type { WikiPage } from '$lib/state/wiki-types.ts';
  import type { WikiLooks, WikiStore } from '$lib/state/wiki.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import type { Router } from './router.svelte.ts';
  import { type PageVersionsState, wikiDeletePageCopy, wikiTrashCopy } from './wiki-page-tools.ts';
  import { wikiRevisionsDialogChunk } from './wiki-revisions-chunk.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
    store: WikiStore;
    versions: PageVersionsState;
    /** The page the reader asked to delete, while it is asked whether to. */
    deleting: WikiPage | undefined;
    deleteOpen: boolean;
    trash: Trash | undefined;
    trashOpen: boolean;
    sharing: boolean;
    settingsOpen: boolean;
  }

  let {
    workspace,
    router,
    store,
    versions = $bindable(),
    deleting,
    deleteOpen = $bindable(),
    trash,
    trashOpen = $bindable(),
    sharing = $bindable(),
    settingsOpen = $bindable(),
  }: Props = $props();

  const days = $derived(workspace.trashRetentionDays);
  /** How many pages are below the page to delete: they go with it. */
  const below = $derived(deleting ? withDescendants(store.pages, deleting.id).size - 1 : 0);

  function setVersionsOpen(next: boolean): void {
    versions = { ...versions, open: next };
  }
</script>

<!-- Another page shown, the dialog of the one before goes with it. -->
{#if versions.reading && versions.wikiId && versions.pageId}
  {@const activeWikiId = versions.wikiId}
  {@const activePageId = versions.pageId}
  <LazyDialog chunk={wikiRevisionsDialogChunk} bind:open={() => versions.open, setVersionsOpen}>
    {#snippet children(WikiRevisionsDialog)}
      <WikiRevisionsDialog
        bind:open={() => versions.open, setVersionsOpen}
        reading={versions.reading}
        container={store}
        wikiId={activeWikiId}
        pageId={activePageId}
      />
    {/snippet}
  </LazyDialog>
{/if}
<ConfirmDialog
  bind:open={deleteOpen}
  title={m.wiki_delete_page_title()}
  description={wikiDeletePageCopy(days, deleting?.title || m.wiki_page_untitled(), below)}
  confirmLabel={m.shared_delete()}
  destructive
  onConfirm={() => {
    if (deleting) void store.deletePage(deleting.id);
  }}
  focusAfter={() =>
    // The page's row is gone with it: the tree's place in the tab order instead.
    document.querySelector<HTMLElement>(
      '[data-testid="page-tree"] [role="treeitem"][tabindex="0"]',
    )}
/>
{#if store.canEdit}
  <LazyDialog chunk={trashDialogChunk} bind:open={trashOpen}>
    {#snippet children(TrashDialog)}
      <TrashDialog
        bind:open={trashOpen}
        {trash}
        {workspace}
        title={m.wiki_trash()}
        description={wikiTrashCopy(days)}
        untitled={m.wiki_page_untitled()}
        testId="page-trash"
      />
    {/snippet}
  </LazyDialog>
{/if}
{#if store.wiki}
  {@const openStore = store}
  <!-- Whoever reads the wiki sees its members; only its admins change them or share it. -->
  <LazyDialog chunk={shareDialogChunk} bind:open={sharing}>
    {#snippet children(ShareDialog)}
      <ShareDialog
        bind:open={sharing}
        {workspace}
        shareable={openStore}
        membersOnly={!openStore.canShare}
        readOnly={!openStore.shownPermissions.canManageRoles}
        canManageVisibility={openStore.shownPermissions.canManageVisibility}
        linkOf={(readToken: string) =>
          new URL(router.href({ boardId: openStore.wikiId, readToken }), location.href).href}
      />
    {/snippet}
  </LazyDialog>
  {@const shownWiki = store.wiki}
  <LazyDialog chunk={wikiSettingsDialogChunk} bind:open={settingsOpen}>
    {#snippet children(WikiSettingsDialog)}
      <WikiSettingsDialog
        bind:open={settingsOpen}
        wiki={shownWiki}
        onSave={(looks: WikiLooks) => void store.changeWiki(looks)}
      />
    {/snippet}
  </LazyDialog>
{/if}
