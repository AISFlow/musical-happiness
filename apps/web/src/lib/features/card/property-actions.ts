/**
 * Changes to the definitions of a board's card properties, sent through the
 * board store. What has to change is worked out in `property-change.ts`;
 * this file sends it: the board first, then the views and cards that go
 * with it, all under one undo group, so that one "undo" takes the whole
 * change back.
 *
 * There is no write that changes a board and many of its blocks at once
 * (the store has none, and the contract names none), so a change of
 * kind on a board with many values is many writes.
 */
import type { OptionCallbacks } from '$lib/components/properties/index.ts';
import {
  isRelationLinksValue,
  type BoardView,
  type Container,
  type PropertyOption,
  type PropertyTemplate,
  type PropertyType,
  type PropertyValue,
  type RollupSettings,
} from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/board.svelte.ts';

import {
  newOption,
  newProperty,
  reciprocalPropertyId,
  viewWithoutProperty,
  type TypeChangePlan,
} from './property-change.ts';

const templateOf = (board: BoardStore, propertyId: string): PropertyTemplate | undefined =>
  board.board?.cardProperties.find((template) => template.id === propertyId);

/** The board with one of its property definitions replaced. */
const withTemplate =
  (propertyId: string, change: (template: PropertyTemplate) => PropertyTemplate) =>
  (board: Container): Container => ({
    ...board,
    cardProperties: board.cardProperties.map((template) =>
      template.id === propertyId ? change(template) : template,
    ),
  });

/**
 * Adds a property of a kind at the end of the list. A table that is being
 * looked at shows it at once, as a new column. Returns the identifier of the
 * property, or undefined when the board refused it.
 */
export async function addProperty(
  board: BoardStore,
  view: BoardView | undefined,
  type: PropertyType,
  typeName: string,
): Promise<string | undefined> {
  if (!board.board) return undefined;
  const template = newProperty(type, typeName, board.board.cardProperties);
  return board.inOneStep(async (groupId) => {
    await board.changeBoard(
      (current) => ({ ...current, cardProperties: [...current.cardProperties, template] }),
      'addProperty',
      groupId,
    );
    if (!templateOf(board, template.id)) return undefined;
    if (view?.fields.viewType === 'table') {
      await board.changeView(
        view.id,
        (current) => ({
          ...current,
          fields: {
            ...current.fields,
            shownProperties: [...current.fields.shownProperties, template.id],
          },
        }),
        'addProperty',
        groupId,
      );
    }
    return template.id;
  });
}

/** Gives a property another name. An empty name, or the one it has, changes nothing. */
export async function renameProperty(
  board: BoardStore,
  propertyId: string,
  name: string,
): Promise<void> {
  const trimmed = name.trim();
  if (trimmed === '' || templateOf(board, propertyId)?.name === trimmed) return;
  await board.changeBoard(
    withTemplate(propertyId, (template) => ({ ...template, name: trimmed })),
    'renameProperty',
  );
}

export interface RelationPairingInput {
  /** Target board ID, or `undefined` to return to same-board relation. */
  pairedBoardId: string | undefined;
  /** Whether to maintain a synchronized reciprocal property on `pairedBoardId`. */
  twoWay: boolean;
  /** Display name for the reciprocal property created/updated on `pairedBoardId`. */
  reciprocalName: string;
}

/**
 * Configures target board and optional two-way reciprocal pairing for a relation
 * property on `board`. Sends directly to `patchContainer` so server-side dual-board
 * Edit permission checks (403/404) are enforced before updating board state.
 */
