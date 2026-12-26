/**
 * The date a board keeps of its cards' completion, where it keeps one. The
 * server stamps no such moment on a card, so it is a date property of the
 * board's own, known by its name ("Completed", "완료일"): the insights count
 * the recent completions by it, and the template of a rule that dates done
 * cards writes it. A name that says when something ought to be done ("Target
 * completion", "완료 예정일") is a plan, and the board's due date is never it.
 */
import type { PropertyTemplate } from './wire.ts';

const COMPLETION = /\b(?:done|completed?|completion|finished|closed|resolved|shipped)\b|완료|종료/i;
const NOT_YET =
  /\b(?:not|target|plan|planned|expected|estimated|due|by|before)\b|미완료|미종료|예정|목표|계획|기한|마감/i;

/** Whether a property's name says that a card is completed, or when it was. */
export const namesCompletion = (name: string): boolean =>
  COMPLETION.test(name) && !NOT_YET.test(name);

/** The date property that says when a card was completed, if the board has one. */
export function completionDateOf(
  properties: readonly PropertyTemplate[],
  dueDatePropertyId: string | null | undefined,
): PropertyTemplate | undefined {
  return properties.find(
    ({ id, name, type }) => type === 'date' && id !== dueDatePropertyId && namesCompletion(name),
  );
}
