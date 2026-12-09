/**
 * The counts of a routine's week in words: English says "day" for one, and
 * "days" for any other number, zero among them.
 */
import { describe, expect, it } from 'vitest';

import {
  daysAWeekText,
  daysThisWeekText,
  weekProgressText,
} from '$lib/features/routines/routine-text.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';

describe('a routine week in words', () => {
  it('says one day in the singular and every other count in the plural', () => {
    void setLocale('en', { reload: false });
    expect(daysAWeekText(1)).toBe('1 day a week');
    expect(daysAWeekText(3)).toBe('3 days a week');
    expect(daysThisWeekText(1)).toBe('1 day this week');
    expect(daysThisWeekText(0)).toBe('0 days this week');
    expect(weekProgressText(0, 1)).toBe('0 of 1 day this week');
    expect(weekProgressText(1, 5)).toBe('1 of 5 days this week');
  });
});
