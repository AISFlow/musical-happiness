/**
 * What is left of the rules an intake form's questions are shown by, once an
 * option or a property they name went from the board. The server settles them
 * alike (`FormField::as_the_board_is`), for whoever fills the form in and for
 * what it stores: both run the `changes` of `contracts/form-condition-vectors.json`,
 * so that saving a form shows no question that nobody was asked before, and
 * hides none that somebody was.
 */
import {
  keepingRules,
  operatorsOf,
  rulesOf,
  takesValue,
  type Condition,
} from '$lib/logic/intake-form.ts';
import type { PropertyTemplate } from '$lib/logic/wire.ts';
import type { FormField } from '$lib/state/board-form-types.ts';

/** The board's properties, by their identifiers. */
export type Properties = ReadonlyMap<string, PropertyTemplate>;

/** How a question is asked, as far as a rule on it goes: always, or hidden at times by rules of its own. */
type Asked = 'always' | 'atTimes';

/**
 * What a rule says now: what it said (`live`); that the answer is not an option
 * that went, which holds of a question always shown (`always`), and of one
 * hidden at times says that it is shown (`whileShown`); or something no answer
 * can be any more (`never`).
 */
type Standing = 'live' | 'always' | 'whileShown' | 'never';

/** Whether `value` is an option of a select or a multi-select, or a state of a checkbox. */
export function isValueOf(property: PropertyTemplate, value: string): boolean {
  if (property.type === 'checkbox') return value === 'true' || value === 'false';
  return (
    (property.type === 'select' || property.type === 'multiSelect') &&
    property.options.some((option) => option.id === value)
  );
}

function standingOf(
  rule: Condition,
  asked: Asked | undefined,
  property: PropertyTemplate | undefined,
): Standing {
  const { operator = 'equals', equalsOptionId } = rule;
  if (!asked || !property || !operatorsOf(property.type).includes(operator)) return 'never';
  const namesAValue = takesValue(operator)
    ? isValueOf(property, equalsOptionId)
    : equalsOptionId === '';
  if (namesAValue) return 'live';
  if (operator !== 'notEquals' || equalsOptionId === '') return 'never';
  return asked === 'always' ? 'always' : 'whileShown';
}

/**
 * `field` with only the rules that still say something, `standing` telling what
 * each says; `undefined` where no answer can show it any more.
 */
function withRulesLeft(
  field: FormField,
  standing: (rule: Condition) => Standing,
): FormField | undefined {
  const said = rulesOf(field).map(standing);
  if (said.length === 0) return field;
  const stays = (rule: Condition) => ['live', 'whileShown'].includes(standing(rule));
  if (field.conditionMode === 'any') {
    if (said.includes('always')) return keepingRules(field, () => false);
    return rulesOf(field).some(stays) ? keepingRules(field, stays) : undefined;
  }
  return said.includes('never') ? undefined : keepingRules(field, stays);
}

/**
 * Each of `fields` with what is `left` of it as the board's `properties` are
 * now: nothing where no answer can show it any more, which leaves nothing of
 * those that wait on it alone either.
 */
export function settledFields(
  fields: readonly FormField[],
  properties: Properties,
): { field: FormField; left: FormField | undefined }[] {
  const asked = new Map<string, Asked>();
  return fields.map((field) => {
    const left = withRulesLeft(field, (rule) =>
      standingOf(rule, asked.get(rule.propertyId), properties.get(rule.propertyId)),
    );
    if (left) asked.set(field.propertyId, rulesOf(left).length > 0 ? 'atTimes' : 'always');
    return { field, left };
  });
}
