/**
 * A rule as the builder edits it ("when … if … then …"): which properties of the
 * board each part may name (the server's own check, `automation/check.rs`), the
 * part a kind starts as when it is chosen, a rule to start from, and the words of a
 * rule's summary in the list. Pure: the sheet and its tests share it.
 */
import { AUTOMATIONS } from '$lib/api/contract-bounds.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import { displayDateTime, type DisplayContext } from '$lib/logic/format.ts';
import type { PropertyTemplate, PropertyType } from '$lib/logic/wire.ts';
import type {
  AutomationAction,
  AutomationCondition,
  AutomationEffect,
  AutomationPatch,
  AutomationSettings,
  AutomationTrigger,
  AutomationValue,
} from '$lib/state/board-automation-types.ts';

import { ACTION_NAMES, CONDITION_NAMES, TRIGGER_NAMES } from './texts.ts';

/**
 * The kinds of each part, in the order the builder offers them: those of the Records of
 * their names, which name every kind of the contract's unions (a kind the server adds
 * fails the build until it is named, and is then offered).
 */
export const TRIGGER_TYPES = kindsOf(TRIGGER_NAMES);
export const CONDITION_TYPES = kindsOf(CONDITION_NAMES);
export const ACTION_TYPES = kindsOf(ACTION_NAMES);

function kindsOf<Kind extends string>(names: Record<Kind, unknown>): readonly Kind[] {
  return Object.keys(names) as Kind[];
}

/**
 * The server's limits (`fvoci_model::AUTOMATION_*`), generated from `contracts/openapi.json`
 * into `$lib/api/contract-bounds.ts`.
 */
export const AUTOMATIONS_MAX = AUTOMATIONS.perBoard;
export const CONDITIONS_MAX = AUTOMATIONS.conditionsMax;
export const ACTIONS_MAX = AUTOMATIONS.actionsMax;
export const NAME_MAX = AUTOMATIONS.nameMaxChars;
export const TEXT_MAX = AUTOMATIONS.textMaxChars;
export const DAYS_MAX = AUTOMATIONS.daysMax;
export const NOTIFY_MAX = AUTOMATIONS.notifyMax;

const TEXT_TYPES: readonly PropertyType[] = ['text', 'number', 'url', 'email', 'phone', 'checkbox'];
/** What the server keeps or computes by itself, which no part of a rule may name (`check.rs`). */
const AUTOMATIC_TYPES: readonly PropertyType[] = [
  'createdTime',
  'createdBy',
  'updatedTime',
  'updatedBy',
  'formula',
  'rollup',
];
const PEOPLE_TYPES: readonly PropertyType[] = ['person', 'multiPerson'];

/** What each part of a rule may name of the board's properties. */
export const fits = {
  /** What a change of fires a rule, and what is empty or not, or cleared. */
  any: (property: PropertyTemplate) => !AUTOMATIC_TYPES.includes(property.type),
  /** What a value is compared with: an option, or text. */
  compared: (property: PropertyTemplate) =>
    property.type === 'select' ||
    property.type === 'multiSelect' ||
    TEXT_TYPES.includes(property.type),
  /** What a rule sets: an option, text, or a date. */
  set: (property: PropertyTemplate) =>
    property.type === 'select' ||
    property.type === 'multiSelect' ||
    property.type === 'date' ||
    TEXT_TYPES.includes(property.type),
  people: (property: PropertyTemplate) => PEOPLE_TYPES.includes(property.type),
  column: (property: PropertyTemplate) => property.type === 'select',
} as const;

/** The first property that fits, and its first option. */
function first(properties: readonly PropertyTemplate[], fit: (p: PropertyTemplate) => boolean) {
  const property = properties.find(fit);
  return { propertyId: property?.id ?? '', optionId: property?.options[0]?.id ?? '' };
}

/** What a trigger of `type` starts as on a board of `properties`. */
export function triggerOf(
  type: AutomationTrigger['type'],
  properties: readonly PropertyTemplate[],
): AutomationTrigger {
  switch (type) {
    case 'propertyChanged':
      return { type, propertyId: first(properties, fits.any).propertyId };
    case 'cardCreated':
    case 'assigned':
    case 'unassigned':
    case 'dueReached':
    case 'commentAdded':
      return { type };
  }
}

/** What a condition of `type` starts as, `userId` the person it names first. */
export function conditionOf(
  type: AutomationCondition['type'],
  properties: readonly PropertyTemplate[],
  userId: string,
): AutomationCondition {
  switch (type) {
    case 'propertyEquals': {
      const property = properties.find(fits.compared);
      return { type, propertyId: property?.id ?? '', value: comparedWith(property) };
    }
    case 'propertyEmpty':
    case 'propertyNotEmpty':
      return { type, propertyId: first(properties, fits.any).propertyId };
    case 'assigneeIncludes':
      return { type, userId };
    case 'isTopLevel':
    case 'isChild':
      return { type };
  }
}

