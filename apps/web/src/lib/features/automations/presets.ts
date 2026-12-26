/**
 * Rules to start from, made for the board they are offered on: each names the
 * board's own properties and options, does with less where the board has less
 * (a card done is dated, ticked, or both; with nobody to assign, the admin is
 * told), and says what is missing where it could do nothing. None writes over
 * what somebody chose: a new card keeps its column and its owner, and the due
 * date is never the day a card was completed.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { completionDateOf, namesCompletion } from '$lib/logic/board-insights-completion.ts';
import { isCardCompleted, statusPropertyOf } from '$lib/logic/card-hierarchy.ts';
import { doneRuleOf } from '$lib/logic/filter-done.ts';
import {
  createCard,
  setCardProperty,
  type DoneRule,
  type PropertyTemplate,
} from '$lib/logic/wire.ts';
import type { AutomationAction, AutomationSettings } from '$lib/state/board-automation-types.ts';

import { fits } from './rule-draft.ts';

/** What a template reads of a board, and the admin it is offered to ('' where not known). */
export interface PresetBoard {
  properties: readonly PropertyTemplate[];
  doneWhen: DoneRule | null | undefined;
  dueDatePropertyId: string | null | undefined;
  userId: string;
}

/** What a template fills in of a rule. */
export type PresetRule = Pick<AutomationSettings, 'name' | 'trigger' | 'conditions' | 'actions'>;

export type PresetId = 'done' | 'sort' | 'own' | 'start' | 'due';

/** A template that fits the board, with its rule, or one that does not, with what it needs. */
export type Preset =
  | { id: PresetId; title: string; rule: PresetRule; needs?: undefined }
  | { id: PresetId; title: string; rule?: undefined; needs: string };

/** The board's status, else its first property of one option: the columns cards move along. */
function columnsOf(properties: readonly PropertyTemplate[]): PropertyTemplate | undefined {
  const status = statusPropertyOf(properties);
  return status && fits.column(status) ? status : properties.find(fits.column);
}

/** Whether a card with this option of `property` counts as done: by the board's rule, else its progress. */
function isDoneOption(board: PresetBoard, property: PropertyTemplate, optionId: string): boolean {
  const rule = doneRuleOf(board.doneWhen, board.properties);
  if (rule?.kind === 'option' && rule.propertyId === property.id) {
    return rule.optionIds.includes(optionId);
  }
  const card = createCard();
  setCardProperty(card, property.id, optionId);
  return isCardCompleted(card, board.properties, property);
}

/** The value that says a card is done, of the property that holds it. */
function doneValueOf(board: PresetBoard): { propertyId: string; to: string } | undefined {
  const rule = doneRuleOf(board.doneWhen, board.properties);
  const columns = columnsOf(board.properties);
  const asked = rule && board.properties.find((property) => property.id === rule.propertyId);
  for (const property of [asked, columns]) {
    const option = property?.options.find((one) => isDoneOption(board, property, one.id));
    if (property && option) return { propertyId: property.id, to: option.id };
  }
  const box = doneBoxOf(board);
  return box && { propertyId: box.id, to: 'true' };
}

/** The checkbox that says a card is done: the one the board's rule reads, else one named for it. */
function doneBoxOf({ properties, doneWhen }: PresetBoard): PropertyTemplate | undefined {
  const boxes = properties.filter((property) => property.type === 'checkbox');
  return (
    boxes.find((box) => box.id === doneWhen?.propertyId) ??
    boxes.find((box) => namesCompletion(box.name))
  );
}

/** A card moved to done is dated, and its box ticked: whichever the board has. */
function donePreset(board: PresetBoard): Preset {
  const preset = { id: 'done', title: m.automations_preset_done() } as const;
  const done = doneValueOf(board);
  if (!done) return { ...preset, needs: m.automations_preset_done_needs_status() };
  const date = completionDateOf(board.properties, board.dueDatePropertyId);
  const box = doneBoxOf(board);
  const actions: AutomationAction[] = [];
  if (box && box.id !== done.propertyId) {
    actions.push({
      type: 'setProperty',
      propertyId: box.id,
      value: { kind: 'text', text: 'true' },
    });
  }
  if (date) {
    actions.push({ type: 'setProperty', propertyId: date.id, value: { kind: 'today', days: 0 } });
  }
  if (actions.length === 0) return { ...preset, needs: m.automations_preset_done_needs_date() };
  return {
    ...preset,
    rule: {
      name: preset.title,
      trigger: { type: 'propertyChanged', ...done },
      conditions: [],
      actions,
    },
  };
}

