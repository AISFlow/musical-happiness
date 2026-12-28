/**
 * What the quick actions on a card of the reader's work write: done and open again, due on
 * another day or on none, and theirs or not. Each is a patch of one property of the card, by
 * the rules of its own board; none where the board has no such property.
 */
import type { CalendarDate, DateValue } from './dates.ts';
import { doneValue } from './done-rule.ts';
import { idsIn, type WorkItem } from './my-work.ts';
import { notDoneValue } from './recurrence.ts';
import { dueOn, rescheduleDay, type ReschedulePreset } from './today-reschedule.ts';
import { cardProperty, formatDateValue, parseDateValue, type PropertyValue } from './wire.ts';

export interface WorkPatch {
  updatedProperties?: Record<string, PropertyValue>;
  deletedProperties?: string[];
}

/** `inAWeek` is next week wherever the reader's week begins; next Monday can be tomorrow. */
export const DUE_PRESETS = ['today', 'tomorrow', 'inAWeek'] as const satisfies ReschedulePreset[];

const valueSet = (propertyId: string, value: PropertyValue | undefined): WorkPatch =>
  value === undefined
    ? { deletedProperties: [propertyId] }
    : { updatedProperties: { [propertyId]: value } };

/**
 * Done, or open again: then in the status it had `before` it was done, where that is known,
 * else the first of its board's that is not done.
 */
export function donePatch(
  { card, on, done }: WorkItem,
  before?: PropertyValue,
): WorkPatch | undefined {
  const { rule, doneBy } = on;
  if (!rule || !doneBy) return undefined;
  const current = cardProperty(card, doneBy.id);
  if (done) return valueSet(doneBy.id, notDoneValue(doneBy, rule, current, before));
  return valueSet(doneBy.id, doneValue(rule, doneBy, current));
}

/**
 * `moved`, as long as it `had` been where both its ends came to one moment: a range from an
 * hour the clocks repeat to its second time has the same hour twice on any other day.
 */
function lasting(moved: DateValue, had: DateValue): DateValue {
  const [from, to, start, end] = [moved.from, moved.to, had.from, had.to].map(
    (point) => point?.instant,
  );
  if (from === undefined || to === undefined || start === undefined || end === undefined) {
    return moved;
  }
  return to > from ? moved : { from: { instant: from }, to: { instant: from + end - start } };
}

/** Due on `day`, a range keeping its length and a moment its time; without one, on none. */
export function dueDayPatch(
  { card, on }: WorkItem,
  day: CalendarDate | undefined,
  timeZone: string,
): WorkPatch | undefined {
  const { due } = on;
  if (!due) return undefined;
  if (!day) return valueSet(due.id, undefined);
  const had = parseDateValue(cardProperty(card, due.id));
  const from = had.from ? had : { from: { date: day } };
  const moved = lasting(dueOn(from, day, timeZone, due.deadlineTzMode), from);
  return valueSet(due.id, formatDateValue(moved));
}

/** Due on the day of a preset (`dueDayPatch`); or never. */
export function duePatch(
  item: WorkItem,
  preset: (typeof DUE_PRESETS)[number] | undefined,
  today: CalendarDate,
  timeZone: string,
): WorkPatch | undefined {
  return dueDayPatch(item, preset && rescheduleDay(preset, today), timeZone);
}

/**
 * What the button for whose a card is does, by the board's first property of people: `take`
 * where it holds one person, and somebody else is that one.
 */
export type WorkClaim = 'claim' | 'take' | 'unassign';

export function claimOf(item: WorkItem, me: string): WorkClaim | undefined {
  const property = item.on.people[0];
  if (!property) return undefined;
  const held = idsIn(item.card, property);
  if (held.includes(me)) return 'unassign';
  return property.type === 'person' && held.length > 0 ? 'take' : 'claim';
}

/** The reader's no more, by any of its properties of people; everybody else stays on it. */
export function leavePatch({ card, on }: WorkItem, me: string): WorkPatch {
  const updatedProperties: Record<string, PropertyValue> = {};
  const deletedProperties: string[] = [];
  for (const property of on.people) {
    const held = idsIn(card, property);
    const others = held.filter((id) => id !== me);
    if (others.length === held.length) continue;
    if (others.length > 0) updatedProperties[property.id] = others;
    else deletedProperties.push(property.id);
  }
  return { updatedProperties, deletedProperties };
}

export function claimPatch(item: WorkItem, me: string): WorkPatch | undefined {
  const property = item.on.people[0];
  const claim = claimOf(item, me);
  if (!property || !claim) return undefined;
  const others = idsIn(item.card, property).filter((id) => id !== me);
  if (claim === 'unassign') {
    return valueSet(property.id, others.length > 0 ? others : undefined);
  }
  return valueSet(property.id, property.type === 'person' ? me : [...others, me]);
}
