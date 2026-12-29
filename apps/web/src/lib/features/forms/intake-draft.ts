/**
 * What was typed into an intake form and not sent yet, kept for the tab alone: a page
 * loaded again has it back, and a browser closed keeps nothing of whoever filled it in,
 * as the device may be one that many use. Consent is never kept: it is given each time,
 * to the words shown then.
 */
import { readStoredJson, writeStored } from '$lib/device-storage.ts';
import { isBlank, keptAnswers, type Answer } from '$lib/logic/intake-form.ts';
import type { PublicFormField } from '$lib/state/board-form-types.ts';

export interface IntakeDraft {
  readonly title: string;
  readonly note: string;
  readonly answers: Readonly<Record<string, Answer>>;
}

/** The storage of the tab, which ends with it. */
const AREA = 'session';
const keyOf = (token: string): string => `fvoci:intake-draft:${token}`;

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

/** `value` as an answer to `field`; nothing where it is none of its kind. */
function answerTo(field: PublicFormField, value: unknown): Answer | undefined {
  if (field.type !== 'multiSelect') return typeof value === 'string' ? value : undefined;
  return Array.isArray(value) && value.every((one) => typeof one === 'string') ? value : undefined;
}

/** Whether nothing was typed: a form only looked at has no draft. */
const isEmpty = ({ title, note, answers }: IntakeDraft): boolean =>
  title === '' && note === '' && Object.values(answers).every((answer) => isBlank('text', answer));

/**
 * The draft kept of the form at `token`, less what `fields`, the questions it asks now, no
 * longer take; nothing where none is left.
 */
export function readDraft(
  token: string,
  fields: readonly PublicFormField[],
): IntakeDraft | undefined {
  const kept = readStoredJson(keyOf(token), AREA);
  if (!isRecord(kept) || !isRecord(kept.answers)) return undefined;
  const { title, note, answers } = kept;
  if (typeof title !== 'string' || typeof note !== 'string') return undefined;
  const still = fields.flatMap((field) => {
    const answer = answerTo(field, answers[field.propertyId]);
    return answer === undefined ? [] : [[field.propertyId, answer] as const];
  });
  const draft = { title, note, answers: keptAnswers(fields, Object.fromEntries(still)).answers };
  return isEmpty(draft) ? undefined : draft;
}

export function keepDraft(token: string, { title, note, answers }: IntakeDraft): void {
  const draft = { title, note, answers };
  writeStored(keyOf(token), isEmpty(draft) ? null : JSON.stringify(draft), AREA);
}

export function forgetDraft(token: string): void {
  writeStored(keyOf(token), null, AREA);
}
