/** What the elements of a canvas draw themselves from and act on, given by CanvasView.svelte. */
import { createContext } from 'svelte';

import type { BoardView } from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import type { CitedPapers } from './cited-papers.svelte.ts';
import type { Whiteboard } from './whiteboard.svelte.ts';

export interface CanvasContext {
  readonly board: BoardStore;
  readonly view: BoardView;
  readonly whiteboard: Whiteboard;
  readonly papers: CitedPapers;
  /** Whether the reader changes the canvas: not while it is presented. */
  readonly writes: boolean;
  openCard(cardId: string): void;
}

export const [getCanvas, setCanvas] = createContext<CanvasContext>();
