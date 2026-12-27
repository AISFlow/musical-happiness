/** The heads of the arrows of a canvas: one drawn for each color an arrow has (ArrowHeads.svelte). */
import type { CanvasColor } from '$lib/logic/canvas-items.ts';

export type HeadColor = CanvasColor | 'selected' | undefined;

export function headId(viewId: string, color: HeadColor): string {
  return `canvas-head-${viewId}-${color ?? 'plain'}`;
}