/** The columns' property and its options before done, in the board's order. */
function stepsOf(board: PresetBoard): { propertyId: string; steps: string[] } | undefined {
  const columns = columnsOf(board.properties);
  if (!columns) return undefined;
  const ids = columns.options.map((option) => option.id);
  return {
    propertyId: columns.id,
    steps: ids.filter((id) => !isDoneOption(board, columns, id)),
  };
}

/** A new card with no column gets the first; one made in a column stays there. */
function sortPreset(board: PresetBoard): Preset {
  const preset = { id: 'sort', title: m.automations_preset_sort() } as const;
  const columns = stepsOf(board);
  const first = columns?.steps[0];
  if (!columns || first === undefined) {
    return { ...preset, needs: m.automations_preset_sort_needs() };
  }
  const { propertyId } = columns;
  return {
    ...preset,
    rule: {
      name: preset.title,
      trigger: { type: 'cardCreated' },
      conditions: [{ type: 'propertyEmpty', propertyId }],
      actions: [{ type: 'moveToColumn', propertyId, optionId: first }],
    },
  };
}

/** A new card that names nobody is the admin's. */
function ownPreset({ properties, userId }: PresetBoard): Preset {
  const preset = { id: 'own', title: m.automations_preset_own() } as const;
  const person = properties.find(fits.people);
  if (!person || userId === '') return { ...preset, needs: m.automations_preset_own_needs() };
  return {
    ...preset,
    rule: {
      name: preset.title,
      trigger: { type: 'cardCreated' },
      conditions: [{ type: 'propertyEmpty', propertyId: person.id }],
      actions: [{ type: 'addAssignee', propertyId: person.id, userId }],
    },
  };
}

/** A card in the first column moves to the next one once somebody is assigned. */
function startPreset(board: PresetBoard): Preset {
  const preset = { id: 'start', title: m.automations_preset_start() } as const;
  const columns = stepsOf(board);
  const [first, next] = columns?.steps ?? [];
  if (
    !columns ||
    first === undefined ||
    next === undefined ||
    !board.properties.some(fits.people)
  ) {
    return { ...preset, needs: m.automations_preset_start_needs() };
  }
  const { propertyId } = columns;
  return {
    ...preset,
    rule: {
      name: preset.title,
      trigger: { type: 'assigned' },
      conditions: [{ type: 'propertyEquals', propertyId, value: first }],
      actions: [{ type: 'moveToColumn', propertyId, optionId: next }],
    },
  };
}

/** The assignees are told of a deadline reached; the admin, on a board that assigns nobody. */
function duePreset({ properties, userId }: PresetBoard): Preset {
  const assignees = properties.some(fits.people);
  const title =
    assignees || userId === '' ? m.automations_preset_due() : m.automations_preset_due_me();
  const preset = { id: 'due', title } as const;
  if (!properties.some((property) => property.type === 'date')) {
    return { ...preset, needs: m.automations_preset_due_needs() };
  }
  if (!assignees && userId === '') return { ...preset, needs: m.automations_preset_own_needs() };
  return {
    ...preset,
    rule: {
      name: title,
      trigger: { type: 'dueReached' },
      conditions: [],
      actions: [{ type: 'notifyUsers', userIds: assignees ? [] : [userId], assignees }],
    },
  };
}

/** The templates for a board: those that fit it first, then those that need something it lacks. */
export function presetsFor(board: PresetBoard): Preset[] {
  const presets = [
    donePreset(board),
    sortPreset(board),
    ownPreset(board),
    startPreset(board),
    duePreset(board),
  ];
  return [...presets.filter((one) => one.rule), ...presets.filter((one) => !one.rule)];
}
