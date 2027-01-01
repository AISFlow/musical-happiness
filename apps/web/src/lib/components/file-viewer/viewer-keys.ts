/** The keys of the viewer, pressed in it or in the document its frame draws. */
import type { ViewerSession } from '$lib/file-viewer/session.svelte.ts';

/** Does what a key asks for. Returns whether it asks for anything. */
export function command(key: string, session: ViewerSession, close: () => void): boolean {
  if (key === 'ArrowLeft') session.turn(-1);
  else if (key === 'ArrowRight') session.turn(1);
  else if (key === '+' || key === '=') session.zoomBy(1);
  else if (key === '-') session.zoomBy(-1);
  else if (key === '0') session.zoomBy(0);
  else if (key === 'Escape') close();
  else return false;
  return true;
}

/** Whether a key pressed in the viewer, outside of the frame, is left to others. */
export function leftToOthers(event: KeyboardEvent): boolean {
  // Escape is the dialog's own; keys typed into a control are the control's.
  if (event.key === 'Escape' || event.ctrlKey || event.metaKey || event.altKey) return true;
  // With Shift, the arrows across are the frame's, which scrolls across with them where it has
  // the focus: they turn no page from the viewer's buttons either.
  return event.shiftKey && (event.key === 'ArrowLeft' || event.key === 'ArrowRight');
}
