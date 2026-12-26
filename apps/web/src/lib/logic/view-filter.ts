/**
 * Whether a part of a view's filter narrows anything, for the chips that say
 * what a view is narrowed by (features/view-header/HeaderStrip.svelte).
 *
 * A condition that cannot be evaluated is met by every card (filter.ts,
 * `isClauseMet`): one still without a value, a day that is none, a period of
 * something without dates, "done" on a board without a rule of done. Beside
 * others that all have to hold it changes nothing; where any one is enough, it
 * lets every card through, and the conditions beside it narrow nothing either.
 */
import { doneRuleOf, DONE_FILTER_ID } from './filter-done.ts';
import { isFilterPeriod } from './filter-period.ts';
import {
  isFilterGroup,
  parseFilterDate,
  type DoneRule,
  type FilterClause,
  type FilterGroup,
  type PropertyTemplate,
} from './wire.ts';

/** What of a board decides it. */
export interface FilteredBoard {
  templates: readonly PropertyTemplate[];
  /** The board's rule of done. */
  doneWhen: DoneRule | null | undefined;
  /** The reader's time zone, which decides the day "today" is. */
  timeZone: string;
}

const DATED: readonly PropertyTemplate['type'][] = ['date', 'createdTime', 'updatedTime'];

function clauseNarrows(clause: FilterClause, board: FilteredBoard): boolean {
  const { propertyId, condition, values } = clause;
  if (propertyId === DONE_FILTER_ID) {
    const said = condition === 'isSet' || condition === 'isNotSet';
    return said && doneRuleOf(board.doneWhen, board.templates) !== undefined;
  }
  const type = board.templates.find(({ id }) => id === propertyId)?.type;
  const isDated = type !== undefined && DATED.includes(type);
  const [first] = values;
  switch (condition) {
    case 'isEmpty':
    case 'isNotEmpty':
    case 'isSet':
    case 'isNotSet':
      return true;
    case 'is':
      return (
        first !== undefined && (!isDated || parseFilterDate(first, board.timeZone) !== undefined)
      );
    case 'isBefore':
    case 'isAfter':
      return parseFilterDate(first, board.timeZone) !== undefined;
    case 'isWithin':
      return isDated && isFilterPeriod(first);
    default:
      return first !== undefined;
  }
}

/** Whether there may be a card that `part` leaves out, whatever cards there are now. */
export function filterNarrows(part: FilterClause | FilterGroup, board: FilteredBoard): boolean {
  if (!isFilterGroup(part)) return clauseNarrows(part, board);
  if (part.filters.length === 0) return false;
  const narrows = (each: FilterClause | FilterGroup): boolean => filterNarrows(each, board);
  return part.operation === 'or' ? part.filters.every(narrows) : part.filters.some(narrows);
}
