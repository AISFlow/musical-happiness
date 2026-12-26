/**
 * The date a board keeps of its cards' completion, where it keeps one. The
 * server stamps no such moment on a card, so it is a date property of the
 * board's own, known by its name ("Completed", "완료일"): the insights count
 * the recent completions by it, and the template of a rule that dates done
 * cards writes it. A name that says when something ought to be done ("Target
 * completion", "Completion deadline", "완료 예정일") is a plan, and so is one
 * that says when it starts or ends ("End date", "종료일"). The board's due date
 * is never it, whatever its name: neither the one the board names nor the one
 * it falls back to.
 */
import type { PropertyTemplate } from './wire.ts';

const COMPLETION = /\b(?:done|completed?|completion|finished|closed|resolved|shipped)\b|완료/i;
const PLANNED =
  /\b(?:not|target|plan|planned|scheduled|expected|estimated?|projected|anticipated|eta|deadline|due|by|before|start|begin|end)\b|미완료|예정|예상|추정|희망|목표|계획|기한|마감|시작|종료/i;

/** Whether a property's name says that a card is completed, or when it was. */
export const namesCompletion = (name: string): boolean =>
  COMPLETION.test(name) && !PLANNED.test(name);

/**
 * The property the cards of a board are due by, as the server resolves it
 * (`due_date_property_of`): the date property the board names (`named`), else
 * its first one.
 */
export function dueDateOf(
  properties: readonly PropertyTemplate[],
  named: string | null | undefined,
): PropertyTemplate | undefined {
  const dates = properties.filter(({ id, type }) => type === 'date' && id !== '');
  return dates.find(({ id }) => id === named) ?? dates[0];
}

/** The date property that says when a card was completed, if the board has one. */
export function completionDateOf(
  properties: readonly PropertyTemplate[],
  dueDatePropertyId: string | null | undefined,
): PropertyTemplate | undefined {
  const due = dueDateOf(properties, dueDatePropertyId);
  return properties.find(
    ({ id, name, type }) => type === 'date' && id !== due?.id && namesCompletion(name),
  );
}
