/**
 * Rules to start from, made for the board they are offered on: each names the
 * board's own properties and options, does with less where the board has less
 * (a card done is dated, ticked, or both; with nobody to assign, the admin is
 * told), and says what is missing where it could do nothing. None writes over
 * what somebody chose: a new card keeps its column and its owner, and the due
 * date is never the day a card was completed.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  completionDateOf,
  dueDateOf,
  namesCompletion,
} from '$lib/logic/board-insights-completion.ts';
import { isCardCompleted, statusPropertyOf } from '$lib/logic/card-hierarchy.ts';
import { doneRuleOf } from '$lib/logic/filter-done.ts';
import {
  createCard,
  setCardProperty,
  type DoneRule,
  type PropertyTemplate,
} from '$lib/logic/wire.ts';
import type {
  AutomationAction,
  AutomationCondition,
  AutomationSettings,
} from '$lib/state/board-automation-types.ts';

import { fits, NAME_MAX } from './rule-draft.ts';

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

/** What alone a template of done cards writes, where the box and the date are a rule each. */
type DonePart = 'box' | 'date';

/**
 * A template that fits the board, with its rule, or one that does not, with
 * what it needs. `option` and `part` tell apart those of one kind, each for a
 * value that means done and for what it writes.
 */
export type Preset = {
  id: PresetId;
  title: string;
  option?: string;
  part?: DonePart | undefined;
} & ({ rule: PresetRule; needs?: undefined } | { rule?: undefined; needs: string });

/**
 * The property whose options are the columns cards move along: the board's
 * status, else the one its rule of done reads. A select of another meaning
 * (a priority, a category) is none: "changes to Low" finishes no card.
 */
function columnsOf({ properties, doneWhen }: PresetBoard): PropertyTemplate | undefined {
  const status = statusPropertyOf(properties);
  if (status && fits.column(status)) return status;
  return properties.find(
    (property) => property.id === doneWhen?.propertyId && fits.column(property),
  );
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

/** What says a card is done: a property, and every value of it that means so. */
interface DoneValues {
  propertyId: string;
  values: { id: string; label: string }[];
}

/** The options that mean done, of the board's rule before its status; else a ticked box. */
function doneValuesOf(board: PresetBoard): DoneValues | undefined {
  const asked = board.properties.find((property) => property.id === board.doneWhen?.propertyId);
  for (const property of [asked, columnsOf(board)]) {
    const values = property?.options.filter((one) => isDoneOption(board, property, one.id)) ?? [];
    if (property && values.length > 0) return { propertyId: property.id, values };
  }
  const box = doneBoxOf(board);
  return box && { propertyId: box.id, values: [{ id: 'true', label: m.automation_checked() }] };
}

/** The checkbox that says a card is done: the one the board's rule reads, else one named for it. */
function doneBoxOf({ properties, doneWhen }: PresetBoard): PropertyTemplate | undefined {
  const boxes = properties.filter((property) => property.type === 'checkbox');
  return (
    boxes.find((box) => box.id === doneWhen?.propertyId) ??
    boxes.find((box) => namesCompletion(box.name))
  );
}

/** What a board with neither a date nor a box to write lacks: a due date is not written over. */
function doneNeeds({ properties, dueDatePropertyId }: PresetBoard): string {
  const due = dueDateOf(properties, dueDatePropertyId);
  return due && namesCompletion(due.name)
    ? m.automations_preset_done_needs_other_due({ property: due.name })
    : m.automations_preset_done_needs_date();
}

/** What a rule of done cards does, and for which of them. */
interface DoneWrite extends Pick<PresetRule, 'conditions' | 'actions'> {
  part?: DonePart;
  title: string;
}

/**
 * A card moved to done is dated, and its box ticked: whichever the board has.
 * A rule fires on one option, so a board with several that mean done gets a
 * template for each, which names it. There a card may go on from one to the
 * next ("Done", then "Shipped"): only the first of them dates it. A rule's
 * conditions hold back all it does, so the box is then a rule of its own: a
 * card opened again keeps its date, and is ticked once more when it is done.
 */
function donePresets(board: PresetBoard): Preset[] {
  const general = { id: 'done', title: m.automations_preset_done() } as const;
  const done = doneValuesOf(board);
  if (!done) return [{ ...general, needs: m.automations_preset_done_needs_status() }];
  const { propertyId, values } = done;
  const date = completionDateOf(board.properties, board.dueDatePropertyId);
  const box = doneBoxOf(board);
  const ticks: AutomationAction[] =
    box && box.id !== propertyId
      ? [{ type: 'setProperty', propertyId: box.id, value: { kind: 'text', text: 'true' } }]
      : [];
  const dates: AutomationAction[] = date
    ? [{ type: 'setProperty', propertyId: date.id, value: { kind: 'today', days: 0 } }]
    : [];
  const actions = [...ticks, ...dates];
  if (actions.length === 0) return [{ ...general, needs: doneNeeds(board) }];
  const several = values.length > 1;
  const undated: AutomationCondition[] =
    several && date ? [{ type: 'propertyEmpty', propertyId: date.id }] : [];
  const writes: DoneWrite[] =
    several && ticks.length > 0 && dates.length > 0
      ? [
          { part: 'box', title: m.automations_preset_done_box(), conditions: [], actions: ticks },
          {
            part: 'date',
            title: m.automations_preset_done_date(),
            conditions: undated,
            actions: dates,
          },
        ]
      : [{ title: general.title, conditions: undated, actions }];
  return values.flatMap(({ id: to, label }) =>
    writes.map(({ part, title: kind, ...does }) => {
      const title = several
        ? m.automations_preset_done_option({ title: kind, value: label })
        : kind;
      return {
        id: general.id,
        title,
        option: to,
        part,
        rule: {
          name: title.length > NAME_MAX ? kind : title,
          trigger: { type: 'propertyChanged', propertyId, to },
          ...does,
        },
      };
    }),
  );
}

/** The columns' property and its options before done, in the board's order. */
function stepsOf(board: PresetBoard): { propertyId: string; steps: string[] } | undefined {
  const columns = columnsOf(board);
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
    ...donePresets(board),
    sortPreset(board),
    ownPreset(board),
    startPreset(board),
    duePreset(board),
  ];
  return [...presets.filter((one) => one.rule), ...presets.filter((one) => !one.rule)];
}
