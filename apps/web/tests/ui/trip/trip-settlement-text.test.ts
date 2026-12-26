/** The settlement as the message it is copied as, in both languages of the app. */
import { afterEach, describe, expect, it } from 'vitest';

import { settlementText } from '$lib/features/trip/trip-settlement-text.ts';
import type { TripShown } from '$lib/features/trip/trip-format.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';

import { expense, traveler } from '../../logic/support/trip-fixtures.ts';
import { shownTrip } from './trip-shown.ts';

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

  it('says what the sums leave out: a currency without a rate, an expense without a payer', () => {
    const text = textOf(
      shownTrip({
        expenses: [
          expense({ id: 'a', amountMinor: 900, currency: 'EUR', paidByTravelerId: 'ari' }),
          expense({ id: 'b', amountMinor: 5_000, currency: 'KRW' }),
        ],
      }),
      'en',
    );
    expect(text).toContain('- €9.00 (EUR has no rate to KRW; it is left out of the totals.)');
    expect(text).toContain('1 expenses (₩5,000) have no payer');
    // Nobody owes anything yet, and nobody is asked to send it.
    expect(text).toContain('- Nothing to settle.');
    expect(text).not.toContain('Thank you');
  });

  it('keeps names and titles as text on one line, and names a trip without a title', () => {
    const trip = shownTrip({
      travelers: [
        traveler({ id: 'ari', name: 'Ari *the*\n# `driver`', sortOrder: 10 }),
        traveler({ id: 'bom', name: 'B_o_m', sortOrder: 20 }),
      ],
    });
    trip.container = { ...trip.container, title: ' ' };
    trip.settings = { ...trip.settings, startDate: null, endDate: null };
    const text = textOf(trip, 'en');
    expect(text.startsWith('# (Untitled trip): settling up\n\nHere is')).toBe(true);
    expect(text).toContain('- B\\_o\\_m → Ari \\*the\\* \\# \\`driver\\`: ₩120,000');
  });
});
