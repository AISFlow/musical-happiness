/**
 * Where a board's share dialog draws its intake forms: for a board that is no
 * template, to a reader who manages its sharing.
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

it('grants board editors office hours without admin-only intake forms, and blocks guests, viewers and personal spaces', () => {
  const board = createTestBoard();
  expect(
    boardShareAccess(board, { canManageForms: true, canEdit: true, ownSpace: false, guest: false }),
  ).toEqual({ board, forms: true, bookings: true });
  expect(
    boardShareAccess(board, {
      canManageForms: false,
      canEdit: true,
      ownSpace: false,
      guest: false,
    }),
  ).toEqual({ board, forms: false, bookings: true });
  expect(
    boardShareAccess(board, { canManageForms: false, canEdit: true, ownSpace: false, guest: true }),
  ).toBeUndefined();
  expect(
    boardShareAccess(board, {
      canManageForms: false,
      canEdit: false,
      ownSpace: false,
      guest: false,
    }),
  ).toBeUndefined();
  expect(
    boardShareAccess(board, { canManageForms: true, canEdit: true, ownSpace: true, guest: false }),
  ).toBeUndefined();
  expect(
    boardShareAccess(
      { ...board, isTemplate: true },
      { canManageForms: false, canEdit: true, ownSpace: false, guest: false },
    ),
  ).toBeUndefined();
  expect(
    boardShareAccess(
      { ...board, kind: 'wiki' },
      { canManageForms: false, canEdit: true, ownSpace: false, guest: false },
    ),
  ).toBeUndefined();
});
