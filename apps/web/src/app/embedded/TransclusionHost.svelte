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

  import { transclusionVerdict } from '$lib/editor/transclusion-parts.ts';
  import { transclusionChoices } from '$lib/features/card/body-transclusions.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    embeddedTransclusions,
    type TransclusionDrawing,
  } from '$lib/state/embedded-transclusions.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  let { workspace }: { workspace: Workspace } = $props();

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
    const drawing: TransclusionDrawing = {
      mount: (place, target, chain) => {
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
                verdict: transclusionVerdict(chain, target.id),
                nested: (inner: HTMLElement, innerTarget: typeof target) =>
                  drawing.mount(inner, innerTarget, [...chain, target.id]),
              },
              context,
            });
          },
          () => {
            if (!stopped) drawFailure(place);
          },
        );
        return () => {
          stopped = true;
          if (drawn) void unmount(drawn);
          else place.replaceChildren();
        };
      },
      choices: (query, ownerId) => transclusionChoices(shown, query, ownerId),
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
