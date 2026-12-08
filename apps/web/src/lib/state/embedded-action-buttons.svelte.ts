/**
 * What draws and executes declarative `/button` (`/버튼`) action blocks inside
 * the workspace's bodies (`action-button.ts`, `ActionButtonHost.svelte`): set
 * while the workspace's pane is shown, and read by wiki pages, board cards, and
 * course units through `hostFor(containerId, blockId)` — never by diaries,
 * comments, or public shared links.
 */
import type {
  ActionButtonConfig,
  ActionButtonHost,
  ActionButtonNodeContext,
} from '../editor/action-button-read.ts';

import type { Workspace } from './workspace.svelte.ts';

/** App-provided action button mounting hook. */
export interface ActionButtonDrawing {
  mount(
    place: HTMLElement,
    config: ActionButtonConfig | undefined,
    context: ActionButtonNodeContext,
  ): () => void;
}

export class EmbeddedActionButtons {
  drawing = $state.raw<ActionButtonDrawing | undefined>(undefined);

  /** Returns the `ActionButtonHost` once the workspace pane has mounted it. */
  get host(): ActionButtonHost | undefined {
    const drawing = this.drawing;
    if (!drawing) return undefined;
    return {
      mount: (place, config, context) => drawing.mount(place, config, context),
    };
  }
}

const byWorkspace = new WeakMap<Workspace, EmbeddedActionButtons>();

/** The embedded action-button host registry for `workspace`. */
export function embeddedActionButtons(workspace: Workspace): EmbeddedActionButtons {
  let held = byWorkspace.get(workspace);
  if (!held) {
    held = new EmbeddedActionButtons();
    byWorkspace.set(workspace, held);
  }
  return held;
}
