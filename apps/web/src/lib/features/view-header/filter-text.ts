/**
 * A condition of a filter, or a group of them, in a few words: "Status: To do
 * or Done", "Name contains draft". For the chips that say what a view is
 * narrowed by (FilterChips.svelte).
 *
 * What narrows nothing (logic/view-filter.ts), such as a condition still without
 * a value, has no words: the chips say what cards are left out by.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { filterConditionDisplayString } from '$lib/logic/filter-conditions.ts';
import { DONE_FILTER_ID } from '$lib/logic/filter-done.ts';
import { isFilterPeriod } from '$lib/logic/filter-period.ts';
import { displayCalendarDate } from '$lib/logic/format.ts';
import { filterNarrows, type FilteredBoard } from '$lib/logic/view-filter.ts';
import {
  DYNAMIC_FILTER_ME,
  DYNAMIC_FILTER_TODAY,
  isFilterGroup,
  parseFilterDate,
  type FilterClause,
  type FilterCondition,
  type FilterGroup,
} from '$lib/logic/wire.ts';

import { filterValueTypeOf, takesValue } from './filter-edit.ts';
import { conditionNamesOf, PERIOD_NAMES, propertyName } from './texts.ts';

export interface FilterReader extends FilteredBoard {
  locale: string;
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

/** What a condition compares with, in words. */
function valueText(clause: FilterClause, reader: FilterReader): string {
  const [first = ''] = clause.values;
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
      if (isFilterPeriod(first)) return PERIOD_NAMES[first]();
      return dayText(first, reader) ?? first;
    default:
      return first;
  }
}

function clauseText(clause: FilterClause, reader: FilterReader): string {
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
  if (PLAIN.includes(condition)) return m.view_filter_value({ property, value });
  return m.view_filter_comparison({ property, condition: conditionText, value });
}

/** `part` in words; undefined where it narrows nothing. */
export function filterText(
  part: FilterClause | FilterGroup,
  reader: FilterReader,
): string | undefined {
  if (!filterNarrows(part, reader)) return undefined;
  if (!isFilterGroup(part)) return clauseText(part, reader);
  const texts = part.filters.flatMap((each) => {
    const text = filterText(each, reader);
    if (text === undefined) return [];
    return [isFilterGroup(each) ? `(${text})` : text];
  });
  const type = part.operation === 'or' ? 'disjunction' : 'conjunction';
  return new Intl.ListFormat(reader.locale, { type }).format(texts);
}
