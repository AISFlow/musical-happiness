/**
 * Where a board's share dialog draws its intake forms and booking pages: for a board
 * that is no template, to a reader who manages its sharing.
 */
import { expect, it } from 'vitest';

import { boardShareAccess, sectionBoard } from '$lib/features/shell/board-share-section.ts';

import { createTestBoard } from '../../logic/support/factory.ts';

it('draws the forms of a board its admin shares, and of no template, wiki or other reader', () => {
  const board = createTestBoard();
  expect(sectionBoard(board, true)).toBe(board);
  expect(sectionBoard(board, false)).toBeUndefined();
  expect(sectionBoard({ ...board, isTemplate: true }, true)).toBeUndefined();
  expect(sectionBoard({ ...board, kind: 'wiki' }, true)).toBeUndefined();
  expect(sectionBoard(undefined, true)).toBeUndefined();
});

it('offers office hours, as forms, to the admins who share a board, and to no editor, guest or own space', () => {
  const board = createTestBoard();
  expect(boardShareAccess(board, { canShare: true, ownSpace: false, guest: false })).toEqual({
    board,
    forms: true,
    bookings: true,
  });
  // An editor makes cards but gives no public link of the board: the server refuses
  // them a booking page (403), so the dialog offers none.
  expect(
    boardShareAccess(board, { canShare: false, ownSpace: false, guest: false }),
  ).toBeUndefined();
  expect(boardShareAccess(board, { canShare: true, ownSpace: false, guest: true })).toEqual({
    board,
    forms: true,
    bookings: false,
  });
  expect(boardShareAccess(board, { canShare: true, ownSpace: true, guest: false })).toBeUndefined();
  expect(
    boardShareAccess(
      { ...board, isTemplate: true },
      { canShare: true, ownSpace: false, guest: false },
    ),
  ).toBeUndefined();
  expect(
    boardShareAccess({ ...board, kind: 'wiki' }, { canShare: true, ownSpace: false, guest: false }),
  ).toBeUndefined();
});
