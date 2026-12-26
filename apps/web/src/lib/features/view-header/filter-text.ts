/**
 * A condition of a filter, or a group of them, in a few words: "Status: To do
 * or Done", "Name contains draft". For the chips that say what a view is
 * narrowed by (FilterChips.svelte).
 *
 * A condition still without a value to compare with lets every card through
 * (logic/filter.ts): it says nothing, and has no words.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { filterConditionDisplayString } from '$lib/logic/filter-conditions.ts';
import { DONE_FILTER_ID } from '$lib/logic/filter-done.ts';
import { isFilterPeriod } from '$lib/logic/filter-period.ts';
import { displayCalendarDate } from '$lib/logic/format.ts';
import type { Regional } from '$lib/logic/regional.ts';
import {
  DYNAMIC_FILTER_ME,
  DYNAMIC_FILTER_TODAY,
  isFilterGroup,
  parseFilterDate,
  type FilterClause,
  type FilterCondition,
  type FilterGroup,
  type PropertyTemplate,
} from '$lib/logic/wire.ts';

import { filterValueTypeOf, takesValue } from './filter-edit.ts';
import { conditionNamesOf, PERIOD_NAMES, propertyName } from './texts.ts';

export interface FilterReader {
  templates: readonly PropertyTemplate[];
  locale: string;
  timeZone: Regional['timeZone'];
  /** The name a person is shown by. */
  personName: (userId: string) => string;
  /** The current moment, which decides whether a day shows its year; the clock's when not given. */
  now?: number;
}

/** The conditions that say no more than "it is this": the value alone is read as that. */
const PLAIN: readonly FilterCondition[] = ['includes', 'is', 'isWithin'];

function dayText(value: string, { locale, timeZone, now }: FilterReader): string | undefined {
  if (value === DYNAMIC_FILTER_TODAY) return m.filter_today_dynamic();
  const day = parseFilterDate(value, timeZone, now);
  return (
    day && displayCalendarDate(day, { locale, timeZone, ...(now === undefined ? {} : { now }) })
  );
}

/** What a condition compares with, in words; undefined where there is nothing yet. */
function valueText(clause: FilterClause, reader: FilterReader): string | undefined {
  const [first] = clause.values;
  if (!first) return undefined;
  const any = new Intl.ListFormat(reader.locale, { type: 'disjunction' });
  switch (filterValueTypeOf(clause.propertyId, reader.templates)) {
    case 'options': {
      const options = reader.templates.find(({ id }) => id === clause.propertyId)?.options ?? [];
      // An option deleted since matches no card, and has no name left to say.
      const label = (id: string): string =>
        options.find((option) => option.id === id)?.label ?? m.view_filter_deleted_option();
      return any.format(clause.values.map(label));
    }
    case 'person':
      return any.format(
        clause.values.map((id) =>
          id === DYNAMIC_FILTER_ME ? m.filter_me() : reader.personName(id),
        ),
      );
    case 'date':
      if (clause.condition !== 'isWithin') return dayText(first, reader);
      return isFilterPeriod(first) ? PERIOD_NAMES[first]() : undefined;
    default:
      return first;
  }
}

function clauseText(clause: FilterClause, reader: FilterReader): string | undefined {
  const { propertyId, condition } = clause;
  if (propertyId === DONE_FILTER_ID) {
    return condition === 'isNotSet' ? m.viewheader_quick_incomplete() : m.view_filter_done();
  }
  const property = propertyName(propertyId, reader.templates);
  const valueType = filterValueTypeOf(propertyId, reader.templates);
  // Deleted since, or of a kind the header asks nothing of: no words for it, and it may hide every card.
  if (valueType === 'none') return property;
  const conditionText = filterConditionDisplayString(
    condition,
    conditionNamesOf(propertyId),
    valueType,
  );
  if (!takesValue(condition)) return m.view_filter_state({ property, condition: conditionText });
  const value = valueText(clause, reader);
  if (value === undefined) return undefined;
  if (PLAIN.includes(condition)) return m.view_filter_value({ property, value });
  return m.view_filter_comparison({ property, condition: conditionText, value });
}

/** `part` in words; undefined where it narrows nothing. */
export function filterText(
  part: FilterClause | FilterGroup,
  reader: FilterReader,
): string | undefined {
  if (!isFilterGroup(part)) return clauseText(part, reader);
  const texts = part.filters.flatMap((each) => {
    const text = filterText(each, reader);
    if (text === undefined) return [];
    return [isFilterGroup(each) ? `(${text})` : text];
  });
  if (texts.length === 0) return undefined;
  const type = part.operation === 'or' ? 'disjunction' : 'conjunction';
  return new Intl.ListFormat(reader.locale, { type }).format(texts);
}
