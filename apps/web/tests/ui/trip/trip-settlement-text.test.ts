/** The settlement as the message it is copied as, in both languages of the app. */
import { marked } from 'marked';
import { afterEach, describe, expect, it } from 'vitest';

import { settlementText } from '$lib/features/trip/trip-settlement-text.ts';
import type { TripShown } from '$lib/features/trip/trip-format.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';

import { expense, traveler } from '../../logic/support/trip-fixtures.ts';
import { EXPENSES, shownTrip } from './trip-shown.ts';

afterEach(async () => {
  await setLocale('en', { reload: false });
});

function textOf(trip: TripShown, locale: string): string {
  if (!trip.settlement) throw new Error('the trip has no settlement');
  const { settings, settlement } = trip;
  return settlementText({ title: trip.container.title, settings, settlement, locale });
}

describe('the settlement as a message', () => {
  it('has the trip, its dates, every sum, each traveler and who sends whom what', () => {
    // 200,000 and 60,000 won by Ari, 12.50 dollars at 1,600 by Bom: 140,000 each.
    expect(textOf(shownTrip(), 'en')).toBe(`# Coast Trip: settling up

2031-05-01 – 2031-05-05

Here is how the expenses of our trip come out.

**Spent in all: ₩280,000**

## By currency
- ₩260,000
- $12.50 ≈ ₩20,000

## By kind
- Lodging: ₩200,000 (71.4%)
- Transport: ₩60,000 (21.4%)
- Food: ₩20,000 (7.1%)

## By traveler
- Ari: paid ₩260,000, share ₩140,000, balance ₩120,000
- Bom: paid ₩20,000, share ₩140,000, balance -₩120,000

## Who pays whom
- Bom → Ari: ₩120,000

Please check the amounts and send yours when you can. Thank you!`);
  });

  it('is written in Korean for a reader in Korean', async () => {
    await setLocale('ko', { reload: false });
    expect(textOf(shownTrip(), 'ko')).toBe(`# Coast Trip 정산

2031-05-01 – 2031-05-05

함께 쓴 여행 경비를 정리했습니다.

**총 지출 ₩280,000**

## 통화별
- ₩260,000
- US$12.50 ≈ ₩20,000

## 분류별
- 숙박: ₩200,000 (71.4%)
- 교통: ₩60,000 (21.4%)
- 식비: ₩20,000 (7.1%)

## 동행자별
- Ari: 낸 돈 ₩260,000 · 부담 ₩140,000 · 차액 ₩120,000
- Bom: 낸 돈 ₩20,000 · 부담 ₩140,000 · 차액 -₩120,000

## 보낼 돈
- Bom → Ari: ₩120,000

금액을 확인하신 뒤 송금해 주시면 감사하겠습니다.`);
  });

  /** What a page that renders the message has: its headings, and each item of its lists. */
  function rendered(markdown: string): { headings: string[]; items: string[]; nested: number } {
    const page = new DOMParser().parseFromString(
      marked.parse(markdown, { async: false }),
      'text/html',
    );
    const textsOf = (selector: string): string[] =>
      [...page.querySelectorAll(selector)].map((one) => one.textContent.trim());
    return {
      headings: textsOf('h1, h2'),
      items: textsOf('li'),
      nested: page.querySelectorAll('li ul, li ol, li h1, li em, li code, li del').length,
    };
  }

  it('asks for a missing rate, not for money: with it in, another may be the one to pay', () => {
    // 200,000 won by Ari, and 900 euros by Bom that no rate counts: Bom is to pay, for now.
    const expenses = [
      expense({ id: 'a', amountMinor: 200_000, currency: 'KRW', paidByTravelerId: 'ari' }),
      expense({ id: 'b', amountMinor: 90_000, currency: 'EUR', paidByTravelerId: 'bom' }),
    ];
    const text = textOf(shownTrip({ expenses }), 'en');
    expect(text).toContain('- Bom → Ari: ₩100,000');
    expect(text).toContain('# Coast Trip: settling up (provisional)');
    expect(text).toContain('These sums are provisional');
    expect(text).toContain('- €900.00 (EUR has no rate to KRW; it is left out of the totals.)');
    expect(text.endsWith('we can settle up.')).toBe(true);
    expect(text).toContain('Please hold off on sending money for now.');
    expect(text).not.toContain('send yours');

    const settings = { ...shownTrip().settings, exchangeRates: { EUR: 1_700 } };
    const whole = textOf(shownTrip({ expenses, settings }), 'en');
    expect(whole).toContain('- Ari → Bom: ₩665,000');
    expect(whole).not.toContain('provisional');
    expect(whole).toContain('send yours');
  });

  it('is provisional while an expense has no payer, in Korean too', async () => {
    const expenses = [
      expense({ id: 'a', amountMinor: 200_000, currency: 'KRW', paidByTravelerId: 'ari' }),
      expense({ id: 'b', amountMinor: 5_000, currency: 'KRW' }),
    ];
    const text = textOf(shownTrip({ expenses }), 'en');
    expect(text).toContain('1 expenses (₩5,000) have no payer');
    expect(text).toContain('Please hold off on sending money for now.');
    expect(text).not.toContain('send yours');

    await setLocale('ko', { reload: false });
    const korean = textOf(shownTrip({ expenses }), 'ko');
    expect(korean).toContain('# Coast Trip 정산 (잠정)');
    expect(korean).toContain('송금은 잠시 기다려 주세요.');
    expect(korean).not.toContain('송금해 주시면');
  });

  it('keeps what was converted of a currency with a rate, apart from one without', () => {
    // At 1,600 won the second comes to more than an amount may be: it alone is left out.
    const huge = expense({ id: 'huge', amountMinor: 900_000_000_000_000, currency: 'USD' });
    const trip = shownTrip({ expenses: [...EXPENSES, huge] });
    const line = (text: string): string | undefined =>
      text.split('\n').find((one) => one.startsWith('- $'));
    const left = 'USD expenses that could not be converted to KRW are left out of the totals.';
    expect(line(textOf(trip, 'en'))).toBe(`- $9,000,000,000,012.50 ≈ ₩20,000 (${left})`);
    expect(line(textOf(shownTrip({ expenses: [huge] }), 'en'))).toBe(
      `- $9,000,000,000,000.00 (${left})`,
    );
  });

  it('reads back as the names and the title were written, on one line and as no markup', () => {
    const trip = shownTrip({
      travelers: [
        traveler({ id: 'ari', name: '1. Kim &copy; *the*\n# `driver`', sortOrder: 10 }),
        traveler({ id: 'bom', name: '- B_o_m <b>', sortOrder: 20 }),
      ],
    });
    trip.container = { ...trip.container, title: '2) Sun &amp; *Sea* #' };
    const page = rendered(textOf(trip, 'en'));
    const [ari, bom] = ['1. Kim &copy; *the* # `driver`', '- B_o_m <b>'];
    expect(page.headings[0]).toBe('2) Sun &amp; *Sea* #: settling up');
    expect(page.items).toContain(`${ari}: paid ₩260,000, share ₩140,000, balance ₩120,000`);
    expect(page.items).toContain(`${bom}: paid ₩20,000, share ₩140,000, balance -₩120,000`);
    expect(page.items).toContain(`${bom} → ${ari}: ₩120,000`);
    expect(page.nested).toBe(0);
  });

  it('names a trip without a title, and leaves out dates it has not', () => {
    const trip = shownTrip();
    trip.container = { ...trip.container, title: ' ' };
    trip.settings = { ...trip.settings, startDate: null, endDate: null };
    expect(textOf(trip, 'en').startsWith('# (Untitled trip): settling up\n\nHere is')).toBe(true);
  });
});
