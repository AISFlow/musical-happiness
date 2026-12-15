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

  let alive = true;
  let jumpSeq = 0;

  $effect(() => {
    const _ws = workspaceId;
    alive = true;
    jumpSeq += 1;
    return () => {
      alive = false;
      jumpSeq += 1;
    };
  });

  async function handleFsrsJump(jump: FsrsSourceJump, targetWs: string): Promise<void> {
    const seq = ++jumpSeq;
    try {
      const { jumpToFsrsSource } = await import('./fsrs-jump.ts');
      if (!alive || seq !== jumpSeq || workspaceId !== targetWs) return;
      jumpToFsrsSource(workspace, targetWs, router, jump);
    } catch (error) {
      if (alive && seq === jumpSeq && workspaceId === targetWs) {
        workspace.report('load', error);
      }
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
      {#key workspaceId}
        <FsrsDeckPanel
          {workspace}
          {workspaceId}
          onJumpSource={(jump: FsrsSourceJump, targetWs: string) => {
            void handleFsrsJump(jump, targetWs);
          }}
          {onChanged}
        >
          {#snippet quickImport()}<QuickImportLink format="anki" />{/snippet}
        </FsrsDeckPanel>
      {/key}
    {/snippet}
  </LazyView>
{/if}
