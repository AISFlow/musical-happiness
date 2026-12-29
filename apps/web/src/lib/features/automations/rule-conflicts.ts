/**
 * What of a board's rules is worth a second look, read from the rules alone:
 * nothing is asked of the server, and nothing here stops a rule from being
 * saved. Each finding follows how the server runs rules (`board_automations/`):
 *
 *   - what a rule writes sets off no other rule. A rule that changes a property
 *     another one waits for (`chain`), or two that do so to each other
 *     (`cycle`), never run one after the other, nor loop: who built them that
 *     way may expect it, and is told;
 *   - the actions of a rule run in order on the same card, so that one which
 *     writes the whole of a value takes the place of the one before
 *     (`contradiction`);
 *   - the rules run in the order of the list on what one change left, so that
 *     of two set off alike which write the same property, the later one's value
 *     stays (`overlap`), unless no card can meet the conditions of both.
 *
 * A rule that is off or paused runs with no other: it is read for its own
 * contradictions alone. A property that holds several values gains an option or
 * a person beside the others: that takes no other's place.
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
  'id' | 'name' | 'enabled' | 'paused' | 'trigger' | 'conditions' | 'actions'
>;

export type RuleNotice =
  | { kind: 'contradiction'; ruleIds: [string]; propertyIds: [string]; how: 'cleared' | 'twice' }
  /** The second runs later, and what it writes stays. */
  | { kind: 'overlap'; ruleIds: [string, string]; propertyIds: string[] }
  /** What the first writes that the second waits for, then what the second writes. */
  | { kind: 'cycle'; ruleIds: [string, string]; propertyIds: string[] }
  | { kind: 'chain'; ruleIds: [string, string]; propertyIds: [string] };

/** One action's write of a property. */
interface Write {
  propertyId: string;
  /** What it writes, to tell two apart; null where it clears, undefined where the card decides. */
  value: string | null | undefined;
  /** It writes the whole value, whatever was there. */
  whole: boolean;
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

  /** What an action writes; none where it writes no property, or none is chosen yet. */
  #writeOf(action: AutomationAction): Write | undefined {
    if (!('propertyId' in action) || action.propertyId === '') return undefined;
    const { propertyId } = action;
    const whole = !this.#holdsSeveral(propertyId);
    switch (action.type) {
      case 'moveToColumn':
        return { propertyId, value: action.optionId, whole };
      case 'setProperty':
        return { propertyId, value: writtenOf(action.value), whole };
      case 'clearProperty':
        // An empty checkbox is an unchecked one.
        return {
          propertyId,
          value: this.#types.get(propertyId) === 'checkbox' ? 'false' : null,
          whole: true,
        };
      case 'addAssignee':
        return { propertyId, value: action.userId, whole };
      case 'removeAssignee':
        return { propertyId, value: undefined, whole: false };
    }
  }

  writesOf(rule: Pick<AutomationSettings, 'actions'>): Write[] {
    return rule.actions.flatMap((action) => this.#writeOf(action) ?? []);
  }

  /** The properties two actions of the rule write, the later in the place of the earlier. */
  contradictionsOf(rule: ReadRule): RuleNotice[] {
    const held = new Map<string, Write>();
    const found = new Map<string, 'cleared' | 'twice'>();
    for (const write of this.writesOf(rule)) {
      const { propertyId, value, whole } = write;
      const before = held.get(propertyId);
      if (before && whole && before.value !== undefined && before.value !== value) {
        found.set(propertyId, before.value === null || value === null ? 'cleared' : 'twice');
      }
      held.set(propertyId, write);
    }
    return [...found].map(([propertyId, how]) => ({
      kind: 'contradiction',
      ruleIds: [rule.id],
      propertyIds: [propertyId],
      how,
    }));
  }

  /** Whether no card can be as both lists of conditions ask. */
  neverBoth(some: readonly AutomationCondition[], others: readonly AutomationCondition[]): boolean {
    return some.some((one) =>
      others.some((other) => this.#excludes(one, other) || this.#excludes(other, one)),
    );
  }

  #excludes(one: AutomationCondition, other: AutomationCondition): boolean {
    if (one.type === 'isTopLevel') return other.type === 'isChild';
    if (!('propertyId' in one && 'propertyId' in other) || one.propertyId !== other.propertyId) {
      return false;
    }
    if (one.type === 'propertyEmpty') {
      // An empty checkbox is unchecked, which a rule may ask for by its value.
      if (other.type === 'propertyEquals') return other.value !== 'false';
      return other.type === 'propertyNotEmpty';
    }
    if (one.type !== 'propertyEquals' || other.type !== 'propertyEquals') return false;
    return one.value !== other.value && !this.#holdsSeveral(one.propertyId);
  }
}

/** What a value is, to tell two apart; the text or option itself, which a trigger may wait for. */
function writtenOf(value: AutomationValue): string {
  switch (value.kind) {
    case 'text':
      return value.text;
    case 'option':
      return value.optionId;
    case 'now':
      return 'now';
    case 'today':
      return `today ${String(value.days ?? 0)}`;
  }
}

/** The same for two triggers that the same thing sets off: what is left out is what it means. */
function signatureOf(trigger: AutomationTrigger): string {
  switch (trigger.type) {
    case 'cardCreated':
      return `${trigger.type} ${trigger.from ?? 'anywhere'}`;
    case 'propertyChanged':
      return JSON.stringify([trigger.type, trigger.propertyId, trigger.to ?? null]);
    case 'assigned':
    case 'unassigned':
      return `${trigger.type} ${trigger.propertyId ?? ''}`;
    case 'dueReached':
    case 'commentAdded':
      return trigger.type;
  }
}

/** The property a trigger waits for that one of `writes` could have changed as it asks. */
function awaited(trigger: AutomationTrigger, writes: readonly Write[]): string | undefined {
  if (trigger.type !== 'propertyChanged') return undefined;
  const { propertyId, to } = trigger;
  return writes.find(
    (write) =>
      write.propertyId === propertyId && (!to || write.value === undefined || write.value === to),
  )?.propertyId;
}

/** What two rules that run, `first` before `second`, are to each other. */
function betweenTwo(reader: Reader, first: ReadRule, second: ReadRule): RuleNotice[] {
  const [writes, later] = [reader.writesOf(first), reader.writesOf(second)];
  const found: RuleNotice[] = [];
  const alike = signatureOf(first.trigger) === signatureOf(second.trigger);
  if (alike && !reader.neverBoth(first.conditions, second.conditions)) {
    const shared = later.filter((write) =>
      writes.some((one) => one.propertyId === write.propertyId && (one.whole || write.whole)),
    );
    const propertyIds = [...new Set(shared.map((write) => write.propertyId))];
    if (propertyIds.length > 0) {
      found.push({ kind: 'overlap', ruleIds: [first.id, second.id], propertyIds });
    }
  }
  const there = awaited(second.trigger, writes);
  const back = awaited(first.trigger, later);
  if (there !== undefined && back !== undefined) {
    const propertyIds = [...new Set([there, back])];
    found.push({ kind: 'cycle', ruleIds: [first.id, second.id], propertyIds });
  } else if (there !== undefined) {
    found.push({ kind: 'chain', ruleIds: [first.id, second.id], propertyIds: [there] });
  } else if (back !== undefined) {
    found.push({ kind: 'chain', ruleIds: [second.id, first.id], propertyIds: [back] });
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
  const running = rules.filter((rule) => rule.enabled && !rule.paused);
  const found = [
    ...rules.flatMap((rule) => reader.contradictionsOf(rule)),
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
