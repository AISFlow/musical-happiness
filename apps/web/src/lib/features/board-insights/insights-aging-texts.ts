/**
 * The words of the cards' aging (insights-aging.ts), shared by the dialog, the
 * Markdown report, the CSV file and the saved chart, so that all of them say
 * the same.
 */
import { m } from '$lib/i18n/paraglide/messages.js';

import {
  AGE_BANDS,
  STALE_DAYS,
  type AgeBandId,
  type AgeMeasure,
  type Aging,
} from './insights-aging.ts';
import type { Formats } from './insights-texts.ts';

/** In the order they are offered. */
export const AGE_MEASURES: readonly AgeMeasure[] = ['edited', 'created'];

export const measureLabel = (measure: AgeMeasure): string =>
  measure === 'edited' ? m.insights_aging_edited() : m.insights_aging_created();

/** The name of a band by its days: "Under 3 days", "3–7 days", "Over 30 days". */
export function bandLabel(id: AgeBandId): string {
  const band = AGE_BANDS.find((one) => one.id === id);
  if (!band) return id;
  if (band.to === undefined) return m.insights_aging_over({ days: String(band.from - 1) });
  if (band.from === 0) return m.insights_aging_under({ days: String(band.to + 1) });
  return m.insights_aging_between({ from: String(band.from), to: String(band.to) });
}

/** "Over 14 days": what the stale cards of a group are past. */
export const staleLabel = (): string => m.insights_aging_over({ days: String(STALE_DAYS) });

/** The median and the 85th percentile of a measure, in one line. */
export const spreadLine = (aging: Aging, measure: AgeMeasure, format: Formats): string =>
  m.insights_aging_spread({
    measure: measureLabel(measure),
    median: format.days(aging[measure].p50),
    p85: format.days(aging[measure].p85),
  });

/** Which group has stood still the longest, in one line; none where there is no such group. */
export function bottleneckLines({ bottleneck, property }: Aging, format: Formats): string[] {
  if (!bottleneck || !property) return [];
  return [
    m.insights_aging_bottleneck_line({
      property: property.name,
      group: bottleneck.label,
      median: format.days(bottleneck.median),
      count: format.count(bottleneck.count),
      days: String(STALE_DAYS),
      stale: format.count(bottleneck.stale.length),
    }),
  ];
}
