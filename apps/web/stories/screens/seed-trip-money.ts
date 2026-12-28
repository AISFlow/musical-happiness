/**
 * Who goes on the Jeju workshop (`trip-jeju`), and what it costs: a budget, and expenses of
 * every kind over its three days, some of them paid ahead. 100% fictional.
 */
import type { TripExpenseCategory } from '$lib/logic/trip-wire.ts';
import type { MemoryTripData } from '$lib/state/memory/trip-rows.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  type StoryLocaleCode,
} from './ids.ts';

const DAY = 86_400_000;

const TRAVELERS = {
  hana: 'traveler-hana',
  minjun: 'traveler-minjun',
  seoyeon: 'traveler-seoyeon',
} as const;

interface ExpenseSpec {
  readonly id: string;
  readonly title: string;
  readonly category: TripExpenseCategory;
  readonly amountMinor: number;
  readonly date: string;
  readonly paidBy: keyof typeof TRAVELERS;
  readonly notes: string;
  /** Who shares it, where not all do. */
  readonly among?: readonly (keyof typeof TRAVELERS)[];
}

function arrivalExpenses(locale: StoryLocaleCode): ExpenseSpec[] {
  return [
    {
      id: 'expense-jeju-stay',
      title: bi(locale, 'Seogwipo Guesthouse', '서귀포 게스트하우스'),
      category: 'lodging',
      amountMinor: 640_000,
      date: '2026-11-13',
      paidBy: 'hana',
      notes: bi(locale, '2 nights confirmed', '2박 확정'),
    },
    {
      id: 'expense-jeju-van',
      title: bi(locale, 'EV Van Rental (3 days)', '전기 밴 대여 (3일)'),
      category: 'transport',
      amountMinor: 240_000,
      date: '2026-11-13',
      paidBy: 'minjun',
      notes: bi(locale, 'Pickup at airport gate 4', '공항 4번 게이트 인수'),
    },
    {
      id: 'expense-jeju-dinner',
      title: bi(locale, 'Day 1 Welcome Dinner', '1일차 환영 저녁 식사'),
      category: 'food',
      amountMinor: 165_000,
      date: '2026-11-13',
      paidBy: 'seoyeon',
      notes: bi(locale, 'Local seafood set', '제주 해산물 정식'),
    },
    {
      id: 'expense-jeju-insurance',
      title: bi(locale, 'Group Travel Insurance', '단체 여행자 보험'),
      category: 'insurance',
      amountMinor: 36_000,
      date: '2026-11-13',
      paidBy: 'hana',
      notes: bi(locale, 'Covers all three travelers', '세 사람 모두 가입'),
    },
  ];
}

function laterExpenses(locale: StoryLocaleCode): ExpenseSpec[] {
  return [
    {
      id: 'expense-jeju-tickets',
      title: bi(locale, 'Sunrise Peak Tickets', '일출봉 입장권'),
      category: 'tickets',
      amountMinor: 15_000,
      date: '2026-11-14',
      paidBy: 'minjun',
      notes: bi(locale, 'Booked ahead', '사전 예매'),
    },
    {
      id: 'expense-jeju-lunch',
      title: bi(locale, 'Haenyeo Kitchen Lunch', '해녀 식당 점심'),
      category: 'food',
      amountMinor: 96_000,
      date: '2026-11-14',
      paidBy: 'hana',
      notes: bi(locale, 'Table for three at 12:30', '12:30 세 명 예약'),
    },
    {
      id: 'expense-jeju-room',
      title: bi(locale, 'Lounge Meeting Room', '라운지 회의실 대관'),
      category: 'other',
      amountMinor: 120_000,
      date: '2026-11-14',
      paidBy: 'seoyeon',
      notes: bi(locale, 'Projector included', '프로젝터 포함'),
    },
    {
      id: 'expense-jeju-gifts',
      title: bi(locale, 'Tangerine Gift Boxes', '감귤 선물 상자'),
      category: 'shopping',
      amountMinor: 72_000,
      date: '2026-11-15',
      paidBy: 'minjun',
      notes: bi(locale, 'For the team in Seoul', '서울 팀 선물'),
      among: ['hana', 'minjun'],
    },
  ];
}

export function seedTripMoney(data: MemoryTripData, tripId: string, locale: StoryLocaleCode): void {
  data.settings.defaultTripCurrency = 'KRW';
  data.settings.budgetHomeMinor = 1_800_000;
  const made = { containerId: tripId, createdAt: STORY_NOW - 12 * DAY };
  const people = [
    [TRAVELERS.hana, STORY_READER_ID, 'Hana Kim', '김하나', 'Organizer', '총괄'],
    [TRAVELERS.minjun, STORY_MEMBER_MINJUN_ID, 'Minjun Lee', '이민준', 'Logistics', '이동 담당'],
    [
      TRAVELERS.seoyeon,
      STORY_MEMBER_SEOYEON_ID,
      'Seoyeon Park',
      '박서연',
      'Notes & Budget',
      '기록 · 예산',
    ],
  ] as const;
  data.travelers = people.map(([id, userId, nameEn, nameKo, roleEn, roleKo], index) => ({
    ...made,
    id,
    userId,
    name: bi(locale, nameEn, nameKo),
    role: bi(locale, roleEn, roleKo),
    sortOrder: (index + 1) * 10,
    updatedAt: made.createdAt,
  }));
  data.expenses = [...arrivalExpenses(locale), ...laterExpenses(locale)].map(
    ({ date, paidBy, among, ...expense }, index) => ({
      ...expense,
      containerId: tripId,
      currency: 'KRW',
      expenseDate: date,
      paidByTravelerId: TRAVELERS[paidBy],
      splitMode: among ? 'equal_selected' : 'all_active_on_date',
      splits: (among ?? []).map((who) => ({
        travelerId: TRAVELERS[who],
        shareMinor: 0,
        weight: 1,
      })),
      fileIds: [],
      createdAt: STORY_NOW - (9 - index) * DAY,
      updatedAt: STORY_NOW - (9 - index) * DAY,
    }),
  );
}
