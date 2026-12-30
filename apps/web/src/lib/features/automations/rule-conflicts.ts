/**
 * What of a board's rules is worth a second look, read from the rules alone:
 * nothing is asked of the server, and nothing here stops a rule from being
 * saved. Each finding follows how the server runs rules (`board_automations/`):
 *
 *   - what a rule writes sets off no other rule. Of a rule that changes a
 *     property another one waits for (`chain`), or two that do so to each other
 *     (`cycle`), neither is set off by what the other wrote, and they do not
 *     loop: who built them that way may expect it, and is told. The second may
 *     run after the first all the same, where the change that set off the
 *     first is one it waits for too;
 *   - the actions of a rule run in order on the same card, so that one may undo
 *     what an earlier one did (`contradiction`). What the rule leaves is what
 *     the others are compared with, never what it wrote on the way;
 *   - the rules run in the order of the list on what one change left, so that
 *     of two it may set off, which leave the same property otherwise, the later
 *     one's value stays (`overlap`). A deadline is reached in the time zone of
 *     each rule: which of two zones is later is not the list's to say.
 *
 * A rule that is off or paused runs with no other, and neither does one whose
 * own trigger and conditions no card can meet: each is read for its own contradictions
 * alone. A property that holds several values gains an option or a person
 * beside the others: that takes no other's place.
 */
import type { PropertyTemplate } from '$lib/logic/wire.ts';
import type {
  Automation,
  AutomationAction,
  AutomationCondition,
  AutomationSettings,
  AutomationTrigger,
  AutomationValue,
} from '$lib/state/board-automation-types.ts';

/** What is read of a rule. */
export type ReadRule = Pick<
  Automation,
  'id' | 'name' | 'enabled' | 'paused' | 'trigger' | 'conditions' | 'actions' | 'timeZone'
>;

/** How a rule undoes what it did: sets and clears, sets otherwise, or adds a person and takes them away. */
export type Undoing = 'cleared' | 'twice' | 'taken';

export type RuleNotice =
  | { kind: 'contradiction'; ruleIds: [string]; propertyIds: [string]; how: Undoing }
  /** Where `ordered`, the second runs later, and what it writes stays. */
  | { kind: 'overlap'; ruleIds: [string, string]; propertyIds: string[]; ordered: boolean }
  /** What the first writes that the second waits for, then what the second writes. */
  | { kind: 'cycle'; ruleIds: [string, string]; propertyIds: string[] }
  | { kind: 'chain'; ruleIds: [string, string]; propertyIds: [string] };

/** An action that writes a property. */
type Writing = Extract<AutomationAction, { propertyId: string }>;

/** What the actions of a rule, run in order, leave a property with. */
interface Left {
  /** The value they put there, or each one they add beside the others. */
  puts: Set<string>;
  /** The people they take away, whoever is left. */
  takes: Set<string>;
  /** Nothing stays of what the property held before. */
  whole: boolean;
}

/** A rule with what it leaves each property it writes with. */
interface Reading {
  rule: ReadRule;
  left: ReadonlyMap<string, Left>;
}

/** The rules read against the board's properties. */
class Reader {
  readonly #types: ReadonlyMap<string, PropertyTemplate['type']>;

  constructor(properties: readonly PropertyTemplate[]) {
    this.#types = new Map(properties.map(({ id, type }) => [id, type]));
  }

