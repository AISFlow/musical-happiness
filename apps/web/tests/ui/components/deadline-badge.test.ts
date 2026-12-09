/**
 * Days due in UTC or Anywhere on Earth: the moment they end, as the server
 * keeps it (`scheduling/deadline.rs`), on the reader's clock, and how far it
 * is; a date property of such a mode notes its day with them.
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';

import DateProperty from '$lib/components/properties/kinds/DateProperty.svelte';
import DeadlineBadge from '$lib/components/deadline/DeadlineBadge.svelte';
import { parseCalendarDate, type CalendarDate } from '$lib/logic/dates.ts';
import { dayDeadline, untilDeadline, valueDeadline } from '$lib/logic/deadline.ts';
import type { Regional } from '$lib/logic/regional.ts';

const day = (text: string): CalendarDate => {
  const parsed = parseCalendarDate(text);
  if (!parsed) throw new Error(`no day: ${text}`);
  return parsed;
};

const SEOUL: Regional = { timeZone: 'Asia/Seoul', hourCycle: 'h23' } as Regional;

afterEach(() => {
  cleanup();
});

describe('the end of a day due somewhere of its own', () => {
  it('is 23:59:59 there: AoE twelve hours after UTC, 20:59:59 the next day in Seoul', () => {
    expect(new Date(dayDeadline(day('2026-03-05'), 'utc')).toISOString()).toBe(
      '2026-03-05T23:59:59.000Z',
    );
    const aoe = dayDeadline(day('2026-03-05'), 'aoe');
    expect(new Date(aoe).toISOString()).toBe('2026-03-06T11:59:59.000Z');
    const seoul = new Intl.DateTimeFormat('en-CA', {
      timeZone: 'Asia/Seoul',
      dateStyle: 'short',
      timeStyle: 'medium',
      hourCycle: 'h23',
    }).format(aoe);
    expect(seoul).toBe('2026-03-06, 20:59:59');
  });

  it('is the end of the last day of a range, and none for moments', () => {
    const range = { from: { date: day('2026-03-01') }, to: { date: day('2026-03-05') } };
    expect(valueDeadline(range, 'aoe')).toBe(dayDeadline(day('2026-03-05'), 'aoe'));
    expect(valueDeadline({ from: { instant: 0 } }, 'aoe')).toBeUndefined();
  });

  it('is told in the largest whole unit, ahead or past', () => {
    const now = Date.UTC(2026, 2, 4, 12);
    expect(untilDeadline(now + 2 * 86_400_000 + 5_000, now, 'en')).toBe('in 2 days');
    expect(untilDeadline(now - 3 * 3_600_000, now, 'en')).toBe('3 hours ago');
    expect(untilDeadline(now + 5 * 60_000, now, 'en')).toBe('in 5 minutes');
  });
});

describe('the badge of a deadline', () => {
  it('names the zone and the moment on the reader’s clock', () => {
    const end = dayDeadline(day('2026-03-05'), 'aoe');
    render(DeadlineBadge, {
      mode: 'aoe',
      end,
      locale: 'en-US',
      timeZone: 'Asia/Seoul',
      hourCycle: 'h23',
      now: end - 26 * 3_600_000,
    });
    const badge = screen.getByTestId('deadline-badge');
    expect(badge.dataset.mode).toBe('aoe');
    expect(badge.textContent).toContain('AoE');
    expect(badge.textContent).toContain('March 06 at 20:59');
    expect(badge.textContent).toContain('tomorrow');
  });

  it('notes a day of a date property due AoE, and nothing of one due in the reader’s zone', () => {
    const now = Date.UTC(2026, 2, 1);
    const shown = render(DateProperty, {
      name: 'Due',
      value: { from: '2026-03-05' },
      editable: false,
      placeholder: '',
      locale: 'en-US',
      regional: SEOUL,
      now,
      deadlineTzMode: 'aoe',
    });
    expect(screen.getByTestId('deadline-badge').textContent).toContain('March 06 at 20:59');
    shown.unmount();
    render(DateProperty, {
      name: 'Due',
      value: { from: '2026-03-05' },
      editable: false,
      placeholder: '',
      locale: 'en-US',
      regional: SEOUL,
      now,
    });
    expect(screen.queryByTestId('deadline-badge')).toBeNull();
  });
});
