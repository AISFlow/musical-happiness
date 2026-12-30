/**
 * How long the open cards of a board have waited: since each was made, and
 * since it was last edited; how they fall into five bands of days; and which
 * group of them has stood still the longest. From the cards alone: the moment
 * (`nowMs`) is an argument, and a day is 24 hours passed since, not a date
 * turned, so every reader counts the same whatever their time zone.
 *
 * An edit is a change of the card itself (`updatedAt`): a comment on it is
 * none, though elsewhere it counts as a change (`cardUpdatedAt`), since a card
 * talked about and never moved is what is looked for here. A done card waits
 * for nothing: it is left out and counted (`doneLeftOut`), or the column of
 * the finished would be the bottleneck of every board.
 */
import type { Card, FilterClause, PropertyTemplate } from '$lib/logic/wire.ts';

import type { Distribution } from './insights-math.ts';
import { quantile } from './insights-stats.ts';

const DAY_MS = 86_400_000;

/** What the days are counted from: a card's last edit, or its making. */
export type AgeMeasure = 'edited' | 'created';

export type AgeBandId = 'fresh' | 'week' | 'fortnight' | 'month' | 'older';

/** The bands in order, each from its first day to its last; the last has no end. */
export const AGE_BANDS: readonly {
  id: AgeBandId;
  from: number;
  to: number | undefined;
  color: string;
}[] = [
  { id: 'fresh', from: 0, to: 2, color: 'option-green' },
  { id: 'week', from: 3, to: 7, color: 'option-blue' },
  { id: 'fortnight', from: 8, to: 14, color: 'option-yellow' },
  { id: 'month', from: 15, to: 30, color: 'option-orange' },
  { id: 'older', from: 31, to: undefined, color: 'option-red' },
];

/** A card not edited for more than this many days is stale: the last two bands. */
export const STALE_DAYS = 14;

/** The whole days a card has waited, by what they are counted from. */
export type CardAge = Record<AgeMeasure, number>;

/** One measure over the open cards: its median, its 85th percentile, and the cards of each band. */
export interface AgeSpread {
  p50: number;
  p85: number;
  /** In the bands' order, the empty ones too; the longest waiting of a band first. */
  bands: { id: AgeBandId; color: string; cardIds: string[] }[];
}

/** The open cards of one value of the property the cards are counted by. */
export interface AgingGroup {
  key: string;
  label: string;
  color: string;
  /** How many open cards it has, and their median days since the last edit. */
  count: number;
  median: number;
  /** The stale ones, the longest waiting first. */
  stale: string[];
  /** The condition that narrows a view to the group, and every card it then shows, done ones too. */
  filter: FilterClause | undefined;
  cardIds: string[];
}

export interface Aging {
  /** The days of each open card. */
  days: ReadonlyMap<string, CardAge>;
  doneLeftOut: number;
  edited: AgeSpread;
  created: AgeSpread;
  /** What the groups are the values of. */
  property: PropertyTemplate | undefined;
  /** The groups with an open card, the longest median since the last edit first. */
  groups: AgingGroup[];
  /** The first of them, unless even there half the cards were edited within a day. */
  bottleneck: AgingGroup | undefined;
}

export interface AgingBy {
  nowMs: number;
  /** Whether a card is done, where the board says. */
  done: ((card: Card) => boolean) | undefined;
  /** How the same cards are spread over the property they are counted by. */
  distribution: Distribution | undefined;
}

/** The whole days from `since` to `nowMs`; none where a clock ahead of this one wrote `since`. */
export const daysSince = (since: number, nowMs: number): number =>
  Math.floor(Math.max(0, nowMs - since) / DAY_MS);

/** The band `days` fall in. */
export const bandOf = (days: number): AgeBandId =>
  AGE_BANDS.find(({ to }) => to === undefined || days <= to)?.id ?? 'older';

/** The `p`-quantile of `values` to a tenth of a day: more would be read as knowing more. */
function daysAt(values: readonly number[], p: number): number {
  const sorted = [...values].sort((one, other) => one - other);
  return Math.round(quantile(sorted, p) * 10) / 10;
}

function spreadOf(days: ReadonlyMap<string, CardAge>, measure: AgeMeasure): AgeSpread {
  const longest = [...days].sort(([, one], [, other]) => other[measure] - one[measure]);
  const values = longest.map(([, age]) => age[measure]);
  return {
    p50: daysAt(values, 0.5),
    p85: daysAt(values, 0.85),
    bands: AGE_BANDS.map(({ id, color }) => ({
      id,
      color,
      cardIds: longest.flatMap(([cardId, age]) => (bandOf(age[measure]) === id ? [cardId] : [])),
    })),
  };
}

function groupsOf(
  days: ReadonlyMap<string, CardAge>,
  distribution: Distribution | undefined,
): AgingGroup[] {
  const groups = (distribution?.buckets ?? []).flatMap((bucket): AgingGroup[] => {
    const open = bucket.cardIds
      .flatMap((id) => {
        const age = days.get(id);
        return age ? [{ id, days: age.edited }] : [];
      })
      .sort((one, other) => other.days - one.days);
    if (open.length === 0) return [];
    return [
      {
        key: bucket.key,
        label: bucket.label,
        color: bucket.color,
        count: open.length,
        median: daysAt(
          open.map((one) => one.days),
          0.5,
        ),
        stale: open.filter((one) => one.days > STALE_DAYS).map((one) => one.id),
        filter: bucket.filter,
        cardIds: bucket.cardIds,
      },
    ];
  });
  // Of two that wait as long, the one with more stale cards; else the board's order, which is kept.
  return groups.sort(
    (one, other) => other.median - one.median || other.stale.length - one.stale.length,
  );
}

/** How long the open ones of `cards` have waited; undefined where none is open. */
export function agingOf(cards: readonly Card[], by: AgingBy): Aging | undefined {
  const { nowMs, done, distribution } = by;
  const open = cards.filter((card) => !done?.(card));
  if (open.length === 0) return undefined;
  const days = new Map(
    open.map((card): [string, CardAge] => [
      card.id,
      { edited: daysSince(card.updatedAt, nowMs), created: daysSince(card.createdAt, nowMs) },
    ]),
  );
  const groups = groupsOf(days, distribution);
  const first = groups[0];
  return {
    days,
    doneLeftOut: cards.length - open.length,
    edited: spreadOf(days, 'edited'),
    created: spreadOf(days, 'created'),
    property: distribution?.property,
    groups,
    bottleneck: first && first.median > 0 ? first : undefined,
  };
}
