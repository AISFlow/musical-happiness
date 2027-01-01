/** What a table gives its rows (`RowHost`), and what the "more" menu of one works on. */
import { tick } from 'svelte';

import { TITLE_COLUMN_ID } from '$lib/logic/wire.ts';
import type { PairedBoardCards } from '$lib/state/paired-board-cards.svelte.ts';

import { activationOf } from '../selection.svelte.ts';

import { isEditableKind, readAsOrder, type RowHost, type TableReader } from './host.ts';
import { rowActionsOf, type RowActionsHost } from './row-actions.ts';
import type { TableController, TableSource } from './table-controller.svelte.ts';

/** The host of the rows of `table`: made once, it reads what changes each time it is asked. */
export function rowHostOf(
  table: TableController,
  source: TableSource,
  paired: PairedBoardCards,
  reader: () => TableReader,
): RowHost {
  const { board } = source;
  const actions: RowActionsHost = {
    ...source,
    grid: table.grid,
    selection: table.selection,
    say: (text) => {
      // The same words twice in a row would not be read again.
      table.said = '';
      void tick().then(() => {
        table.said = text;
      });
    },
  };
  return {
    get reader() {
      return reader();
    },
    get canEdit() {
      return table.canEdit;
    },
    cardsOf: (template) =>
      template.pairedBoardId && template.pairedBoardId !== board().boardId
        ? paired.cardsOf(template.pairedBoardId)
        : board().cardsById,
    ordering: (id) => readAsOrder(board(), id),
    cardHref: (cardId) => source.cardHref(cardId),
    open: (cardId) => {
      source.openCard(cardId);
    },
    activate: (card, template) => {
      if (!table.canEdit || !isEditableKind(template.type)) return;
      if (template.type === 'checkbox') {
        const checked = card.fields.properties[template.id] === 'true';
        void board().setCardProperty(card.id, template.id, checked ? '' : 'true');
      } else {
        table.editing.start(card.id, template.id);
      }
    },
    editTitle: (cardId) => {
      table.editing.start(cardId, TITLE_COLUMN_ID);
    },
    setValue: (cardId, propertyId, value) => {
      void board().setCardProperty(cardId, propertyId, value);
    },
    setTitle: (cardId, title) => {
      void board().setCardTitle(cardId, title);
    },
    toggleParent: (cardId) => {
      table.toggleParent(cardId);
    },
    rowActions: (card) => rowActionsOf(actions, card),
    pick: (cardId, event) => {
      const how = activationOf(event);
      if (!table.canEdit || how === undefined || !table.selection.press(cardId, how)) return false;
      // Shift and a press also select the text between; the rows are what was meant.
      if (how === 'range') document.getSelection()?.removeAllRanges();
      return true;
    },
    toggleSelected: (cardId, range) => {
      table.selection.press(cardId, range ? 'range' : 'toggle');
    },
  };
}
