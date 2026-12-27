/**
 * What draws the transclusions of the workspace's bodies (transclusion.ts):
 * the app's (src/app/embedded/TransclusionHost.svelte), set while the
 * workspace's pane is shown, and read by the bodies that may show them (a
 * card's, a page's, a unit's) through `hostFor`.
 *
 * Each body is given a host of its own, which knows whose body it is: what a
 * transclusion shows is drawn inside the bodies around it (`chain`, the body
 * it stands in first), so that one that shows a body around it is a cycle and
 * one too deep is a link (transclusion-parts.ts), and `![[` never offers the
 * body itself.
 */
import type { RoomView, TranscludedTarget, TransclusionHost } from '../editor/transclusion-read.ts';

import type { Workspace } from './workspace.svelte.ts';

/** What the app draws and offers transclusions with. */
export interface TransclusionDrawing {
  /**
   * Draws what `target` names into `place`, inside the bodies of `chain`, outermost first; in a
   * talk, as `roomView` has it.
   */
  mount(
    place: HTMLElement,
    target: TranscludedTarget,
    chain: readonly string[],
    roomView?: RoomView,
  ): () => void;
  /** What `![[` offers in the body of `ownerId` for what was typed after it. */
  choices(query: string, ownerId: string): Promise<{ value: string; label: string }[]>;
}

export class EmbeddedTransclusions {
  /** What draws and offers them; none until the app gives it. */
  drawing = $state.raw<TransclusionDrawing | undefined>(undefined);

  /** The host of the body of the card, page or unit `ownerId`; none until the app draws them. */
  hostFor(ownerId: string, roomView?: RoomView): TransclusionHost | undefined {
    const drawing = this.drawing;
    if (!drawing) return undefined;
    return {
      mount: (place, target) => drawing.mount(place, target, [ownerId], roomView),
      choices: (query) => drawing.choices(query, ownerId),
    };
  }
}

const byWorkspace = new WeakMap<Workspace, EmbeddedTransclusions>();

/** The transclusions of the workspace's bodies. */
export function embeddedTransclusions(workspace: Workspace): EmbeddedTransclusions {
  let held = byWorkspace.get(workspace);
  if (!held) {
    held = new EmbeddedTransclusions();
    byWorkspace.set(workspace, held);
  }
  return held;
}
