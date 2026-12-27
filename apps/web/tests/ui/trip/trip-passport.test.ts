/** The passport of a trip on the screen: what goes in, and never what its link hides. */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import type { TripFiles } from '$lib/features/trip/trip-files.ts';
import TripHead from '$lib/features/trip/TripHead.svelte';
import TripPassportButton from '$lib/features/trip/TripPassportButton.svelte';
import TripPassportDialog from '$lib/features/trip/TripPassportDialog.svelte';
import { saveBlob } from '$lib/save.ts';

import { daySummaryOf, expense, notePlace } from '../../logic/support/trip-fixtures.ts';
import { EXPENSES, shownTrip, TRAVELERS, tripNote } from './trip-shown.ts';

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
    {
      type: 'paragraph',
      // A mention as a link's answer has it: of nobody.
      content: [
        { type: 'text', text: words },
        { type: 'mention', attrs: { userId: '' } },
      ],
    },
    { type: 'file', attrs: { fileId: 'boarding' } },
  ],
});
const PLACES = [
  notePlace('first', 1, { time: '09:00', label: 'Pier' }),
  notePlace('first', 2, { label: 'Market' }),
  // Before both by its time: the way to it from the market is not one of the day's stops.
  notePlace('first', 3, { time: '08:00', label: 'Bakery' }),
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

const frame = () => screen.getByTestId<HTMLIFrameElement>('trip-passport-preview');
const page = (): string => frame().srcdoc;
const ALWAYS = ['Coast Trip', 'Ari', 'Pier', 'Bring a coat', 'Museum if it rains', 'KRW'];
const MONEY = ['Villa', '₩213,000 left', 'Ari → Bom', 'Transfers'];
const PRIVATE = ['Door code 4321', 'Hill Inn', 'boarding.pdf'];
const MEMOS = ['Key box 99', 'receipt.pdf'];

function show(shared: boolean, hides = {}): void {
  const props = { open: true, trip: tripOf(hides), shared, files: FILES, locale: 'en' };
  render(TripPassportDialog, { props });
  expect(page()).toContain('Coast Trip');
}
/** What the page has and has not, once the names of its files are read. */
async function expectPage(has: string[], not: string[]): Promise<void> {
  await waitFor(() => {
    expect(has.filter((words) => !page().includes(words))).toEqual([]);
  });
  expect(not.filter((words) => page().includes(words))).toEqual([]);
}

it('is of the whole trip on the reader’s own, less what they leave out', async () => {
  show(false);
  await expectPage([...ALWAYS, ...PRIVATE, ...MEMOS, 'Villa', '₩213,000 left'], []);
  // The whole way as the trip's head has it, a day's as its stops have it.
  await expectPage(['<dt>Total distance</dt><dd>2 km</dd>', '· 1 km · 10 min</small>'], []);
  await fireEvent.click(screen.getByTestId('trip-passport-with-notes'));
  await expectPage([...ALWAYS, 'Villa'], [...PRIVATE, ...MEMOS]);
  await fireEvent.click(screen.getByTestId('trip-passport-with-money'));
  await expectPage(ALWAYS, [...MONEY, ...PRIVATE, ...MEMOS, 'Budget']);
});

it.each([
  ['nothing', {}, [...PRIVATE, ...MEMOS, 'Villa'], []],
  ['its expenses', { shareHideExpenses: true }, PRIVATE, [...MONEY, ...MEMOS, 'Budget']],
  ['its private notes', { shareHideSensitiveNotes: true }, ['Villa'], [...PRIVATE, ...MEMOS]],
])('of a link that hides %s has that, with nothing to choose', async (_what, hides, has, not) => {
  show(true, hides);
  expect(screen.queryByRole('checkbox')).toBeNull();
  // A link says of no traveler and of no mention which user it is.
  await expectPage([...ALWAYS, ...has], [...not, 'coat@']);
});

it('is saved as the page shown, under the name of the trip', async () => {
  show(false);
  await expectPage(PRIVATE, []);
  await fireEvent.click(screen.getByTestId('trip-passport-save'));
  const [file, name] = vi.mocked(saveBlob).mock.calls[0] ?? expect.fail('nothing was saved');
  expect(name).toBe('coast-trip-passport.html');
  expect(await file.text()).toBe(page());
  // The frame is of the app's own origin, to be printed from: so no script may run in it.
  expect(frame().getAttribute('sandbox')).not.toContain('allow-scripts');
});

it('lets go of what its link comes to hide, on its way and open, before it is saved or printed', async () => {
  const props = { trip: tripOf(), shared: true, files: FILES, locale: 'en' };
  const { rerender } = render(TripPassportButton, { props });
  const refresh = (stricter: object) => rerender({ trip: tripOf(stricter) });
  await fireEvent.click(screen.getByTestId('trip-passport-open'));
  await refresh({ shareHideExpenses: true });
  await screen.findByTestId('trip-passport-preview');
  await expectPage(PRIVATE, [...MONEY, ...MEMOS]);
  const print = vi.spyOn(frame().contentWindow ?? expect.fail('no page'), 'print');
  print.mockImplementation(() => undefined);
  await fireEvent.load(frame());
  await refresh({ shareHideExpenses: true, shareHideSensitiveNotes: true });
  await expectPage(ALWAYS, [...MONEY, ...PRIVATE, ...MEMOS]);
  await fireEvent.click(screen.getByTestId('trip-passport-save'));
  expect(await vi.mocked(saveBlob).mock.calls[0]?.[0].text()).toBe(page());
  // The frame still has the page before it: it is printed once the new one is drawn.
  await fireEvent.click(screen.getByTestId('trip-passport-print'));
  expect(print).not.toHaveBeenCalled();
  await fireEvent.load(frame());
  expect(print).toHaveBeenCalledOnce();
});

it('is there before the names of its files, which are asked for a few at a time', async () => {
  const answers: (() => void)[] = [];
  const details = vi.fn(
    (id: string) =>
      new Promise<{ name: string; size: number }>((done) => {
        answers.push(() => {
          done({ name: `${id}.pdf`, size: 1 });
        });
      }),
  );
  const attached = (count: number) => {
    const fileIds = Array.from({ length: count }, (_, at) => `r${String(at)}`);
    return { ...tripOf(), expenses: [{ ...(EXPENSES[0] ?? expect.fail('none')), fileIds }] };
  };
  const props = { shared: true, files: { ...FILES, details }, locale: 'en' };
  const { rerender } = render(TripPassportButton, { props: { ...props, trip: attached(9) } });
  await fireEvent.click(screen.getByTestId('trip-passport-open'));
  await screen.findByTestId('trip-passport-preview');
  expect(page()).toContain('<td>Voucher</td>');
  expect(details).toHaveBeenCalledTimes(4);
  for (const answer of answers.splice(0)) answer();
  await expectPage(['boarding.pdf', 'r2.pdf', '<td>Voucher</td>'], ['r3.pdf']);
  expect(details).toHaveBeenCalledTimes(8);

  // Closed, it asks for no more and makes no page anew, also as its trip is read again.
  await fireEvent.click(screen.getByRole('button', { name: 'Close' }));
  await waitFor(() => {
    expect(screen.queryByTestId('trip-passport')).toBeNull();
  });
  for (const answer of answers.splice(0)) answer();
  const reads = vi.fn(() => TRAVELERS);
  await rerender({ trip: Object.defineProperty(attached(12), 'travelers', { get: reads }) });
  await new Promise((done) => setTimeout(done));
  expect(details).toHaveBeenCalledTimes(8);
  expect(reads).not.toHaveBeenCalled();
});

it('is closed by Escape pressed in its page', async () => {
  show(false);
  await fireEvent.load(frame());
  await fireEvent.keyDown(frame().contentDocument ?? expect.fail('no page'), { key: 'Escape' });
  await waitFor(() => {
    expect(screen.queryByTestId('trip-passport')).toBeNull();
  });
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