export async function configureRelationPairing(
  board: BoardStore,
  propertyId: string,
  input: RelationPairingInput,
): Promise<boolean> {
  const current = templateOf(board, propertyId);
  if (current?.type !== 'relation' || !board.board) return false;
  const targetBoardId = input.pairedBoardId?.trim() || undefined;
  const twoWay = Boolean(targetBoardId && input.twoWay);
  const reciprocalName = input.reciprocalName.trim();
  const target = board.workspace.containers.find((container) => container.id === targetBoardId);
  const pairedPropertyId = twoWay
    ? reciprocalPropertyId(current, board.boardId, target, reciprocalName)
    : undefined;
  const { pairedBoardId: _oldBoard, pairedPropertyId: _oldProp, ...base } = current;
  const updatedTemplate: PropertyTemplate = {
    ...base,
    ...(targetBoardId ? { pairedBoardId: targetBoardId } : {}),
    ...(pairedPropertyId ? { pairedPropertyId } : {}),
  };
  try {
    const updated = await board.workspace.backend.patchContainer(board.boardId, {
      updatedCardProperties: [updatedTemplate],
      ...(twoWay && reciprocalName
        ? { pairedPropertyNames: { [propertyId]: reciprocalName } }
        : {}),
    });
    takeBoard(board, updated);
    return true;
  } catch (error) {
    board.workspace.report('save', error);
    return false;
  }
}

/**
 * Takes the board a write sent back as one an event brings is taken (board-runtime.ts):
 * not one of another board the store went to meanwhile, nor one older than an event
 * brought first.
 */
function takeBoard(board: BoardStore, updated: Container): void {
  const shown = board.board;
  if (board.boardId === updated.id && (!shown || updated.updatedAt >= shown.updatedAt)) {
    board.board = updated;
  }
}

function sameRollup(
  first: RollupSettings | undefined,
  second: RollupSettings | undefined,
): boolean {
  return (
    first?.source === second?.source &&
    first?.aggregate === second?.aggregate &&
    (first?.propertyId ?? undefined) === (second?.propertyId ?? undefined) &&
    (first?.relationPropertyId ?? undefined) === (second?.relationPropertyId ?? undefined)
  );
}

export type PropertySettingsResult = { ok: true } | { ok: false; error?: unknown };

/**
 * Changes what a property computes, or where the whole days of a date property end
 * as deadlines: its `formula`, its `rollup`, its `deadlineTzMode`. A setting the
 * server refuses (a formula that reads in a circle) leaves the board as it was and
 * returns `{ ok: false, error }` scoped strictly to that mutation.
 */
export async function setPropertySettings(
  board: BoardStore,
  propertyId: string,
  settings: Pick<PropertyTemplate, 'formula' | 'rollup' | 'deadlineTzMode'>,
): Promise<PropertySettingsResult> {
  const failure: { caught: boolean; error: unknown } = { caught: false, error: undefined };
  await board.changeBoard(
    withTemplate(propertyId, (template) => ({ ...template, ...settings })),
    'changePropertySettings',
    undefined,
    (caught) => {
      failure.caught = true;
      failure.error = caught;
    },
  );
  if (failure.caught) return { ok: false, error: failure.error };
  const stored = templateOf(board, propertyId);
  if (!stored) return { ok: false };
  if ('formula' in settings && (stored.formula ?? '') !== (settings.formula ?? '')) {
    return { ok: false };
  }
  if ('rollup' in settings && !sameRollup(stored.rollup, settings.rollup)) {
    return { ok: false };
  }
  if (
    'deadlineTzMode' in settings &&
    (stored.deadlineTzMode ?? 'local') !== (settings.deadlineTzMode ?? 'local')
  ) {
    return { ok: false };
  }
  return { ok: true };
}

/**
 * Whether the server takes `value` written under a property of the kind
 * `type`: a date value under a date, any other value under any other kind.
 * A card relation takes a list of identifiers, but checks each card it names
 * again, as it would a new one: whether it takes the list is not known here.
 */
function fitsKind(value: PropertyValue | undefined, type: PropertyType | undefined): boolean {
  const isDate = typeof value === 'object' && !Array.isArray(value);
  const isRelationLinks = isRelationLinksValue(value);
  if (type === 'relation') {
    return Array.isArray(value) && (value.length === 0 || isRelationLinks);
  }
  if (type === 'date') return isDate;
  return !isDate && !isRelationLinks;
}

/**
 * Changes the kind of a property as planned. Undo goes back the other way,
 * so a value that goes is taken out where undo can write it back: after the
 * definition changes when the new kind takes it, before when only the old
 * kind does, and not at all when neither does (it stays on the card, where
 * the new kind shows nothing of it). Then the views that leaned on the old
 * kind change, and the values rewritten for the new one are written. A
 * refused definition changes nothing: what went before it comes back.
 *
 * A relation value written back under a relation is checked card by card
 * again: one that names a card gone for good is refused then, and is lost.
 */
