<!--
  The previews of the inline citations (`[@key]`) of a wiki's pages and of an
  open card: where the reader first means one (editor/citation-intent.ts: a
  pointer that rests on one, the caret in one), the previews
  (CitationPreviewHost.svelte) are fetched and drawn. Fetched apart and set by
  the wiki's page and the card's dialog, never on a shared link, and not by a
  diary, a published site or the shell, so that none of it is in the shell's
  bytes nor among the chunks it names (chunk-isolation-rules.ts). One set draws
  a page's previews: where two are set (a card over a page), the first draws
  them for every body, and the other takes over when it goes.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const hostChunk = new LazyChunk(() => import('$lib/features/library/CitationPreviewHost.svelte'));

  /** Each set of previews, in the order set: the first draws. */
  const setUp: symbol[] = $state([]);
</script>

<script lang="ts">
  import { untrack } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';

  import { watchCitationIntent, type PointAt } from '$lib/editor/citation-intent.ts';
  import { PREVIEWS_ATTRIBUTE, PREVIEWS_EVENT } from '$lib/editor/citations.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { isSharedRoute, type Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
  }

  let { workspace, router }: Props = $props();

  const me = Symbol('citation previews');
  /** Where the reader first meant a citation since this set began to draw. */
  let woken = $state.raw<{ at: PointAt | undefined; citation?: HTMLElement } | undefined>(
    undefined,
  );

  const draws = $derived(setUp[0] === me && !isSharedRoute(router.route));
  /** A narrow touch screen, where no preview opens (editor/citation-intent.ts, `previewsHere`). */
  const narrowTouch = new MediaQuery('(hover: none) and (max-width: 767px)', false);

  $effect(() => {
    untrack(() => setUp.push(me));
    return () => {
      untrack(() => setUp.splice(setUp.indexOf(me), 1));
    };
  });

  // While these draw, a citation of a body only read is a button (editor/citation-keys.ts):
  // not on a narrow touch screen, where it would open nothing.
  $effect(() => {
    if (!draws || !workspace.backend.library || narrowTouch.current) return;
    const root = document.documentElement;
    root.setAttribute(PREVIEWS_ATTRIBUTE, '');
    document.dispatchEvent(new Event(PREVIEWS_EVENT));
    return () => {
      root.removeAttribute(PREVIEWS_ATTRIBUTE);
      document.dispatchEvent(new Event(PREVIEWS_EVENT));
    };
  });

  $effect(() => {
    if (!draws || !workspace.backend.library) return;
    const stop = watchCitationIntent(document.body, (at, citation) => {
      woken = { at, citation };
      hostChunk.load();
    });
    return () => {
      stop();
      // A point of before is no point to open at when this draws again.
      woken = undefined;
    };
  });

  function openLibrary(): void {
    const workspaceId = workspace.info?.id;
    if (workspaceId) router.go({ kind: 'library', workspaceId });
  }
</script>

{#if draws && woken && hostChunk.value && workspace.backend.library}
  {@const CitationPreviewHost = hostChunk.value}
  <CitationPreviewHost
    {workspace}
    loadApi={workspace.backend.library}
    initial={woken.at}
    initialCitation={woken.citation}
    onOpenLibrary={openLibrary}
  />
{/if}
