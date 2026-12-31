/** A canvas view of the first board of the seed, on the backend in memory. */
import type { BoardView } from '$lib/logic/wire.ts';

import { openFirstBoard } from '../../state/support.ts';

/** The view with `fields`: `view` is what it is now. */
export async function openCanvasView(fields: object = {}) {
  const opened = await openFirstBoard();
  const { board } = opened;
  const made = await board.createView({
    title: 'Plane',
    fields: { ...board.views[0]?.fields, viewType: 'canvas', ...fields } as BoardView['fields'],
  });
  const view = () => {
    const now = made && board.view(made.id);
    if (!now) throw new Error('the canvas view is not there');
    return now;
  };
  return { ...opened, view };
}
