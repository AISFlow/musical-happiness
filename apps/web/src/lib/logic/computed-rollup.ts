/**
 * What a rollup may be set to on a board: the calculations of what it gathers,
 * and the properties each reads, as the server takes them
 * (`crates/model/src/computed/rollup.rs`).
 */
import type { PropertyTemplate, RollupSettings } from './wire.ts';

export type RollupSource = RollupSettings['source'];
export type RollupAggregate = RollupSettings['aggregate'];

const OF_CARDS: readonly RollupAggregate[] = [
  'count',
  'completedPercent',
  'sum',
  'average',
  'min',
  'max',
];

/** The calculations of each source, the one it starts with first. */
export const ROLLUP_AGGREGATES: Record<RollupSource, readonly RollupAggregate[]> = {
  subCards: OF_CARDS,
  relation: OF_CARDS,
  timeEntries: ['loggedHours', 'remainingHours', 'varianceHours'],
};

/** Whether a calculation reads a property. */
export function rollupReadsProperty(aggregate: RollupAggregate): boolean {
  return !['count', 'completedPercent', 'loggedHours'].includes(aggregate);
}

/** The relation properties of a board, by any of which a rollup gathers linked cards. */
export function rollupRelations(properties: readonly PropertyTemplate[]): PropertyTemplate[] {
  return properties.filter((property) => property.type === 'relation');
}

/**
 * The properties `rollup` may read among `properties`, those of the board its
 * cards are on: a number, a date too for the least and the greatest, and what
 * the board computes itself, but not of linked cards, of which the server reads
 * only what is stored.
 */
export function rollupProperties(
  rollup: Pick<RollupSettings, 'source' | 'aggregate'>,
  properties: readonly PropertyTemplate[],
  ownId: string,
): PropertyTemplate[] {
  const ordered = rollup.aggregate === 'min' || rollup.aggregate === 'max';
  return properties.filter((property) => {
    switch (property.type) {
      case 'number':
        return true;
      case 'formula':
      case 'rollup':
        return rollup.source !== 'relation' && property.id !== ownId;
      case 'date':
      case 'createdTime':
      case 'updatedTime':
        return ordered;
      default:
        return false;
    }
  });
}

/** `rollup` as it is stored: without what its source and its calculation do not read. */
export function rollupToStore(rollup: RollupSettings): RollupSettings {
  const { source, aggregate, propertyId, relationPropertyId } = rollup;
  return {
    source,
    aggregate,
    ...(propertyId && rollupReadsProperty(aggregate) ? { propertyId } : {}),
    ...(relationPropertyId && source === 'relation' ? { relationPropertyId } : {}),
  };
}
