<!--
  Embedded "Today's reviews" tab panel inside `TodayHubPage.svelte`: connects
  `TodayReviewsView` to `TodayReviewsStore` for the active workspace without
  registering a competing `nameWindow`, and lazily mounts the personal FSRS
  flashcards deck (`FsrsDeckPanel`) below scheduled unit reviews.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const fsrsDeckChunk = new LazyChunk(() => import('$lib/features/fsrs/FsrsDeckPanel.svelte'));
</script>

<script lang="ts">
  import { untrack } from 'svelte';

  import TodayReviewsView from '$lib/features/course/TodayReviewsView.svelte';
  import type { TodayReviewItem } from '$lib/state/course-types.ts';
  import type { FsrsSourceJump } from '$lib/state/fsrs-types.ts';
  import { todayReviews } from '$lib/state/unit-reviews.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import LazyView from './LazyView.svelte';
  import QuickImportLink from './QuickImportLink.svelte';
  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    workspaceId: string;
    router: Router;
    /** Something due was completed here. */
    onChanged?: (() => void) | undefined;
  }

  let { workspace, workspaceId, router, onChanged }: Props = $props();

  const store = $derived(todayReviews(workspace));

  $effect(() => {
    const id = workspaceId;
    const current = store;
    const _zone = workspace.settings.timeZone;
    const _version = current.version;
    untrack(() => {
      void current.load(id);
    });
  });

  function unitRoute(item: TodayReviewItem) {
    return { workspaceId, courseId: item.containerId, unitId: item.unitId };
  }

  async function handleFsrsJump(jump: FsrsSourceJump): Promise<void> {
    try {
      const { jumpToFsrsSource } = await import('./fsrs-jump.ts');
      jumpToFsrsSource(workspace, workspaceId, router, jump);
    } catch (error) {
      workspace.report('load', error);
    }
  }
</script>

<TodayReviewsView
  {store}
  {workspaceId}
  autoLoad={false}
  unitHref={(item: TodayReviewItem) => router.href(unitRoute(item))}
  onOpenUnit={(item: TodayReviewItem) => {
    router.go(unitRoute(item));
  }}
  {onChanged}
  embedded
/>

{#if workspace.backend.fsrs}
  <LazyView chunk={fsrsDeckChunk}>
    {#snippet children(FsrsDeckPanel)}
      <FsrsDeckPanel
        {workspace}
        {workspaceId}
        onJumpSource={(jump: FsrsSourceJump) => {
          void handleFsrsJump(jump);
        }}
        {onChanged}
      >
        {#snippet quickImport()}<QuickImportLink format="anki" />{/snippet}
      </FsrsDeckPanel>
    {/snippet}
  </LazyView>
{/if}
