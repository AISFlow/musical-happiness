/**
 * The exports of a view's "…" (features/view-header/view-export.ts): what is
 * saved is what was shown when it was asked for, whatever is shown once the
 * module that saves it is loaded; one that cannot be loaded is told.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import { staleBuild } from '$lib/chunk-reload.svelte.ts';
import {
  viewExportActions,
  type ViewExportLoaders,
} from '$lib/features/view-header/view-export.ts';

import { loadTemplates, openFirstBoard, settle, setup } from '../../state/support.ts';

type Csv = Awaited<ReturnType<NonNullable<ViewExportLoaders['csv']>>>;
type Ics = Awaited<ReturnType<NonNullable<ViewExportLoaders['ics']>>>;

afterEach(() => {
  vi.restoreAllMocks();
});

/** The first board, its first view with days to put cards on, and one card of it. */
async function dated() {
  const { workspace, board } = await openFirstBoard(setup(await loadTemplates()));
  const date = board.board?.cardProperties.find(({ type }) => type === 'date');
  const [first] = board.orderedViews;
  if (!first || !date) throw new Error('the seed has no view or no date');
  await board.setViewFields(first.id, { dateProperty: date.id });
  const view = board.view(first.id);
  if (!view) throw new Error('the view is gone');
  const cards = board.realCards.slice(0, 1);
  expect(cards).toHaveLength(1);
  return { workspace, board, view, cards };
}

describe('the exports of a view', () => {
  it('save the cards and the addresses there were when they were asked for', async () => {
    const { board, view, cards } = await dated();
    let shown = cards;
    let base = '/asked';
    let csvLoaded: (module: Csv) => void = () => undefined;
    let icsLoaded: (module: Ics) => void = () => undefined;
    const actions = viewExportActions(
      board,
      view,
      () => shown,
      (id) => `${base}?card=${id}`,
      false,
      {
        csv: () => new Promise((resolve) => (csvLoaded = resolve)),
        ics: () => new Promise((resolve) => (icsLoaded = resolve)),
      },
    );
    for (const id of ['export-csv', 'export-ics']) {
      const action = actions.find((one) => one.id === id);
      expect(action, id).toBeDefined();
      action?.run?.();
    }

    // Other cards are shown, at another address, while both modules are on their way.
    shown = [];
    base = '/elsewhere';
    const saveViewCsv = vi.fn<Csv['saveViewCsv']>(() => Promise.resolve());
    const addresses: string[] = [];
    csvLoaded({ saveViewCsv });
    icsLoaded({
      saveViewIcs: (_board, _view, saved, hrefOf) => {
        addresses.push(...saved.map(({ id }) => hrefOf(id)));
      },
    });
    await settle();
    expect(saveViewCsv.mock.calls.map(([, { id }, saved]) => [id, saved])).toEqual([
      [view.id, cards],
    ]);
    expect(addresses).toEqual(cards.map(({ id }) => `/asked?card=${id}`));
  });

  it('tell the workspace when the module that saves them cannot be loaded', async () => {
    const { workspace, board, view, cards } = await dated();
    const stale = vi.spyOn(staleBuild, 'check').mockResolvedValue(false);
    const report = vi.spyOn(workspace, 'report');
    const gone = () => Promise.reject(new Error('the chunk is gone'));
    const loaders = { csv: gone, ics: gone };
    const [csv] = viewExportActions(board, view, () => cards, String, false, loaders);
    csv?.run?.();
    await settle();
    expect(stale).toHaveBeenCalled();
    expect(report).toHaveBeenCalledWith('load', expect.any(Error));
  });
});
