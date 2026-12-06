/**
 * What a board's admin is told when a change of its automations is refused:
 * that the board has as many rules as it may; where the rule was refused,
 * named by `placeOf` from the JSON Pointers the server answers with; or that
 * the change was not saved.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from '$lib/state/backend.ts';

import { AUTOMATIONS_MAX } from './rule-draft.ts';

export function automationProblem(error: unknown, placeOf?: (pointer: string) => string): string {
  if (!isBackendError(error)) return m.automation_failed();
  const places = new Set<string>();
  for (const entry of error.errors) {
    if (entry.pointer === '') return m.automation_limit({ count: String(AUTOMATIONS_MAX) });
    const place = entry.pointer && placeOf?.(entry.pointer);
    if (place) places.add(place);
  }
  return places.size > 0
    ? m.automation_refused_at({ places: [...places].join(', ') })
    : m.automation_failed();
}
