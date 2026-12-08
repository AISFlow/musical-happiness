/**
 * Where a page is opened beside the one shown (WikiSplitPane.svelte): the
 * wiki on screen says which it opens so (`open`), while it is shown. A
 * Cmd/Ctrl+click on a page of the tree, a reference, a transclusion's "open"
 * or a node of a local graph asks it; what it does not open beside (a card, a
 * page of another wiki, any page while no wiki is shown) opens as it would
 * otherwise.
 */
import type { Workspace } from './workspace.svelte.ts';

export class SplitOpener {
  /** Opens the block beside the page shown, and says whether it did; none while no wiki is shown. */
  open = $state.raw<((id: string) => boolean) | undefined>(undefined);
}

const byWorkspace = new WeakMap<Workspace, SplitOpener>();

/** What opens a page of `workspace` beside the one shown. */
export function splitOpener(workspace: Workspace): SplitOpener {
  let held = byWorkspace.get(workspace);
  if (!held) {
    held = new SplitOpener();
    byWorkspace.set(workspace, held);
  }
  return held;
}

/** Whether a press asks to open beside: with Cmd on Apple's machines, Ctrl elsewhere, either here. */
export function asksBeside(event: MouseEvent | KeyboardEvent): boolean {
  return event.metaKey || event.ctrlKey;
}
