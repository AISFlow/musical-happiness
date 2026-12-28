/**
 * Deterministic synthetic Trip (`trip-jeju`): three days of timed stops with coordinates,
 * where to stay, a plan for rain, and what it costs (`seed-trip-money.ts`). The map service
 * is off, so that the route is drawn here and nothing is fetched.
 */
import type { DocNode } from '$lib/editor/schema.ts';
import { spreadOrders } from '$lib/logic/card-places.ts';
import type { TripSectionKind } from '$lib/logic/trip-wire.ts';
import { createBoard, type Container } from '$lib/logic/wire.ts';
import { memberOf } from '$lib/state/memory/backend.ts';
import { emptyTrip } from '$lib/state/memory/trip-rows.ts';
import type { World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  doc,
  heading,
  paragraph,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  STORY_TRIP_ID,
  STORY_TRIP_NOTE_IDS,
  taskList,
  type StoryLocaleCode,
} from './ids.ts';
import { seedTripMoney } from './seed-trip-money.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

interface NoteSpec {
  readonly id: string;
  readonly kind: TripSectionKind;
  readonly dayDate?: string;
  readonly title: string;
  readonly body: DocNode;
}

/** A stop as a traveler writes one: its time, its name, where it is. */
const stop = (time: string, name: string, at: string): DocNode =>
  paragraph(`${time} ${name} (${at})`);

function overviewNote(locale: StoryLocaleCode): NoteSpec {
  return {
    id: STORY_TRIP_NOTE_IDS.overview,
    kind: 'overview',
    title: bi(locale, 'Overview & Packing', '개요 · 준비물'),
    body: doc(
      paragraph(
        bi(
          locale,
          '3-day product planning workshop in Jeju with offline SVG route maps and shared budget.',
          '오프라인 SVG 경로 지도와 공유 예산으로 정리한 2박 3일 제주 제품 기획 워크숍.',
        ),
      ),
      heading(2, bi(locale, 'Where we stay', '숙소')),
      paragraph(
        bi(
          locale,
          'Seogwipo Guesthouse (33.2464, 126.5612)',
          '서귀포 게스트하우스 (33.2464, 126.5612)',
        ),
      ),
      heading(2, bi(locale, 'Packing', '준비물')),
      taskList([
        {
          label: bi(locale, 'Confirm airport shuttle pickup', '공항 셔틀 탑승 확인'),
          checked: true,
        },
        {
          label: bi(locale, 'Pack USB-C adapters & windbreakers', 'USB-C 어댑터와 바람막이 챙기기'),
          checked: true,
        },
        {
          label: bi(locale, 'Print workshop agenda handouts', '워크숍 안건 자료 준비'),
          checked: false,
        },
      ]),
    ),
  };
}

function dayNotes(locale: StoryLocaleCode): NoteSpec[] {
  return [
    {
      id: STORY_TRIP_NOTE_IDS.day1,
      kind: 'day',
      dayDate: '2026-11-13',
      title: bi(locale, 'Day 1 · Arrival & Coastal Kickoff', '1일차 · 도착 및 킥오프'),
      body: doc(
        heading(2, bi(locale, 'Itinerary Stops', '이동 경로')),
        stop(
          '09:30',
          bi(locale, 'Jeju International Airport', '제주국제공항'),
          '33.5066, 126.4929',
        ),
        stop('12:00', bi(locale, 'Aewol Coastal Walk', '애월 해안 산책로'), '33.4628, 126.3106'),
        stop(
          '15:30',
          bi(locale, 'Seogwipo Base Camp', '서귀포 숙소 베이스캠프'),
          '33.2464, 126.5612',
        ),
        stop('18:30', bi(locale, 'Harbor Welcome Dinner', '항구 환영 저녁'), '33.2392, 126.5653'),
        heading(2, bi(locale, 'Day 1 Checklist', '1일차 체크리스트')),
        taskList([
          { label: bi(locale, 'Check in at Seogwipo base', '서귀포 숙소 체크인'), checked: true },
          {
            label: bi(locale, 'Q1 roadmap kickoff session', '1분기 로드맵 킥오프 세션'),
            checked: false,
          },
        ]),
      ),
    },
    {
      id: STORY_TRIP_NOTE_IDS.day2,
      kind: 'day',
      dayDate: '2026-11-14',
      title: bi(locale, 'Day 2 · Architecture Deep Dive', '2일차 · 아키텍처 심화 토론'),
      body: doc(
        stop(
          '10:00',
          bi(locale, 'Seongsan Coastal Trail', '성산 해안 산책로'),
          '33.4581, 126.9425',
        ),
        stop('12:30', bi(locale, 'Haenyeo Kitchen', '해녀 식당'), '33.4320, 126.9270'),
        stop(
          '14:30',
          bi(locale, 'Pyoseon Quiet Lounge', '표선 조용한 라운지'),
          '33.3266, 126.8327',
        ),
        paragraph(
          bi(
            locale,
            'Two hours on sync ordering, then an open review of the roadmap.',
            '동기화 순서를 두 시간 다루고, 이어서 로드맵을 함께 검토한다.',
          ),
        ),
      ),
    },
    {
      id: STORY_TRIP_NOTE_IDS.day3,
      kind: 'day',
      dayDate: '2026-11-15',
      title: bi(locale, 'Day 3 · Wrap-up & Flight Home', '3일차 · 마무리 및 귀가'),
      body: doc(
        stop('09:00', bi(locale, 'Bijarim Forest Walk', '비자림 숲길'), '33.4910, 126.8110'),
        stop('11:30', bi(locale, 'Dongmun Market', '동문시장'), '33.5121, 126.5280'),
        stop(
          '14:00',
          bi(locale, 'Jeju International Airport', '제주국제공항'),
          '33.5066, 126.4929',
        ),
      ),
    },
  ];
}

function planBNote(locale: StoryLocaleCode): NoteSpec {
  return {
    id: STORY_TRIP_NOTE_IDS.planB,
    kind: 'plan_b',
    title: bi(locale, 'Plan B · Rainy Day Cafes', '우천 대안 · 실내 카페'),
    body: doc(
      paragraph(
        bi(
          locale,
          'Seogwipo Roastery Cafe (33.2498, 126.5635) — quiet tables with outlets if wind advisory hits.',
          '서귀포 로스터리 카페 (33.2498, 126.5635) — 강풍 특보 시 콘센트가 있는 조용한 실내 대안.',
        ),
      ),
    ),
  };
}

function seedTripNotes(world: World, tripId: string, locale: StoryLocaleCode): void {
  const notes = [overviewNote(locale), ...dayNotes(locale), planBNote(locale)];
  const orders = spreadOrders(notes.length);
  for (const [index, { id, kind, dayDate, title, body }] of notes.entries()) {
    world.blocks.set(id, {
      id,
      type: 'page',
      containerId: tripId,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title,
      fields: { order: orders[index], tripSectionKind: kind, ...(dayDate ? { dayDate } : {}) },
      body,
      createdAt: STORY_NOW - 12 * DAY + index * 1000,
      updatedAt: STORY_NOW - (index + 1) * HOUR,
    });
  }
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
  data.settings.allowExternalGeo = false;
  seedTripMoney(data, trip.id, locale);
  world.trips.set(trip.id, data);
  seedTripNotes(world, trip.id, locale);
}