export async function changePropertyType(board: BoardStore, plan: TypeChangePlan): Promise<void> {
  const { template, values } = plan;
  await board.inOneStep(async (groupId) => {
    const oldType = templateOf(board, template.id)?.type;
    const valueOf = (cardId: string) => board.card(cardId)?.fields.properties[template.id];
    const newTakes = (cardId: string) =>
      template.type !== 'relation' && fitsKind(valueOf(cardId), template.type);
    const removed = [...values].filter(([, value]) => value === undefined).map(([id]) => id);
    const first = removed.filter((id) => !newTakes(id) && fitsKind(valueOf(id), oldType));
    const left = new Set(removed.filter((id) => !newTakes(id)));
    const before = new Map(first.map((cardId) => [cardId, valueOf(cardId)]));
    const setAll = (entries: Iterable<[string, PropertyValue | undefined]>) =>
      Promise.all(
        [...entries].map(([cardId, value]) =>
          board.setCardProperty(cardId, template.id, value, groupId),
        ),
      );
    await setAll(first.map((cardId) => [cardId, undefined]));
    await board.changeBoard(
      withTemplate(template.id, () => template),
      'changePropertyType',
      groupId,
    );
    // Refused: the views stay as they are, and the values come back.
    if (templateOf(board, template.id)?.type !== template.type) {
      await setAll(before);
      return;
    }
    await Promise.all([
      ...board.views.map((view) =>
        board.changeView(
          view.id,
          (current) => viewWithoutProperty(current, template.id, template.type),
          'changePropertyType',
          groupId,
        ),
      ),
      setAll([...values].filter(([cardId]) => !left.has(cardId))),
    ]);
  });
}

/**
 * Deletes a property: the definition, and every mention of it in the views.
 * The values stay on the cards, where nothing shows them any more: bringing
 * the property back (undo) brings them back with it, in one write.
 */
export async function deleteProperty(board: BoardStore, propertyId: string): Promise<void> {
  await board.inOneStep(async (groupId) => {
    await board.changeBoard(
      (current) => ({
        ...current,
        cardProperties: current.cardProperties.filter((template) => template.id !== propertyId),
      }),
      'deleteProperty',
      groupId,
    );
    if (templateOf(board, propertyId)) return;
    await Promise.all(
      board.views.map((view) =>
        board.changeView(
          view.id,
          (current) => viewWithoutProperty(current, propertyId),
          'deleteProperty',
          groupId,
        ),
      ),
    );
  });
}

/** What the editor of a select value reports about its options, applied to the board. */
export function optionCallbacks(board: BoardStore, propertyId: string): Required<OptionCallbacks> {
  const withOptions = (
    change: (options: PropertyOption[]) => PropertyOption[],
    description: string,
  ): Promise<void> =>
    board.changeBoard(
      withTemplate(propertyId, (template) => ({ ...template, options: change(template.options) })),
      description,
    );
  const replace =
    (option: PropertyOption, next: Partial<PropertyOption>) =>
    (options: PropertyOption[]): PropertyOption[] =>
      options.map((each) => (each.id === option.id ? { ...each, ...next } : each));
  return {
    onCreateOption: async (name) => {
      const option = newOption(name);
      await withOptions((options) => [...options, option], 'addOption');
      const made = templateOf(board, propertyId)?.options.some((each) => each.id === option.id);
      // The store has told the reader; the editor leaves the value alone.
      if (!made) throw new Error('the option was not made');
      return option;
    },
    onRenameOption: (option, name) => {
      void withOptions(replace(option, { label: name }), 'renameOption');
    },
    onRecolorOption: (option, color) => {
      void withOptions(replace(option, { color }), 'recolorOption');
    },
    onDeleteOption: (option) => {
      void withOptions(
        (options) => options.filter((each) => each.id !== option.id),
        'deleteOption',
      );
    },
  };
}
