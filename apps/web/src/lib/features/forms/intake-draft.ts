/**
 * What was typed into an intake form and not sent yet, kept for the tab alone and for an
 * hour from the last change: a page loaded again has it back. The storage is the tab's, and
 * a browser that opens a closed tab again gives it back with the tab, so on a device that
 * many use an older draft is somebody else's and is taken away. Consent is never kept: it
 * is given each time, to the words shown then.
 */
import { readStoredJson, writeStored } from '$lib/device-storage.ts';
import { isBlank, keptAnswers, type Answer, type AskedType } from '$lib/logic/intake-form.ts';
import type { PublicFormField } from '$lib/state/board-form-types.ts';

export interface IntakeDraft {
  readonly title: string;
  readonly note: string;
  readonly answers: Readonly<Record<string, Answer>>;
}

type Fields = readonly Pick<PublicFormField, 'propertyId' | 'type' | 'options'>[];

/** A draft in the storage: each answer with the type of question it was given to. */
interface Kept extends Omit<IntakeDraft, 'answers'> {
  readonly answers: Readonly<Record<string, { readonly type: AskedType; readonly answer: Answer }>>;
}

const AREA = 'session';
const KEPT_FOR = 60 * 60_000;
const keyOf = (token: string): string => `fvoci:intake-draft:${token}`;

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

/** `kept` as an answer to a question of `type`; nothing where it was given to one of another. */
function answerTo(type: AskedType, kept: unknown): Answer | undefined {
  if (!isRecord(kept) || kept.type !== type) return undefined;
  const { answer } = kept;
  if (type !== 'multiSelect') return typeof answer === 'string' ? answer : undefined;
  return Array.isArray(answer) && answer.every((one) => typeof one === 'string')
    ? answer
    : undefined;
}

/** Whether nothing is filled in: a form only looked at, or emptied again, has no draft. */
const isEmpty = (fields: Fields, { title, note, answers }: IntakeDraft): boolean =>
  title.trim() === '' &&
  note.trim() === '' &&
  fields.every(({ propertyId, type }) => isBlank(type, answers[propertyId]));

function keptOf(fields: Fields, { title, note, answers }: IntakeDraft): Kept {
  const typed = fields.flatMap(({ propertyId, type }) => {
    const answer = answers[propertyId];
    return answer === undefined ? [] : [[propertyId, { type, answer }] as const];
  });
  return { title, note, answers: Object.fromEntries(typed) };
}

/** Whether the storage has what is in `kept`, whenever it was put there. */
function hasKept(token: string, { title, note, answers }: Kept): boolean {
  const stored = readStoredJson(keyOf(token), AREA);
  return (
    isRecord(stored) &&
    stored.title === title &&
    stored.note === note &&
    JSON.stringify(stored.answers) === JSON.stringify(answers)
  );
}

/**
 * The draft kept of the form at `token`, less what `fields`, the questions it asks now, no
 * longer take; nothing where none is left, or it is too old.
 */
export function readDraft(token: string, fields: Fields): IntakeDraft | undefined {
  const kept = readStoredJson(keyOf(token), AREA);
  if (!isRecord(kept) || !isRecord(kept.answers)) return undefined;
  const { title, note, savedAt, answers } = kept;
  if (typeof title !== 'string' || typeof note !== 'string') return undefined;
  if (typeof savedAt !== 'number' || Date.now() - savedAt > KEPT_FOR) {
    forgetDraft(token);
    return undefined;
  }
  const still = fields.flatMap(({ propertyId, type }) => {
    const answer = answerTo(type, answers[propertyId]);
    return answer === undefined ? [] : [[propertyId, answer] as const];
  });
  const draft = { title, note, answers: keptAnswers(fields, Object.fromEntries(still)).answers };
  return isEmpty(fields, draft) ? undefined : draft;
}

/** Keeps `draft`; one already kept is as old as it was, however often the page is opened. */
export function keepDraft(token: string, fields: Fields, draft: IntakeDraft): void {
  if (isEmpty(fields, draft)) {
    forgetDraft(token);
    return;
  }
  const kept = keptOf(fields, draft);
  if (hasKept(token, kept)) return;
  writeStored(keyOf(token), JSON.stringify({ savedAt: Date.now(), ...kept }), AREA);
}

export function forgetDraft(token: string): void {
  writeStored(keyOf(token), null, AREA);
}

/** Forgets the draft that was sent, and not one kept of the form since, which was not. */
export function forgetSent(token: string, fields: Fields, sent: IntakeDraft): void {
  if (hasKept(token, keptOf(fields, sent))) forgetDraft(token);
}
