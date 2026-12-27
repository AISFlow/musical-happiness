<!--
  What draws what the transclusions of the workspace's bodies show
  (`embeddedTransclusions(workspace).drawing`; transclusion.ts and
  transclusion-read.ts draw their places), and what `![[` offers
  (body-transclusions.ts). Set while the workspace's pane is shown.

  Each place gets TransclusionBlock.svelte, mounted by hand with the contexts
  of this pane (a component mounted so has none of its own), fetched when the
  first is drawn; the transclusions in what it shows are drawn by this too,
  one body further in (`chain`), so that a cycle or one too deep is told
  rather than drawn (transclusion-parts.ts).
-->
<script lang="ts">
  import { getAllContexts, mount, unmount } from 'svelte';

  import { MAX_TRANSCLUSIONS } from '$lib/editor/schema-rules.ts';
  import { transclusionVerdict } from '$lib/editor/transclusion-verdict.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    embeddedTransclusions,
    type TransclusionDrawing,
  } from '$lib/state/embedded-transclusions.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  let { workspace }: { workspace: Workspace } = $props();

  /** Maximum expanded transclusions mounted per root body across all nesting levels. */
  const MAX_MOUNTED_TRANSCLUSIONS = MAX_TRANSCLUSIONS * 2;
  const context = getAllContexts();

  /** Says in `place` that what it shows could not be drawn: the app's code could not be fetched. */
  function drawFailure(place: HTMLElement): void {
    const said = place.ownerDocument.createElement('p');
    said.className = 'my-1 rounded-lg border px-4 py-3 text-sm text-muted-foreground';
    said.setAttribute('role', 'alert');
    said.textContent = m.app_problem_load();
    place.replaceChildren(said);
  }

  function drawingOf(shown: Workspace): TransclusionDrawing {
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- mount-count budget, never drawn
    const mountedByRoot = new Map<string, number>();
    const drawing: TransclusionDrawing = {
      mount: (place, target, chain, roomView) => {
        const rootId = chain[0] ?? '';
        const baseVerdict = transclusionVerdict(chain, target.id);
        let verdict = baseVerdict;
        let counted = false;
        if (baseVerdict === 'shown') {
          const used = mountedByRoot.get(rootId) ?? 0;
          if (used >= MAX_MOUNTED_TRANSCLUSIONS) {
            verdict = 'deep';
          } else {
            mountedByRoot.set(rootId, used + 1);
            counted = true;
          }
        }
        let stopped = false;
        let drawn: Record<string, unknown> | undefined;
        // Two-argument `.then`: a failure inside `mount` is not taken for a chunk that failed.
        void import('./TransclusionBlock.svelte').then(
          ({ default: TransclusionBlock }) => {
            if (stopped) return;
            place.replaceChildren();
            drawn = mount(TransclusionBlock, {
              target: place,
              props: {
                workspace: shown,
                target,
                verdict,
                nested: (inner: HTMLElement, innerTarget: typeof target) =>
                  drawing.mount(inner, innerTarget, [...chain, target.id], roomView),
                roomView,
              },
              context,
            });
          },
          () => {
            if (!stopped) drawFailure(place);
          },
        );
        return () => {
          if (stopped) return;
          stopped = true;
          if (counted) {
            const left = (mountedByRoot.get(rootId) ?? 1) - 1;
            if (left <= 0) mountedByRoot.delete(rootId);
            else mountedByRoot.set(rootId, left);
          }
          if (drawn) void unmount(drawn);
          else place.replaceChildren();
        };
      },
      choices: (query, ownerId) =>
        import('$lib/features/card/body-transclusions.ts').then(({ transclusionChoices }) =>
          transclusionChoices(shown, query, ownerId),
        ),
    };
    return drawing;
  }

  $effect.pre(() => {
    const held = embeddedTransclusions(workspace);
    const drawing = drawingOf(workspace);
    held.drawing = drawing;
    return () => {
      if (held.drawing === drawing) held.drawing = undefined;
    };
  });
</script>
