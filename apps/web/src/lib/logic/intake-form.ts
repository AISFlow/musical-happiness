/**
 * What an intake form shows and sends, by the answers given so far: for the form
 * a visitor fills in and the form a board's admin edits. The server checks all of
 * it again (`PublicBoardForm::answers`); this is so that the visitor sees at once
 * which questions are there and which still need an answer.
 */
import { FORMS } from '$lib/api/contract-bounds.ts';

import type { PropertyType } from './wire.ts';

/** The types of property a form asks for. */
export const ASKED_TYPES = [
  'text',
  'number',
  'select',
  'multiSelect',
  'date',
  'checkbox',
  'url',
  'email',
  'phone',
] as const satisfies readonly PropertyType[];

export type AskedType = (typeof ASKED_TYPES)[number];

/** The most questions a form asks. */
export const FORM_FIELDS_MAX = FORMS.fieldsMax;

/** Whether a form may ask for a property of this type. */
export function isAskedType(type: PropertyType): type is AskedType {
  return (ASKED_TYPES as readonly PropertyType[]).includes(type);
}

/** What a rule asks of an earlier answer. */
export type ConditionOperator = 'equals' | 'notEquals' | 'includes' | 'isEmpty' | 'isNotEmpty';

/** How the rules of a question are taken together: all of them, or any. */
export type ConditionMode = 'all' | 'any';

/** The most rules a question waits on. */
export const CONDITIONS_MAX = FORMS.conditionsMax;

/**
 * What may be asked of the answer to a question of `type`
 * (`ConditionOperator::is_asked_of`), the one a new rule starts from first. A
 * checkbox is always one of its two states: it is never empty.
 */
export function operatorsOf(type: PropertyType): readonly ConditionOperator[] {
  if (type === 'select') return ['equals', 'notEquals', 'isNotEmpty', 'isEmpty'];
  if (type === 'checkbox') return ['equals', 'notEquals'];
  if (type === 'multiSelect') return ['includes', 'isNotEmpty', 'isEmpty'];
  return isAskedType(type) ? ['isNotEmpty', 'isEmpty'] : [];
}

/** Whether a rule compares the answer with a value. */
export function takesValue(operator: ConditionOperator): boolean {
  return operator !== 'isEmpty' && operator !== 'isNotEmpty';
}

/**
 * What a question waits for of an earlier one: that its answer is, is not or
 * includes `equalsOptionId` (an option, or `true` or `false` of a checkbox), or
 * that there is one or none (`equalsOptionId` is empty). No operator is `equals`.
 */
export interface Condition {
  readonly propertyId: string;
  readonly equalsOptionId: string;
  readonly operator?: ConditionOperator | undefined;
}

/** A question as far as whether it is shown goes. */
export interface ConditionalField {
  readonly propertyId: string;
  readonly type: PropertyType;
  /** The rule of a question with one. */
  readonly showWhen?: Condition | undefined;
  /** The rules of a question with several, besides `showWhen`. */
  readonly conditions?: readonly Condition[] | undefined;
  /** How they are taken together; all of them where it is left out. */
  readonly conditionMode?: ConditionMode | undefined;
}

/** What of a question says when it is shown. */
export type Shown = Pick<ConditionalField, 'showWhen' | 'conditions' | 'conditionMode'>;

/** The rules a question is shown by, `showWhen` first; none for one always shown. */
export function rulesOf(field: Shown): Condition[] {
  return [...(field.showWhen ? [field.showWhen] : []), ...(field.conditions ?? [])];
}

/**
 * What a question shown by `rules` says: one rule alone as `showWhen`, as it was
 * before there were several, and no way to take them together where there are not.
 */
export function shownBy(rules: readonly Condition[], mode: ConditionMode | undefined) {
  const several = rules.length > 1;
  return {
    showWhen: several ? undefined : rules[0],
    conditions: several ? [...rules] : undefined,
    conditionMode: several && mode === 'any' ? mode : undefined,
  } satisfies Shown;
}

/** What `shownBy` makes a question say. */
export type ShownBy = ReturnType<typeof shownBy>;

/**
 * `field` with only the rules that `keeps` keeps: itself where it keeps every one,
 * and shown always where it keeps none.
 */
export function keepingRules<F extends Shown>(field: F, keeps: (rule: Condition) => boolean): F {
  const rules = rulesOf(field);
  const kept = rules.filter(keeps);
  return kept.length === rules.length ? field : { ...field, ...shownBy(kept, field.conditionMode) };
}

/** An answer as the form holds it: the text of a field, the options chosen, a checkbox's `true`. */
export type Answer = string | readonly string[];
export type Answers = Readonly<Record<string, Answer | undefined>>;

/** Whether `answer`, of a question of `type`, is the value `wanted`. A checkbox not answered is not checked. */
function isValue(type: PropertyType, answer: Answer | undefined, wanted: string): boolean {
  const text = typeof answer === 'string' ? answer : '';
  if (type === 'checkbox' && wanted === 'false') return text !== 'true';
  return text === wanted;
}

/** Whether `answer`, of a question of `type`, is what `condition` waits for (`FieldCondition::holds`). */
export function answerHolds(
  type: PropertyType,
  answer: Answer | undefined,
  { operator = 'equals', equalsOptionId }: Condition,
): boolean {
  switch (operator) {
    case 'equals':
      return isValue(type, answer, equalsOptionId);
    case 'notEquals':
      return !isValue(type, answer, equalsOptionId);
    case 'includes':
      return Array.isArray(answer) && answer.includes(equalsOptionId);
    case 'isEmpty':
      return isBlank(type, answer);
    case 'isNotEmpty':
      return !isBlank(type, answer);
  }
}

