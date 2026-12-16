/**
 * Deterministic synthetic Journal (`journal-log`) and Trip (`trip-jeju`)
 * containers with offline-only geo settings for assembled FVOCI screen stories.
 */
import { spreadOrders } from '$lib/logic/card-places.ts';
import { createBoard, type Container } from '$lib/logic/wire.ts';
import { memberOf } from '$lib/state/memory/backend.ts';
import { emptyTrip } from '$lib/state/memory/trip-rows.ts';
import type { StoredBlock, World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  bulletList,
  codeBlock,
  doc,
  heading,
  paragraph,
  STORY_CARD_IDS,
  STORY_JOURNAL_ENTRY_IDS,
  STORY_JOURNAL_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  STORY_TRIP_ID,
  STORY_TRIP_NOTE_IDS,
  STORY_WIKI_PAGE_IDS,
  taskList,
  text,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

function todayJournalBody(locale: StoryLocaleCode): ReturnType<typeof doc> {
  return doc(
    heading(2, bi(locale, 'Highlights', '주요 변경 사항')),
    paragraph(
      bi(
        locale,
        'Assembled full-screen stories now render the real WorkspaceShellHost offline with deterministic time.',
        '완전 조립형 화면 스토리가 고정 시각과 오프라인 데이터로 실제 WorkspaceShellHost를 렌더링합니다.',
      ),
    ),
    bulletList([
      bi(
        locale,
        'Verified all 6 viewports from 390×844 to 1920×1080',
        '390×844부터 1920×1080까지 6개 뷰포트 검증',
      ),
      bi(
        locale,
        'Confirmed zero external network requests in offline maps',
        '오프라인 지도에서 외부 네트워크 요청 0건 확인',
      ),
    ]),
    codeBlock('sh', 'pnpm --filter web run storybook:site'),
    {
      type: 'paragraph',
      content: [
        text(bi(locale, 'Linked work: ', '연관 작업: ')),
        { type: 'reference', attrs: { id: STORY_CARD_IDS.releaseChecklist } },
        text(' · '),
        { type: 'reference', attrs: { id: STORY_WIKI_PAGE_IDS.overview } },
      ],
    },
  );
}

function buildJournalEntries(locale: StoryLocaleCode): StoredBlock[] {
  return [
    {
      id: STORY_JOURNAL_ENTRY_IDS.today,
      type: 'journal_entry',
      containerId: STORY_JOURNAL_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Six-viewport Storybook harness landed', '6-뷰포트 스토리북 하네스 구축'),
      fields: { recordedAt: STORY_NOW - 2 * HOUR, tags: ['storybook', 'responsive'] },
      body: todayJournalBody(locale),
      createdAt: STORY_NOW - 2 * HOUR,
      updatedAt: STORY_NOW - HOUR,
    },
    {
      id: STORY_JOURNAL_ENTRY_IDS.yesterday,
      type: 'journal_entry',
      containerId: STORY_JOURNAL_ID,
      parentId: '',
      createdBy: STORY_MEMBER_MINJUN_ID,
      modifiedBy: STORY_MEMBER_MINJUN_ID,
      title: bi(locale, 'Tightened container query thresholds', '컨테이너 쿼리 분기점 정렬'),
      fields: { recordedAt: STORY_NOW - DAY, tags: ['layout', 'css'] },
      body: doc(
        paragraph(
          bi(
            locale,
            'Verified 90rem two-column transition for Today Hub and pane header controls.',
            '90rem 기준 오늘 허브 2열 전환과 패널 헤더 컨트롤을 검증했습니다.',
          ),
        ),
      ),
      createdAt: STORY_NOW - DAY,
      updatedAt: STORY_NOW - DAY,
    },
    {
      id: STORY_JOURNAL_ENTRY_IDS.earlier,
      type: 'journal_entry',
      containerId: STORY_JOURNAL_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Zero-network preview checklist', '무네트워크 프리뷰 점검 목록'),
      fields: { recordedAt: STORY_NOW - 3 * DAY, tags: ['testing'] },
      body: doc(
        paragraph(
          bi(
            locale,
            'Disabled external geo tile lookups and cross-tab channels inside static preview worlds.',
            '정적 프리뷰 월드에서 외부 지도 타일 요청과 탭 간 채널을 비활성화했습니다.',
          ),
        ),
      ),
      createdAt: STORY_NOW - 3 * DAY,
      updatedAt: STORY_NOW - 3 * DAY,
    },
    {
      id: STORY_JOURNAL_ENTRY_IDS.sprintStart,
      type: 'journal_entry',
      containerId: STORY_JOURNAL_ID,
      parentId: '',
      createdBy: STORY_MEMBER_SEOYEON_ID,
      modifiedBy: STORY_MEMBER_SEOYEON_ID,
      title: bi(locale, 'Q4 visual token freeze', '4분기 시각 토큰 동결'),
      fields: { recordedAt: STORY_NOW - 5 * DAY, tags: ['design', 'a11y'] },
      body: doc(
        paragraph(
          bi(
            locale,
            'Finalized dark surface elevation steps and high-contrast option badges.',
            '다크 서피스 단계와 고대비 옵션 배지를 최종 확정했습니다.',
          ),
        ),
      ),
      createdAt: STORY_NOW - 5 * DAY,
      updatedAt: STORY_NOW - 5 * DAY,
    },
  ];
}

export function seedTeamJournal(world: World, locale: StoryLocaleCode): void {
  const journal: Container = {
    ...createBoard(),
    id: STORY_JOURNAL_ID,
    workspaceId: STORY_TEAM_WS_ID,
    kind: 'journal',
    createdBy: STORY_READER_ID,
    modifiedBy: STORY_READER_ID,
    visibility: 'open',
    minimumRole: 'editor',
    title: bi(locale, 'Product Dev Log', '제품 개발 로그'),
    description: bi(
      locale,
      'Chronological engineering notes and weekly architecture decisions.',
      '시간순 개발 기록 및 주간 아키텍처 결정 로그.',
    ),
    icon: '📝',
    showDescription: false,
    cardProperties: [],
    createdAt: STORY_NOW - 14 * DAY,
    updatedAt: STORY_NOW - HOUR,
  };
  world.containers.set(journal.id, journal);
  world.members.set(journal.id, [
    memberOf(journal.id, STORY_READER_ID, 'admin'),
    memberOf(journal.id, STORY_MEMBER_MINJUN_ID, 'editor'),
  ]);

  for (const entry of buildJournalEntries(locale)) world.blocks.set(entry.id, entry);
}

function seedTripExpensesAndTravelers(
  data: ReturnType<typeof emptyTrip>,
  tripId: string,
  locale: StoryLocaleCode,
): void {
  data.settings.allowExternalGeo = false;
  data.settings.defaultTripCurrency = 'KRW';
  data.settings.budgetHomeMinor = 1_800_000;
  data.travelers = [
    {
      id: 'traveler-hana',
      containerId: tripId,
      name: bi(locale, 'Hana Kim', '김하나'),
      role: bi(locale, 'Organizer', '총괄'),
      userId: STORY_READER_ID,
      sortOrder: 10,
      createdAt: STORY_NOW - 12 * DAY,
      updatedAt: STORY_NOW - 12 * DAY,
    },
    {
      id: 'traveler-minjun',
      containerId: tripId,
      name: bi(locale, 'Minjun Lee', '이민준'),
      role: bi(locale, 'Logistics', '이동 담당'),
      userId: STORY_MEMBER_MINJUN_ID,
      sortOrder: 20,
      createdAt: STORY_NOW - 12 * DAY,
      updatedAt: STORY_NOW - 12 * DAY,
    },
    {
      id: 'traveler-seoyeon',
      containerId: tripId,
      name: bi(locale, 'Seoyeon Park', '박서연'),
      role: bi(locale, 'Notes & Budget', '기록 · 예산'),
      userId: STORY_MEMBER_SEOYEON_ID,
      sortOrder: 30,
      createdAt: STORY_NOW - 12 * DAY,
      updatedAt: STORY_NOW - 12 * DAY,
    },
  ];
  data.expenses = [
    {
      id: 'expense-jeju-stay',
      containerId: tripId,
      title: bi(locale, 'Seogwipo Guesthouse', '서귀포 숙소 예약'),
      category: 'lodging',
      amountMinor: 640_000,
      currency: 'KRW',
      expenseDate: '2026-11-13',
      paidByTravelerId: 'traveler-hana',
      splitMode: 'all_active_on_date',
      notes: bi(locale, '2 nights confirmed', '2박 확정'),
      fileIds: [],
      splits: [],
      createdAt: STORY_NOW - 5 * DAY,
      updatedAt: STORY_NOW - 5 * DAY,
    },
    {
      id: 'expense-jeju-van',
      containerId: tripId,
      title: bi(locale, 'EV Van Rental (3 days)', '전기 밴 대여 (3일)'),
      category: 'transport',
      amountMinor: 240_000,
      currency: 'KRW',
      expenseDate: '2026-11-13',
      paidByTravelerId: 'traveler-minjun',
      splitMode: 'all_active_on_date',
      notes: bi(locale, 'Pickup at airport gate 4', '공항 4번 게이트 인수'),
      fileIds: [],
      splits: [],
      createdAt: STORY_NOW - 4 * DAY,
      updatedAt: STORY_NOW - 4 * DAY,
    },
    {
      id: 'expense-jeju-dinner',
      containerId: tripId,
      title: bi(locale, 'Day 1 Welcome Dinner', '1일차 환영 저녁 식사'),
      category: 'food',
      amountMinor: 165_000,
      currency: 'KRW',
      expenseDate: '2026-11-13',
      paidByTravelerId: 'traveler-seoyeon',
      splitMode: 'all_active_on_date',
      notes: bi(locale, 'Local seafood set', '제주 해산물 정식'),
      fileIds: [],
      splits: [],
      createdAt: STORY_NOW - HOUR,
      updatedAt: STORY_NOW - HOUR,
    },
  ];
}

function buildTripOpeningNotes(
  tripId: string,
  locale: StoryLocaleCode,
  noteOrders: readonly string[],
): StoredBlock[] {
  return [
    {
      id: STORY_TRIP_NOTE_IDS.overview,
      type: 'page',
      containerId: tripId,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Overview & Packing', '개요 · 준비물'),
      fields: { order: noteOrders[0], tripSectionKind: 'overview' },
      body: doc(
        paragraph(
          bi(
            locale,
            '3-day product planning workshop in Jeju with offline SVG route maps and shared budget.',
            '오프라인 SVG 경로 지도와 공유 예산으로 정리한 2박 3일 제주 제품 기획 워크숍.',
          ),
        ),
        taskList([
          {
            label: bi(locale, 'Confirm airport shuttle pickup', '공항 셔틀 탑승 확인'),
            checked: true,
          },
          {
            label: bi(
              locale,
              'Pack USB-C adapters & windbreakers',
              'USB-C 어댑터와 바람막이 챙기기',
            ),
            checked: true,
          },
          {
            label: bi(locale, 'Print workshop agenda handouts', '워크숍 안건 자료 준비'),
            checked: false,
          },
        ]),
      ),
      createdAt: STORY_NOW - 12 * DAY,
      updatedAt: STORY_NOW - 2 * HOUR,
    },
    {
      id: STORY_TRIP_NOTE_IDS.day1,
      type: 'page',
      containerId: tripId,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Day 1 · Arrival & Coastal Kickoff', '1일차 · 도착 및 킥오프'),
      fields: { order: noteOrders[1], tripSectionKind: 'day', dayDate: '2026-11-13' },
      body: doc(
        heading(2, bi(locale, 'Itinerary Stops', '이동 경로')),
        paragraph(
          bi(
            locale,
            '09:30 Jeju International Airport (33.5066, 126.4929)',
            '09:30 제주국제공항 (33.5066, 126.4929)',
          ),
        ),
        paragraph(
          bi(
            locale,
            '12:00 Aewol Coastal Walk (33.4628, 126.3106)',
            '12:00 애월 해안 산책로 (33.4628, 126.3106)',
          ),
        ),
        paragraph(
          bi(
            locale,
            '15:30 Seogwipo Base Camp (33.2464, 126.5612)',
            '15:30 서귀포 숙소 베이스캠프 (33.2464, 126.5612)',
          ),
        ),
        heading(2, bi(locale, 'Day 1 Checklist', '1일차 체크리스트')),
        taskList([
          { label: bi(locale, 'Check in at Seogwipo base', '서귀포 숙소 체크인'), checked: true },
          {
            label: bi(locale, 'Q1 roadmap kickoff session', '1분기 로드맵 킥오프 세션'),
            checked: false,
          },
        ]),
      ),
      createdAt: STORY_NOW - 12 * DAY + 1000,
      updatedAt: STORY_NOW - HOUR,
    },
  ];
}

function buildTripLaterNotes(
  tripId: string,
  locale: StoryLocaleCode,
  noteOrders: readonly string[],
): StoredBlock[] {
  return [
    {
      id: STORY_TRIP_NOTE_IDS.day2,
      type: 'page',
      containerId: tripId,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Day 2 · Architecture Deep Dive', '2일차 · 아키텍처 심화 토론'),
      fields: { order: noteOrders[2], tripSectionKind: 'day', dayDate: '2026-11-14' },
      body: doc(
        paragraph(
          bi(
            locale,
            '10:00 Seongsan Coastal Trail (33.4581, 126.9425)',
            '10:00 성산 해안 산책로 (33.4581, 126.9425)',
          ),
        ),
        paragraph(
          bi(
            locale,
            '14:30 Pyoseon Quiet Lounge (33.3266, 126.8327)',
            '14:30 표선 조용한 라운지 (33.3266, 126.8327)',
          ),
        ),
      ),
      createdAt: STORY_NOW - 12 * DAY + 2000,
      updatedAt: STORY_NOW - DAY,
    },
    {
      id: STORY_TRIP_NOTE_IDS.planB,
      type: 'page',
      containerId: tripId,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Plan B · Rainy Day Cafes', '우천 대안 · 실내 카페'),
      fields: { order: noteOrders[3], tripSectionKind: 'plan_b' },
      body: doc(
        paragraph(
          bi(
            locale,
            'Seogwipo Roastery Cafe (33.2498, 126.5635) — quiet tables with outlets if wind advisory hits.',
            '서귀포 로스터리 카페 (33.2498, 126.5635) — 강풍 특보 시 콘센트가 있는 조용한 실내 대안.',
          ),
        ),
      ),
      createdAt: STORY_NOW - 12 * DAY + 3000,
      updatedAt: STORY_NOW - DAY,
    },
  ];
}

function buildJejuTripNotes(tripId: string, locale: StoryLocaleCode): StoredBlock[] {
  const noteOrders = spreadOrders(4);
  return [
    ...buildTripOpeningNotes(tripId, locale, noteOrders),
    ...buildTripLaterNotes(tripId, locale, noteOrders),
  ];
}

export function seedJejuTrip(world: World, locale: StoryLocaleCode): void {
  const trip: Container = {
    ...createBoard(),
    id: STORY_TRIP_ID,
    workspaceId: STORY_TEAM_WS_ID,
    kind: 'trip',
    createdBy: STORY_READER_ID,
    modifiedBy: STORY_READER_ID,
    visibility: 'open',
    minimumRole: 'editor',
    title: bi(locale, 'Jeju Team Workshop', '제주 팀 워크숍'),
    description: bi(
      locale,
      'Autumn off-site itinerary, shared meals, and coastal walk plan.',
      '가을 오프사이트 일정, 팀 식사 및 해안 산책 계획.',
    ),
    icon: '🍊',
    showDescription: true,
    cardProperties: [],
    createdAt: STORY_NOW - 12 * DAY,
    updatedAt: STORY_NOW - 2 * HOUR,
  };
  world.containers.set(trip.id, trip);
  world.members.set(trip.id, [
    memberOf(trip.id, STORY_READER_ID, 'admin'),
    memberOf(trip.id, STORY_MEMBER_MINJUN_ID, 'editor'),
    memberOf(trip.id, STORY_MEMBER_SEOYEON_ID, 'editor'),
  ]);

  // Keep allowExternalGeo disabled and world.tripGeo unset so ZERO map tile fetches fire.
  const data = emptyTrip(trip.id, STORY_NOW - 12 * DAY, false, {
    startDate: '2026-11-13',
    endDate: '2026-11-15',
  });
  seedTripExpensesAndTravelers(data, trip.id, locale);
  world.trips.set(trip.id, data);

  for (const note of buildJejuTripNotes(trip.id, locale)) world.blocks.set(note.id, note);
}
