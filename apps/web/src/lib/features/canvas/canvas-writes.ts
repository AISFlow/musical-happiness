/**
 * What is changed on a canvas view, written element by element. The view
 * keeps the places of all its cards as one member (`canvasPositions`), its
 * notes, frames, shapes and references as another (`canvasItems`) and the
 * arrows drawn on it as a third (`canvasEdges`), so a write sends each member
 * it changes whole: that of the view as last read, with the changes put over
 * it. It is sent with the time of that reading (`readAt`) and refused (409)
 * when the view changed since, as it does when another editor moved another
 * card at the same moment; the view is then read again and the changes put
 * over what it holds now, a few times at most. Undo puts back what the edit
 * changed as it was, and only that: a card another editor moved meanwhile
 * stays where it was put, and a note keeps the words they wrote.
 */
import {
  CANVAS_EDGES_MAX,
  changedEdges,
  changedItems,
  changesBack,
  edgesBetween,
  storedEdges,
  storedItems,
  type CanvasItem,
  type Changes,
  type DrawnEdge,
  type Edges,
  type Items,
} from '$lib/logic/canvas-items.ts';
import type { Point } from '$lib/logic/viewport.ts';
import type { BlockPatch, BoardView } from '$lib/logic/wire.ts';
import { performBoardAction } from '$lib/state/board-sync.ts';
import { isBackendError } from '$lib/state/backend.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import { mergedPositions, storedPositions } from './canvas.ts';

/** How many times a write is sent when the view keeps changing under it. */
export const CANVAS_WRITE_ATTEMPTS = 3;

/** One change of a canvas: of each card, item and drawn edge named, what becomes of it. */
export interface CanvasEdit {
  /** Where each card named lies, or null: nowhere of its own. */
  readonly places?: Readonly<Record<string, Point | null>> | undefined;
  readonly items?: Changes<CanvasItem> | undefined;
  readonly edges?: Changes<DrawnEdge> | undefined;
}

type Members = Pick<BoardView['fields'], 'canvasPositions' | 'canvasItems' | 'canvasEdges'>;

export function isEmptyEdit({ places = {}, items = {}, edges = {} }: CanvasEdit): boolean {
  return [places, items, edges].every((part) => Object.keys(part).length === 0);
}

/** Makes `edit` on the view, as one change that undo takes back. */
export async function writeCanvas(
  board: BoardStore,
  viewId: string,
  edit: CanvasEdit,
  description: string,
): Promise<void> {
  const view = board.view(viewId);
  if (!view) return;
  const { canvasPositions, canvasItems, canvasEdges } = view.fields;
  const stored = storedPositions(canvasPositions);
  const back: CanvasEdit = {
    places:
      edit.places &&
      Object.fromEntries(Object.keys(edit.places).map((id) => [id, stored[id] ?? null])),
    items: edit.items && changesBack(storedItems(canvasItems), edit.items),
    edges: edit.edges && changesBack(storedEdges(canvasEdges), edit.edges),
  };
  await performBoardAction(
    board,
    () => writeEdit(board, viewId, edit),
    () => writeEdit(board, viewId, back),
    description,
  );
}

/** Writes `edit` over the view as it is read, again over a newer reading when it changed. */
async function writeEdit(board: BoardStore, viewId: string, edit: CanvasEdit): Promise<void> {
  let read: BoardView | undefined = board.view(viewId);
  for (let attempt = 1; read; attempt += 1) {
    const [forward, backward] = patches(read, edit, board);
    try {
      await board.writeView(viewId, { ...forward, readAt: read.updatedAt }, backward);
      return;
    } catch (error) {
      const changed = isBackendError(error) && error.status === 409;
      if (!changed || attempt >= CANVAS_WRITE_ATTEMPTS) throw error;
      read = await readAgain(board, viewId);
    }
  }
}

/** Over the most a view holds, the edges of elements that are gone go. */
function edgesToStore(edges: Edges, items: Items, board: BoardStore): Edges {
  if (Object.keys(edges).length <= CANVAS_EDGES_MAX) return edges;
  const present = new Set([...board.cards.map((card) => card.id), ...Object.keys(items)]);
  return Object.fromEntries(edgesBetween(edges, present));
}

/** The members `edit` changes, as they are after it over the view `read`. */
function membersAfter(read: BoardView, edit: CanvasEdit, board: BoardStore): Members {
  const { canvasPositions, canvasItems, canvasEdges } = read.fields;
  const items = changedItems(storedItems(canvasItems), edit.items ?? {});
  return {
    ...(edit.places && {
      canvasPositions: mergedPositions(
        canvasPositions,
        edit.places,
        board.cards.map((card) => card.id),
      ),
    }),
    ...(edit.items && { canvasItems: items }),
    ...(edit.edges && {
      canvasEdges: edgesToStore(changedEdges(storedEdges(canvasEdges), edit.edges), items, board),
    }),
  };
}

/** The patch that makes `edit` over the view `read`, and the one that takes it back. */
function patches(read: BoardView, edit: CanvasEdit, board: BoardStore): [BlockPatch, BlockPatch] {
  const after = membersAfter(read, edit, board);
  const names = Object.keys(after) as (keyof Members)[];
  const patchTo = (members: Members): BlockPatch => {
    const held = names.filter((name) => Object.keys(members[name] ?? {}).length > 0);
    return {
      updatedFields: Object.fromEntries(held.map((name) => [name, members[name]])),
      deletedFields: names.filter((name) => !held.includes(name)),
    };
  };
  return [patchTo(after), patchTo(read.fields)];
}

/**
 * The view as the backend holds it now, or as shown where that is newer (a change
 * message came first). Read from the backend, not the board's list, which is not
 * read again once the board is left.
 */
async function readAgain(board: BoardStore, viewId: string): Promise<BoardView | undefined> {
  const views = await board.workspace.backend.views(board.boardId);
  const read = views.find((view) => view.id === viewId);
  const shown = board.view(viewId);
  if (!read) return undefined;
  return shown && shown.updatedAt > read.updatedAt ? shown : read;
}