/** What an action of `type` starts as, `userId` the person it names first. */
export function actionOf(
  type: AutomationAction['type'],
  properties: readonly PropertyTemplate[],
  userId: string,
): AutomationAction {
  switch (type) {
    case 'moveToColumn':
      return { type, ...first(properties, fits.column) };
    case 'setProperty': {
      const property = properties.find(fits.set);
      return { type, propertyId: property?.id ?? '', value: valueFor(property) };
    }
    case 'clearProperty':
      return { type, propertyId: first(properties, fits.any).propertyId };
    case 'addAssignee':
    case 'removeAssignee':
      return { type, propertyId: first(properties, fits.people).propertyId, userId };
    case 'addComment':
      return { type, text: '' };
    case 'notifyUsers':
      return { type, userIds: [], assignees: true };
  }
}

/**
 * The value a comparison with `property` starts as, one its select shows: its first
 * option, or checked; no text for a property of text.
 */
export function comparedWith(property: PropertyTemplate | undefined): string {
  if (property?.type === 'checkbox') return 'true';
  return property?.options[0]?.id ?? '';
}

/** The value a set of `property` starts as: its first option, today, checked, or no text. */
export function valueFor(property: PropertyTemplate | undefined) {
  if (property?.type === 'select' || property?.type === 'multiSelect') {
    return { kind: 'option', optionId: property.options[0]?.id ?? '' } as const;
  }
  if (property?.type === 'date') return { kind: 'today', days: 0 } as const;
  if (property?.type === 'checkbox') return { kind: 'text', text: 'true' } as const;
  return { kind: 'text', text: '' } as const;
}

/**
 * The days a field's `text` says, as the server takes them: a whole number from
 * `-DAYS_MAX` to `DAYS_MAX`, written as such (no fraction, no exponent); `undefined`
 * for anything else, an empty field among it.
 */
export function daysOf(text: string): number | undefined {
  if (!/^-?\d+$/.test(text.trim())) return undefined;
  const days = Number(text);
  return Math.abs(days) <= DAYS_MAX ? days : undefined;
}

/** The kind among `kinds` that a select's `value` names, if it names one. */
export function kindOf<T extends string>(kinds: readonly T[], value: string): T | undefined {
  return kinds.find((kind) => kind === value);
}

/** A rule to start from: on new cards, a comment the admin writes; `timeZone` the reader's. */
export function newRule(timeZone: string): AutomationSettings {
  return {
    name: '',
    enabled: true,
    trigger: { type: 'cardCreated' },
    conditions: [],
    actions: [{ type: 'addComment', text: '' }],
    timeZone,
  };
}

/**
 * What the editor sends of a rule there is: all it shows, and not whether the rule
 * runs, which its switch alone changes (`enable`, `disable`), so that saving does not
 * turn back on a rule somebody turned off meanwhile.
 */
export function changeOf(settings: AutomationSettings): AutomationPatch {
  const { name, trigger, conditions, actions, timeZone } = settings;
  return { name, trigger, conditions, actions, timeZone };
}

/**
 * Whether the condition is whole: a property named, and a value to compare with (an
 * option, checked or not; for text, "is empty" says what no text would), a person.
 */
function conditionReady(condition: AutomationCondition): boolean {
  switch (condition.type) {
    case 'propertyEquals':
      return condition.propertyId !== '' && condition.value !== '';
    case 'propertyEmpty':
    case 'propertyNotEmpty':
      return condition.propertyId !== '';
    case 'assigneeIncludes':
      return condition.userId !== '';
    case 'isTopLevel':
    case 'isChild':
      return true;
  }
}

/** Whether the rule may be sent: a name, and every part that needs words or a choice has one. */
export function ruleReady(rule: AutomationSettings): boolean {
  if (rule.name.trim() === '' || rule.actions.length === 0) return false;
  const named = (id: string | null | undefined) => id === undefined || id === null || id !== '';
  if ('propertyId' in rule.trigger && !named(rule.trigger.propertyId)) return false;
  if (!rule.conditions.every(conditionReady)) return false;
  return rule.actions.every((action) => {
    switch (action.type) {
      case 'addComment':
        return action.text.trim() !== '';
      case 'notifyUsers': {
        const count = action.userIds?.length ?? 0;
        return count <= NOTIFY_MAX && (action.assignees === true || count > 0);
      }
      case 'moveToColumn':
        return action.propertyId !== '' && action.optionId !== '';
      case 'setProperty':
        return action.propertyId !== '' && valueReady(action.value);
      case 'clearProperty':
        return action.propertyId !== '';
      case 'addAssignee':
      case 'removeAssignee':
        return action.propertyId !== '' && action.userId !== '';
    }
  });
}

/** Whether a value a rule sets is one: an option chosen, days after today a whole number in bounds. */
function valueReady(value: AutomationValue): boolean {
  if (value.kind === 'option') return value.optionId !== '';
  if (value.kind !== 'today') return true;
  const days = value.days ?? 0;
  return Number.isInteger(days) && Math.abs(days) <= DAYS_MAX;
}

/** How the summary names what a rule names: a property, an option of one, a person. */
export interface Names {
  property: (propertyId: string) => string;
  option: (propertyId: string, optionId: string) => string;
  person: (userId: string) => string;
  /** A value of a property as a card holds it: options and people by name, a date as written. */
  value: (propertyId: string, value: unknown) => string;
}