  #holdsSeveral(propertyId: string): boolean {
    const type = this.#types.get(propertyId);
    return type === 'multiSelect' || type === 'multiPerson';
  }

  #holdsPeople(propertyId: string): boolean {
    const type = this.#types.get(propertyId);
    return type === 'person' || type === 'multiPerson';
  }

  /** Runs one action on `left`; says how it undoes what an earlier one did, where it does. */
  #run(action: Writing, left: Left, timeZone: string): Undoing | undefined {
    const { propertyId } = action;
    if (action.type === 'removeAssignee') {
      const { userId } = action;
      const added = left.puts.delete(userId);
      if (!left.whole) left.takes.add(userId);
      return added ? 'taken' : undefined;
    }
    const value = putBy(action, timeZone, this.#types.get(propertyId) === 'checkbox');
    const lost = [...left.puts].some((one) => one !== value);
    if (value !== undefined && this.#holdsSeveral(propertyId)) {
      left.puts.add(value);
      left.takes.delete(value);
      return undefined;
    }
    const emptied = left.whole && left.puts.size === 0;
    left.whole = true;
    left.takes.clear();
    left.puts.clear();
    if (value === undefined) return lost ? 'cleared' : undefined;
    left.puts.add(value);
    if (emptied) return 'cleared';
    return lost ? 'twice' : undefined;
  }

  /** What a rule leaves the properties it writes with, and those it undoes itself in. */
  read(rule: ReadRule): Reading & { undone: ReadonlyMap<string, Undoing> } {
    const left = new Map<string, Left>();
    const undone = new Map<string, Undoing>();
    for (const action of rule.actions) {
      // A property not chosen yet is none.
      if (!('propertyId' in action) || action.propertyId === '') continue;
      const { propertyId } = action;
      const held = left.get(propertyId) ?? { puts: new Set(), takes: new Set(), whole: false };
      left.set(propertyId, held);
      const how = this.#run(action, held, rule.timeZone);
      if (how) undone.set(propertyId, how);
    }
    return { rule, left, undone };
  }

  /** Whether no card can be as both rules ask of it; of one rule twice, as it asks. */
  neverBoth(some: ReadRule, others: ReadRule): boolean {
    const asked = askedAfter(others);
    return askedAfter(some).some((one) =>
      asked.some((other) => this.#excludes(one, other) || this.#excludes(other, one)),
    );
  }

  #excludes(one: AutomationCondition, other: AutomationCondition): boolean {
    if (one.type === 'isTopLevel') return other.type === 'isChild';
    if (!('propertyId' in one && 'propertyId' in other)) return false;
    const { propertyId } = one;
    if (!propertyId || propertyId !== other.propertyId) return false;
    const asked = askedOf(other);
    if (one.type === 'propertyEmpty') {
      if (asked === undefined) return other.type === 'propertyNotEmpty';
      // An empty checkbox is unchecked, which a rule may ask for by its value.
      return asked !== 'false' || this.#types.get(propertyId) !== 'checkbox';
    }
    const wanted = askedOf(one);
    if (wanted === undefined || asked === undefined) return false;
    return wanted !== asked && !this.#holdsSeveral(propertyId);
  }

  /** The property `trigger` waits for that a rule leaves changed as it asks. */
  awaited(trigger: AutomationTrigger, { left }: Reading): string | undefined {
    if (trigger.type === 'propertyChanged') {
      const { propertyId, to } = trigger;
      const held = left.get(propertyId);
      return held && (!to || held.puts.has(to)) ? propertyId : undefined;
    }
    if (trigger.type !== 'assigned' && trigger.type !== 'unassigned') return undefined;
    const met = [...left].find(([propertyId, { puts, takes, whole }]) => {
      if (!this.#holdsPeople(propertyId)) return false;
      if (trigger.propertyId && trigger.propertyId !== propertyId) return false;
      if (trigger.type === 'assigned') return puts.size > 0;
      // One person put in the place of another takes them away, as clearing does.
      return takes.size > 0 || whole;
    });
    return met?.[0];
  }

  /**
   * Whether one thing that happens to a card may set off both: what a trigger leaves open is any.
   * One write may change several properties, put one option or person in the place of another,
   * and add several to a property that holds several; each trigger is asked of all of it.
   */
  mayFireBoth({ trigger: one }: ReadRule, { trigger: other }: ReadRule): boolean {
    const by = this.#setOffBy(one);
    if (by === undefined || by !== this.#setOffBy(other)) return false;
    if (one.type === 'cardCreated' || other.type === 'cardCreated') {
      // A new card had no value to change and nobody to lose; it may have someone on it.
      return [one, other].every(({ type }) => type === 'cardCreated' || type === 'assigned');
    }
    return true;
  }

  /** What sets it off: a write of the card, or the event of its name; nothing where it waits for people and the property holds none. */
  #setOffBy(trigger: AutomationTrigger): string | undefined {
    if (trigger.type === 'dueReached' || trigger.type === 'commentAdded') return trigger.type;
    if (trigger.type === 'cardCreated' || trigger.type === 'propertyChanged') return 'write';
    const ids = trigger.propertyId ? [trigger.propertyId] : [...this.#types.keys()];
    return ids.some((id) => this.#holdsPeople(id)) ? 'write' : undefined;
  }
}

/**
 * The value an action puts, to tell two apart: the text or option itself, which a trigger
 * may wait for. None where it clears; but a cleared checkbox is an unchecked one.
 */
function putBy(
  action: Exclude<Writing, { type: 'removeAssignee' }>,
  timeZone: string,
  checkbox: boolean,
): string | undefined {
  switch (action.type) {
    case 'moveToColumn':
      return action.optionId;
    case 'addAssignee':
      return action.userId;
    case 'clearProperty':
      return checkbox ? 'false' : undefined;
    case 'setProperty':
      return writtenOf(action.value, timeZone);
  }
}

function writtenOf(value: AutomationValue, timeZone: string): string {
  switch (value.kind) {
    case 'text':
      return value.text;
    case 'option':
      return value.optionId;
    case 'now':
      return 'now';
    case 'today':
      // Today is a day of the rule's own time zone.
      return `today ${String(value.days ?? 0)} ${timeZone}`;
  }
}

/** The value a condition asks a property to hold, where it asks for one. */
function askedOf(condition: AutomationCondition): string | undefined {
  if (condition.type === 'propertyEquals') return condition.value;
  return condition.type === 'assigneeIncludes' ? condition.userId : undefined;
}

/** What a rule asks of the card as it is after what set the rule off: its conditions, and what its trigger says. */
function askedAfter({ trigger, conditions }: ReadRule): readonly AutomationCondition[] {
  const { type } = trigger;
  if (type === 'propertyChanged' && trigger.to) {
    const { propertyId, to: value } = trigger;
    return [...conditions, { type: 'propertyEquals', propertyId, value }];
  }
  if (type === 'assigned' && trigger.propertyId) {
    return [...conditions, { type: 'propertyNotEmpty', propertyId: trigger.propertyId }];
  }
  return conditions;
}

/** Whether one of the two takes away what the other put there. */
function undo(one: Left, other: Left): boolean {
  const loses = (some: Left, by: Left): boolean =>
    [...some.puts].some((value) => by.takes.has(value) || (by.whole && !by.puts.has(value)));
  return loses(one, other) || loses(other, one);
}

/** What two rules that run, `first` before `second`, are to each other. */
function betweenTwo(reader: Reader, first: Reading, second: Reading): RuleNotice[] {
  const [one, other] = [first.rule, second.rule];
  const found: RuleNotice[] = [];
  if (reader.mayFireBoth(one, other) && !reader.neverBoth(one, other)) {
    const propertyIds = [...second.left].flatMap(([propertyId, left]) => {
      const before = first.left.get(propertyId);
      return before && undo(before, left) ? [propertyId] : [];
    });
    const ordered = one.trigger.type !== 'dueReached' || one.timeZone === other.timeZone;
    if (propertyIds.length > 0) {
      found.push({ kind: 'overlap', ruleIds: [one.id, other.id], propertyIds, ordered });
    }
  }
  const there = reader.awaited(other.trigger, first);
  const back = reader.awaited(one.trigger, second);
  if (there !== undefined && back !== undefined) {
    const propertyIds = [...new Set([there, back])];
    found.push({ kind: 'cycle', ruleIds: [one.id, other.id], propertyIds });
  } else if (there !== undefined) {
    found.push({ kind: 'chain', ruleIds: [one.id, other.id], propertyIds: [there] });
  } else if (back !== undefined) {
    found.push({ kind: 'chain', ruleIds: [other.id, one.id], propertyIds: [back] });
  }
  return found;
}

/** The kinds in the order they are said: what a rule does to itself first. */
const ORDER: readonly RuleNotice['kind'][] = ['contradiction', 'overlap', 'cycle', 'chain'];

/** What is worth a look of `rules`, in the order they run, on a board of `properties`. */
export function ruleNotices(
  rules: readonly ReadRule[],
  properties: readonly PropertyTemplate[],
): RuleNotice[] {
  const reader = new Reader(properties);
  const readings = rules.map((rule) => reader.read(rule));
  const running = readings.filter(
    ({ rule }) => rule.enabled && !rule.paused && !reader.neverBoth(rule, rule),
  );
  const found = [
    ...readings.flatMap(({ rule, undone }) =>
      [...undone].map(([propertyId, how]): RuleNotice => ({
        kind: 'contradiction',
        ruleIds: [rule.id],
        propertyIds: [propertyId],
        how,
      })),
    ),
    ...running.flatMap((first, at) =>
      running.slice(at + 1).flatMap((second) => betweenTwo(reader, first, second)),
    ),
  ];
  return found.sort((one, other) => ORDER.indexOf(one.kind) - ORDER.indexOf(other.kind));
}

/** The identifier of a rule that is not saved yet: it will run after every other. */
export const NEW_RULE_ID = '';

/** What is worth a look of a rule as it is being written, among the board's others. */
export function draftNotices(
  draft: AutomationSettings,
  ruleId: string | undefined,
  rules: readonly ReadRule[],
  properties: readonly PropertyTemplate[],
): RuleNotice[] {
  // Saving a paused rule lets it run again.
  const edited: ReadRule = { ...draft, id: ruleId ?? NEW_RULE_ID, paused: null };
  const among =
    ruleId === undefined
      ? [...rules, edited]
      : rules.map((rule) => (rule.id === ruleId ? edited : rule));
  return ruleNotices(among, properties).filter(({ ruleIds }) =>
    ruleIds.some((id) => id === edited.id),
  );
}
