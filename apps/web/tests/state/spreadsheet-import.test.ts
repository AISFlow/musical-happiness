/**
 * A spreadsheet read into a board through the screens' state, over the
 * in-memory backend: the dialog's first mapping of the columns, rows added to
 * the open board as one step of the history (undone and redone whole), and a
 * new board of a sheet filed in the sidebar.
 */
import { describe, expect, it } from 'vitest';

import {
  fileStemOf,
  initialRows,
  mappingsOf,
  rowsForMode,
  rowsProblem,
} from '$lib/features/board-import/spreadsheet-mapping.ts';
import {
  importSpreadsheetBoard,
  importSpreadsheetCards,
  previewSpreadsheet,
} from '$lib/state/spreadsheet-import.ts';

import { openFirstBoard, settle, STATUS } from './support.ts';

const csv = (text: string, name = 'tasks.csv'): File =>
  new File([text], name, { type: 'text/csv' });

describe('the columns as the dialog first maps them', () => {
  it('fills a property of the same name when adding, and makes new ones for a new board', async () => {
    const { board, workspace } = await openFirstBoard();
    const file = csv('Title,status,Note\nOne,Doing,x\nTwo,Blocked,y\nThree,Doing,z\n');
    const preview = await previewSpreadsheet(workspace, file, { boardId: board.boardId });
    const properties = board.board?.cardProperties ?? [];
    const rows = initialRows(preview, properties, 'append');
    expect(rows.map((row) => row.choice)).toEqual(['title', `property:${STATUS}`, 'new']);
    expect(rowsProblem(rows)).toBeUndefined();
    expect(mappingsOf(rows)).toEqual([
      { column: 0, target: 'title' },
      { column: 1, target: 'property', propertyId: STATUS },
      { column: 2, target: 'newProperty', propertyType: 'text', name: 'Note' },
    ]);
    const fresh = rowsForMode(rows, preview, properties, 'new');
    expect(fresh.map((row) => row.choice)).toEqual(['title', 'new', 'new']);
    expect(fresh[1]?.type).toBe('select');
    expect(rowsProblem(fresh.map((row) => ({ ...row, choice: 'title' })))).toBeTruthy();
    expect(fileStemOf('C:\\data\\업무 목록.xlsx')).toBe('업무 목록');
  });
});

describe('importSpreadsheetCards', () => {
  it('adds the rows as one step of the history, undone and redone whole', async () => {
    const { board, workspace } = await openFirstBoard();
    const before = board.cards.length;
    const file = csv('Title,Status\nOne,Doing\nTwo,Blocked\n');
    const added = await importSpreadsheetCards(board, file, {
      columns: [
        { column: 0, target: 'title' },
        { column: 1, target: 'property', propertyId: STATUS },
      ],
    });
    await settle();
    expect(added.importedCount).toBe(2);
    expect(board.cards.map((card) => card.title)).toEqual(expect.arrayContaining(['One', 'Two']));
    const status = board.board?.cardProperties.find((property) => property.id === STATUS);
    expect(status?.options.map((option) => option.label)).toContain('Blocked');
    expect(workspace.undo.canUndo).toBe(true);

    await workspace.undo.undo();
    await settle();
    expect(board.cards).toHaveLength(before);
    expect(board.cards.some((card) => added.createdCardIds.includes(card.id))).toBe(false);
    // The option the rows added stays: it is the board's now.
    expect(
      board.board?.cardProperties
        .find((property) => property.id === STATUS)
        ?.options.map((option) => option.label),
    ).toContain('Blocked');

    await workspace.undo.redo();
    await settle();
    expect(board.cards).toHaveLength(before + 2);
    expect(board.cards.filter((card) => added.createdCardIds.includes(card.id))).toHaveLength(2);
  });

  it('leaves no step when the rows are refused', async () => {
    const { board, workspace } = await openFirstBoard();
    await expect(
      importSpreadsheetCards(board, csv('Title\nOne\n'), {
        columns: [{ column: 3, target: 'title' }],
      }),
    ).rejects.toMatchObject({ status: 400 });
    expect(workspace.undo.canUndo).toBe(false);
  });
});

describe('importSpreadsheetBoard', () => {
  it('makes a board of a table and a kanban by its first select, filed in the sidebar', async () => {
    const { workspace } = await openFirstBoard();
    const made = await importSpreadsheetBoard(
      workspace,
      csv('Task,Stage\nOne,Todo\nTwo,Done\nThree,Todo\n', 'plan.csv'),
      { boardTitle: '계획' },
    );
    expect(made.importedCount).toBe(3);
    expect(made.board.title).toBe('계획');
    const filed = workspace.sidebar.flatMap((entry) => entry.containers);
    expect(filed.map((container) => container.id)).toContain(made.boardId);
    const opened = await workspace.openBoard(made.boardId);
    expect(opened.views.map((view) => view.fields.viewType)).toEqual(['table', 'board']);
    expect(opened.views[0]?.id).toBe(made.viewId);
    expect(opened.cards.map((card) => card.title).sort()).toEqual(['One', 'Three', 'Two']);
  });
});
