/**
 * How far an intake form is filled in: how many of the answers it cannot be sent without
 * are given, and which are not. The bar over the form and what a press of its button says
 * are both read from here, so that neither says what the other does not.
 */
import { isBlank, shownFields, type Answers } from '$lib/logic/intake-form.ts';
import type { PublicForm } from '$lib/state/board-form-types.ts';

/** What was filled in so far. */
export interface Filled {
  readonly title: string;
  readonly answers: Answers;
  /** Whether the consent the form shows now was given. */
  readonly consented: boolean;
}

export interface IntakeProgress {
  readonly answeredRequired: number;
  readonly totalRequired: number;
  /** 0 to 100; 100 only once nothing is missing. */
  readonly percent: number;
  /** What is missing, in the form's order, each by its pointer in what is sent. */
  readonly missing: readonly string[];
  readonly firstMissingId: string | undefined;
}

export const TITLE_POINTER = '/title';
export const CONSENT_POINTER = '/consentAccepted';

/** The JSON Pointer of the answer to a question in what is sent. */
export const pointerOf = (propertyId: string): string =>
  `/values/${propertyId.replaceAll('~', '~0').replaceAll('/', '~1')}`;

/**
 * The card's title and the consent, where the form asks for it, are answers like the
 * others; a question that the answers so far hide is not asked, and counts for nothing.
 */
export function intakeProgress(
  form: Pick<PublicForm, 'fields' | 'consentRequired'>,
  { title, answers, consented }: Filled,
): IntakeProgress {
  const shown = shownFields(form.fields, answers);
  const required = [
    { id: TITLE_POINTER, answered: title.trim() !== '' },
    ...form.fields
      .filter((field) => field.required && shown.has(field.propertyId))
      .map(({ propertyId, type }) => ({
        id: pointerOf(propertyId),
        answered: !isBlank(type, answers[propertyId]),
      })),
    ...(form.consentRequired ? [{ id: CONSENT_POINTER, answered: consented }] : []),
  ];
  const missing = required.filter(({ answered }) => !answered).map(({ id }) => id);
  const answeredRequired = required.length - missing.length;
  return {
    answeredRequired,
    totalRequired: required.length,
    percent: Math.floor((answeredRequired / required.length) * 100),
    missing,
    firstMissingId: missing[0],
  };
}