function triggerText(trigger: AutomationTrigger, names: Names): string {
  const said = TRIGGER_NAMES[trigger.type]();
  switch (trigger.type) {
    case 'propertyChanged': {
      const property = names.property(trigger.propertyId);
      const to = trigger.to ? ` → ${names.option(trigger.propertyId, trigger.to)}` : '';
      return `${said}: ${property}${to}`;
    }
    case 'cardCreated':
      return trigger.from === 'form' ? `${said} (${m.automation_from_form()})` : said;
    case 'assigned':
    case 'unassigned':
      return trigger.propertyId ? `${said}: ${names.property(trigger.propertyId)}` : said;
    case 'dueReached':
    case 'commentAdded':
      return said;
  }
}

function conditionText(condition: AutomationCondition, names: Names): string {
  const said = CONDITION_NAMES[condition.type]();
  switch (condition.type) {
    case 'propertyEquals':
      return `${said}: ${names.property(condition.propertyId)} = ${names.option(condition.propertyId, condition.value)}`;
    case 'propertyEmpty':
    case 'propertyNotEmpty':
      return `${said}: ${names.property(condition.propertyId)}`;
    case 'assigneeIncludes':
      return condition.propertyId
        ? `${said}: ${names.property(condition.propertyId)} · ${names.person(condition.userId)}`
        : `${said}: ${names.person(condition.userId)}`;
    case 'isTopLevel':
    case 'isChild':
      return said;
  }
}

function actionText(action: AutomationAction, names: Names): string {
  const said = ACTION_NAMES[action.type]();
  switch (action.type) {
    case 'moveToColumn':
      return `${said}: ${names.option(action.propertyId, action.optionId)}`;
    case 'setProperty':
    case 'clearProperty':
      return `${said}: ${names.property(action.propertyId)}`;
    case 'addAssignee':
    case 'removeAssignee':
      return `${said}: ${names.person(action.userId)}`;
    case 'addComment':
      return `${said}: “${action.text}”`;
    case 'notifyUsers':
      return said;
  }
}

/** The three lines of a rule's summary: what fires it, what the card must be, what it does. */
export function ruleSummary(rule: AutomationSettings, names: Names) {
  return {
    when: triggerText(rule.trigger, names),
    if:
      rule.conditions.length === 0
        ? m.automation_every_card()
        : rule.conditions.map((condition) => conditionText(condition, names)).join(' · '),
    then: rule.actions.map((action) => actionText(action, names)).join(' · '),
  };
}

/** Whether a property that holds `value` holds nothing: what a card shows as empty. */
export const isEmptyValue = (value: unknown): boolean =>
  value === null ||
  value === undefined ||
  value === '' ||
  (Array.isArray(value) && value.length === 0);

/**
 * The names of a board's properties, options and people, for a summary or a dry run. A
 * property or an option the board no longer has is said to be gone, never by its identifier;
 * so is a value of such a property, which may be one.
 */
export function namesOf(
  properties: readonly PropertyTemplate[],
  personName: (userId: string) => string,
  context?: DisplayContext,
): Names {
  const property = (id: string) => properties.find((one) => one.id === id);
  const option = (id: string, optionId: string) => {
    const held = property(id);
    if (held?.type === 'checkbox') {
      return optionId === 'true' ? m.automation_checked() : m.automation_unchecked();
    }
    const label = held?.options.find((one) => one.id === optionId)?.label;
    const isText = held !== undefined && held.type !== 'select' && held.type !== 'multiSelect';
    return label ?? (isText ? optionId : m.automations_gone());
  };
  const value = (id: string, held: unknown): string => {
    if (isEmptyValue(held)) return m.automation_empty_value();
    if (Array.isArray(held)) return held.map((each) => value(id, each)).join(', ');
    if (typeof held === 'object' && held !== null) {
      const from: unknown = 'from' in held ? held.from : undefined;
      if (typeof from === 'number') {
        return context ? displayDateTime(from, context) : new Date(from).toLocaleString();
      }
      return typeof from === 'string' ? from : JSON.stringify(held);
    }
    const text = typeof held === 'string' ? held : JSON.stringify(held);
    const type = property(id)?.type;
    if (type === 'person' || type === 'multiPerson') return personName(text);
    return option(id, text);
  };
  return {
    property: (id) => property(id)?.name ?? m.automations_gone(),
    option,
    person: personName,
    value,
  };
}

/** One thing a rule did or would do to a card, in words. */
export function effectText(effect: AutomationEffect, names: Names): string {
  switch (effect.type) {
    case 'set':
      return m.automation_effect_set({
        property: names.property(effect.propertyId),
        before: names.value(effect.propertyId, effect.before),
        after: names.value(effect.propertyId, effect.after),
      });
    case 'commented':
      return m.automation_effect_commented({ text: effect.text });
    case 'notified':
      return m.automation_effect_notified({ count: String(effect.userIds.length) });
  }
}
