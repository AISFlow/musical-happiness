/**
 * The place of a transclusion where a body is only read (render.ts,
 * BodyView.svelte), and what the app gives to draw what it shows into it: an
 * element `div[data-transclusion]` holding the identifier of the card, the
 * page or the unit it shows (`data-target-id`) and the heading whose part
 * alone it shows, if any (`data-heading`). The editor draws the same place
 * (transclusion.ts). This module imports nothing of the editor: a body read
 * stays light.
 *
 * What is drawn into the place comes from `TransclusionHost.mount`, which the
 * app gives, so that nothing here knows of pages or of their state: the title
 * and the content are read there, for whoever reads, as a reference's title
 * is. Without it, and for a transclusion that names nothing (one emptied for
 * a reader by link), the place says that what it shows cannot be seen; the
 * heading is then not told either.
 */
import { m } from '$lib/i18n/paraglide/messages.js';

import { isBlockId, isTransclusionHeading } from './schema-rules.ts';

export const TRANSCLUSION_ATTRIBUTE = 'data-transclusion';
export const TARGET_ID_ATTRIBUTE = 'data-target-id';
export const HEADING_ATTRIBUTE = 'data-heading';

/** What a transclusion shows: a card, a page or a unit, or the part of it below one heading. */
export interface TranscludedTarget {
  readonly id: string;
  readonly heading?: string | undefined;
}

/** Draws what `target` names into `place`, and gives back what stops drawing it. */
export type MountTransclusion = (place: HTMLElement, target: TranscludedTarget) => () => void;

/** What the app gives a body that may show transclusions. */
export interface TransclusionHost {
  mount: MountTransclusion;
  /**
   * What `![[` offers for what was typed after it, as the editor's lists
   * take it: a value (transclusion-suggest.ts) and what is shown. Where it
   * is not given, the body is only read.
   */
  choices?: (query: string) => Promise<{ value: string; label: string }[]>;
}

/** What a transclusion's attributes name, or nothing for one that names nothing. */
export function targetOf(id: unknown, heading: unknown): TranscludedTarget | undefined {
  if (typeof id !== 'string' || !isBlockId(id)) return undefined;
  return isTransclusionHeading(heading) ? { id, heading: heading as string } : { id };
}

/** Says, in `place`, that what the transclusion shows cannot be seen. */
function drawUnseen(place: HTMLElement): () => void {
  const said = place.ownerDocument.createElement('p');
  said.className = 'my-1 rounded-lg border px-4 py-3 text-sm text-muted-foreground';
  said.setAttribute('data-transclusion-state', 'unseen');
  said.textContent = m.editor_transclusion_unseen();
  place.replaceChildren(said);
  return () => {
    said.remove();
  };
}

/** Draws what a transclusion shows into its place, or says it cannot be seen; gives back what stops it. */
export function drawTransclusion(
  place: HTMLElement,
  target: TranscludedTarget | undefined,
  mount: MountTransclusion | undefined,
): () => void {
  return target && mount ? mount(place, target) : drawUnseen(place);
}

/**
 * Draws what the transclusions under `root`, a body drawn for reading
 * (render.ts), show, and gives back what stops drawing them. `_placed` are
 * what was placed in `root`, so that an attachment draws again when they
 * change.
 */
export function mountTransclusions(
  root: HTMLElement,
  mount: MountTransclusion | undefined,
  ..._placed: unknown[]
): () => void {
  const stops = [...root.querySelectorAll<HTMLElement>(`div[${TRANSCLUSION_ATTRIBUTE}]`)]
    // A transclusion drawn inside another of this body is that one's to draw; `root` may
    // itself be what a transclusion shows (TransclusionBlock.svelte), whose own are its.
    .filter((place) => {
      const outer = place.parentElement?.closest(`[${TRANSCLUSION_ATTRIBUTE}]`);
      return !outer || !root.contains(outer);
    })
    .map((place) =>
      drawTransclusion(
        place,
        targetOf(place.getAttribute(TARGET_ID_ATTRIBUTE), place.getAttribute(HEADING_ATTRIBUTE)),
        mount,
      ),
    );
  return () => {
    for (const stop of stops) stop();
  };
}

/** The place of a transclusion drawn for reading, as the editor draws it. */
export function drawTransclusionPlace(page: Document, id: unknown, heading: unknown): HTMLElement {
  const place = page.createElement('div');
  place.className = 'doc-transclusion';
  place.setAttribute(TRANSCLUSION_ATTRIBUTE, '');
  place.setAttribute(TARGET_ID_ATTRIBUTE, typeof id === 'string' ? id : '');
  if (typeof heading === 'string' && heading !== '') place.setAttribute(HEADING_ATTRIBUTE, heading);
  return place;
}
