<!--
  What draws and runs declarative `/button` (`/버튼`) action blocks inside the
  workspace's bodies (`embeddedActionButtons(workspace).drawing`,
  `action-button.ts`, `action-button-read.ts`). Set while the workspace's pane
  is shown.

  Each place lazily mounts `ActionButtonBlock.svelte` on first use so the
  pre-auth boot bundle grows by 0 B.
-->
<script lang="ts">
  import { getAllContexts, mount, unmount } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    embeddedActionButtons,
    type ActionButtonDrawing,
  } from '$lib/state/embedded-action-buttons.svelte.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import type { Router } from '../router.svelte.ts';

  interface Props {
    workspace: Workspace;
    router: Router;
  }

  let { workspace, router }: Props = $props();

  const context = getAllContexts();

  function drawFailure(place: HTMLElement): void {
    const said = place.ownerDocument.createElement('p');
    said.className = 'my-1 rounded-lg border px-4 py-3 text-sm text-muted-foreground';
    said.setAttribute('role', 'alert');
    said.textContent = m.app_problem_load();
    place.replaceChildren(said);
  }

  function drawingOf(shown: Workspace): ActionButtonDrawing {
    return {
      mount: (place, config, nodeContext) => {
        if (!config) {
          return () => {
            place.replaceChildren();
          };
        }
        let stopped = false;
        let drawn: Record<string, unknown> | undefined;
        // Two-argument `.then` so mount errors propagate rather than masquerading as chunk failures.
        void import('./ActionButtonBlock.svelte').then(
          ({ default: ActionButtonBlock }) => {
            if (stopped) return;
            place.replaceChildren();
            drawn = mount(ActionButtonBlock, {
              target: place,
              props: {
                workspace: shown,
                router,
                config,
                nodeContext,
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
          if (drawn) void unmount(drawn);
          else place.replaceChildren();
        };
      },
    };
  }

  $effect.pre(() => {
    const held = embeddedActionButtons(workspace);
    const drawing = drawingOf(workspace);
    held.drawing = drawing;
    return () => {
      if (held.drawing === drawing) held.drawing = undefined;
    };
  });
</script>