/**
 * The questions shown, by property: each one without a rule, and each one whose
 * rules hold, all of them or any as it says. A rule on a question that is not
 * asked before, or is hidden itself, does not hold, whatever it asks: what a
 * hidden question holds is not sent.
 */
export function shownFields(fields: readonly ConditionalField[], answers: Answers): Set<string> {
  const shown = new Map<string, PropertyType>();
  for (const field of fields) {
    const holds = (rule: Condition): boolean => {
      const type = shown.get(rule.propertyId);
      return type !== undefined && answerHolds(type, answers[rule.propertyId], rule);
    };
    const rules = rulesOf(field);
    const visible =
      rules.length === 0 ||
      (field.conditionMode === 'any' ? rules.some(holds) : rules.every(holds));
    if (visible) shown.set(field.propertyId, field.type);
  }
  return new Set(shown.keys());
}

/**
 * Nothing but white space as Unicode has it, which is what the server passes over
 * (`str::trim`): U+0085 is, and U+FEFF is not, where a trim here has both the other way.
 */
const WHITE_SPACE = /^\p{White_Space}*$/u;

/** Whether an answer says nothing: no text but spaces, no option, a checkbox not checked. */
export function isBlank(type: PropertyType, answer: Answer | undefined): boolean {
  if (answer === undefined) return true;
  if (typeof answer !== 'string') return answer.length === 0;
  return WHITE_SPACE.test(answer) || (type === 'checkbox' && answer === 'false');
}

/** The value a card keeps of an answer: a date as `{ from }`, a number or a text trimmed. */
export function answerValue(type: PropertyType, answer: Answer): unknown {
  if (typeof answer !== 'string') return [...new Set(answer)];
  const text = type === 'text' ? answer : answer.trim();
  return type === 'date' ? { from: text } : text;
}

/**
 * The values a form sends: the answers to the questions shown that say
 * something, as a card keeps them. What was typed in a question that is hidden
 * now is kept by the form and not sent.
 */
export function submittedValues(
  fields: readonly ConditionalField[],
  answers: Answers,
): Record<string, unknown> {
  const shown = shownFields(fields, answers);
  const values: Record<string, unknown> = {};
  for (const field of fields) {
    const answer = answers[field.propertyId];
    if (!shown.has(field.propertyId) || answer === undefined || isBlank(field.type, answer)) {
      continue;
    }
    values[field.propertyId] = answerValue(field.type, answer);
  }
  return values;
}

/**
 * The questions that a question at `index` may wait for: the earlier ones of
 * whose answer anything may be asked (`operatorsOf`).
 */
export function conditionCandidates<F extends ConditionalField>(
  fields: readonly F[],
  index: number,
): F[] {
  return fields.slice(0, index).filter((field) => operatorsOf(field.type).length > 0);
}

/**
 * The questions moved so that the one at `from` is at `to`, and every rule that
 * would now wait for a later question taken away: a question is shown only by
 * earlier ones. A rule on a question the form does not ask stays: it went
 * otherwise, and taking it away here would show the question to everyone.
 */
export function movedField<F extends ConditionalField>(
  questions: readonly F[],
  from: number,
  to: number,
): F[] {
  const moved = [...questions];
  const [field] = moved.splice(from, 1);
  if (!field) return moved;
  moved.splice(to, 0, field);
  return moved.map((each, index) => {
    const later = new Set(moved.slice(index).map((one) => one.propertyId));
    return keepingRules(each, (rule) => !later.has(rule.propertyId));
  });
}

/**
 * The member a JSON Pointer of the server's refusal names under `/<member>/`,
 * unescaped: `/values/a~1b` names the answer under the property `a/b`.
 */
export function pointerMember(pointer: string, member: string): string | undefined {
  const prefix = `/${member}/`;
  if (!pointer.startsWith(prefix)) return undefined;
  const [name = ''] = pointer.slice(prefix.length).split('/');
  return name.replaceAll('~1', '/').replaceAll('~0', '~');
}

/** A question as far as the choices it offers go. */
export interface ChoiceField {
  readonly propertyId: string;
  readonly type: PropertyType;
  readonly options: readonly { readonly id: string }[];
}

/**
 * The answers kept once the form was read again: each choice of a select or a
 * multi-select that its question no longer offers is dropped, and everything
 * else stays as it was typed (an answer to a question the form no longer asks
 * too: it is not sent while no question asks it). With the questions whose
 * choices were dropped, in the form's order.
 */
export function keptAnswers(
  fields: readonly ChoiceField[],
  answers: Answers,
): { answers: Record<string, Answer>; dropped: string[] } {
  const kept: Record<string, Answer> = {};
  for (const [id, answer] of Object.entries(answers)) {
    if (answer !== undefined) kept[id] = answer;
  }
  const dropped: string[] = [];
  for (const field of fields) {
    const answer = kept[field.propertyId];
    if (answer === undefined || (field.type !== 'select' && field.type !== 'multiSelect')) {
      continue;
    }
    const offered = new Set(field.options.map((option) => option.id));
    const still =
      typeof answer === 'string'
        ? answer === '' || offered.has(answer)
          ? answer
          : ''
        : answer.filter((choice) => offered.has(choice));
    if (still === answer || (typeof still !== 'string' && still.length === answer.length)) {
      continue;
    }
    kept[field.propertyId] = still;
    dropped.push(field.propertyId);
  }
  return { answers: kept, dropped };
}
