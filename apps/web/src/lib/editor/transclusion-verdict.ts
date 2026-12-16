/**
 * Pure nesting/cycle verdict for transclusions, kept separate from
 * `transclusion-parts.ts` so `TransclusionHost` can enforce depth and cycle
 * rules synchronously without pulling `body-text.ts` or `schema.ts` into the
 * workspace shell bundle.
 */

/** How many transclusions may be drawn one inside the other: one in a body, and one in what it shows. */
export const MAX_TRANSCLUSION_NESTING = 2;

/** What a transclusion is drawn as where it stands. */
export type TransclusionVerdict = 'shown' | 'cycle' | 'deep';

/**
 * Whether a transclusion of `targetId` is drawn inside `chain`: the body it
 * stands in first, then what each transclusion around it shows, outermost
 * first. A target already in the chain is a cycle; a chain as long as
 * `MAX_TRANSCLUSION_NESTING` is as deep as transclusions are drawn.
 */
export function transclusionVerdict(
  chain: readonly string[],
  targetId: string,
): TransclusionVerdict {
  if (chain.includes(targetId)) return 'cycle';
  return chain.length > MAX_TRANSCLUSION_NESTING ? 'deep' : 'shown';
}
