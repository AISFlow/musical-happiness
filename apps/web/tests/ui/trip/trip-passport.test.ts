/** The passport of a trip on the screen: what goes in, and never what its link hides. */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import type { TripFiles } from '$lib/features/trip/trip-files.ts';
import TripHead from '$lib/features/trip/TripHead.svelte';
import TripPassportDialog from '$lib/features/trip/TripPassportDialog.svelte';
import { saveBlob } from '$lib/save.ts';

import { daySummaryOf, expense, notePlace } from '../../logic/support/trip-fixtures.ts';
import { EXPENSES, shownTrip, tripNote } from './trip-shown.ts';

vi.mock(import('$lib/save.ts'), async (original) => ({ ...(await original()), saveBlob: vi.fn() }));
beforeEach(() => {
  vi.mocked(saveBlob).mockClear();
});
afterEach(cleanup);

const FILES: TripFiles = {
  details: (id) => Promise.resolve({ name: `${id}.pdf`, size: 1 }),
  open: vi.fn(),
};
const body = (words: string) => ({
  type: 'doc',
  content: [
    { type: 'paragraph', content: [{ type: 'text', text: words }] },
    { type: 'file', attrs: { fileId: 'boarding' } },
  ],
});
const PLACES = [
  notePlace('first', 1, { time: '09:00', label: 'Pier' }),
  notePlace('first', 2, { label: 'Market' }),
  notePlace('overview', 1, { label: 'Hill Inn', sectionKind: 'overview' }),
];
/** The trip, its settings as `hides` has them: with the words each part of it is known by. */
const tripOf = (hides: { shareHideExpenses?: boolean; shareHideSensitiveNotes?: boolean } = {}) =>
  shownTrip({
    settings: { ...shownTrip().settings, budgetHomeMinor: 500_000, ...hides },
    notes: [
      tripNote('overview', 'overview', { body: body('Door code 4321') }),
      tripNote('first', 'day', { dayDate: '2031-05-01', body: body('Bring a coat') }),
      tripNote('reserve', 'plan_b', { body: body('Museum if it rains') }),
    ],
    extractedPlaces: PLACES,
    daySummaries: [daySummaryOf('first', PLACES, '2031-05-01')],
    expenses: [
      ...EXPENSES,
      expense({
        id: 'villa',
        amountMinor: 7_000,
        currency: 'KRW',
        category: 'lodging',
        title: 'Villa',
        notes: 'Key box 99',
        fileIds: ['receipt'],
      }),
    ],
  });

const page = (): string => screen.getByTestId<HTMLIFrameElement>('trip-passport-preview').srcdoc;
const ALWAYS = ['Coast Trip', 'Ari', 'Pier', 'Bring a coat', 'Museum if it rains', 'KRW'];
const MONEY = ['Villa', '₩213,000 left', 'Ari → Bom', 'Transfers'];
const PRIVATE = ['Door code 4321', 'Hill Inn', 'boarding.pdf'];
const MEMOS = ['Key box 99', 'receipt.pdf'];

async function show(shared: boolean, hides = {}) {
  const trip = tripOf(hides);
  render(TripPassportDialog, { props: { open: true, trip, shared, files: FILES, locale: 'en' } });
  await waitFor(() => {
    expect(page()).toContain('Coast Trip');
  });
}
function expectPage(has: string[], not: string[]): void {
  const text = page();
  expect(has.filter((words) => !text.includes(words))).toEqual([]);
  expect(not.filter((words) => text.includes(words))).toEqual([]);
}

it('is of the whole trip on the reader’s own, less what they leave out', async () => {
  await show(false);
  expectPage([...ALWAYS, ...PRIVATE, ...MEMOS, 'Villa', '₩213,000 left'], []);
  await fireEvent.click(screen.getByTestId('trip-passport-with-notes'));
  expectPage([...ALWAYS, 'Villa'], [...PRIVATE, ...MEMOS]);
  await fireEvent.click(screen.getByTestId('trip-passport-with-money'));
  expectPage(ALWAYS, [...MONEY, ...PRIVATE, ...MEMOS, 'Budget']);
});

it.each([
  ['nothing', {}, [...PRIVATE, ...MEMOS, 'Villa'], []],
  ['its expenses', { shareHideExpenses: true }, PRIVATE, [...MONEY, ...MEMOS, 'Budget']],
  ['its private notes', { shareHideSensitiveNotes: true }, ['Villa'], [...PRIVATE, ...MEMOS]],
])('of a link that hides %s has that, with nothing to choose', async (_what, hides, has, not) => {
  await show(true, hides);
  expect(screen.queryByRole('checkbox')).toBeNull();
  expectPage([...ALWAYS, ...has], not);
});

it('is saved as the page shown, under the name of the trip', async () => {
  await show(false);
  await fireEvent.click(screen.getByTestId('trip-passport-save'));
  const [file, name] = vi.mocked(saveBlob).mock.calls[0] ?? expect.fail('nothing was saved');
  expect(name).toBe('coast-trip-passport.html');
  expect(await file.text()).toBe(page());
  // The frame is of the app's own origin, to be printed from: so no script may run in it.
  expect(screen.getByTestId('trip-passport-preview').getAttribute('sandbox')).not.toContain(
    'allow-scripts',
  );
});

it('a link’s reader saves the trip as a calendar, or is told why there is none', async () => {
  const head = (trip = tripOf()) => ({
    ...{ trip, own: false, totalKm: 0, tab: 'notes' as const, onTab: vi.fn() },
  });
  const { rerender } = render(TripHead, { props: head() });
  await fireEvent.click(screen.getByTestId('trip-calendar'));
  await waitFor(() => {
    expect(saveBlob).toHaveBeenCalledTimes(1);
  });
  const [file, name] = vi.mocked(saveBlob).mock.calls[0] ?? expect.fail('nothing was saved');
  expect(name).toBe('Coast Trip.ics');
  expect(await file.text()).toContain('DTSTART:20310501T090000');

  const settings = { ...shownTrip().settings, startDate: null, endDate: null };
  await rerender(head(shownTrip({ settings, daySummaries: [] })));
  await fireEvent.click(screen.getByTestId('trip-calendar'));
  await waitFor(() => {
    expect(screen.getByTestId('trip-calendar-problem')).toHaveTextContent('no dates yet');
  });
  expect(saveBlob).toHaveBeenCalledTimes(1);
});
