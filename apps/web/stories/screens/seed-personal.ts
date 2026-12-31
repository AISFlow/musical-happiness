/**
 * Deterministic synthetic personal space, 3-Year Diary, unread notifications,
 * personal time entries, and async domain seeding (daily routines & FSRS deck).
 * 100% fictional data only.
 */
import { createBoard, type Container } from '$lib/logic/wire.ts';
import type { CreateFsrsCardRequest, FsrsCardView } from '$lib/state/fsrs-types.ts';
import type { MemoryBackend } from '$lib/state/memory/backend.ts';
import { memberOf } from '$lib/state/memory/backend.ts';
import type { StoredBlock, World } from '$lib/state/memory/world.ts';
import type { CreateRoutineRequest, RoutineView } from '$lib/state/routine-types.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  doc,
  paragraph,
  STORY_BOARD_ID,
  STORY_CARD_IDS,
  STORY_COURSE_ID,
  STORY_COURSE_NODE_IDS,
  STORY_DIARY_ID,
  STORY_MEETING_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_PERSONAL_WS_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  type StoryLocaleCode,
} from './ids.ts';
import { seedRoutineHistory, seedStudiedCards, type StoryWorld } from './seed-history.ts';
import { sealJournalEntries } from './seed-journal.ts';

const MINUTE = 60_000;
const HOUR = 3_600_000;
const DAY = 86_400_000;

export interface PersonalSeedOptions {
  readonly locale: StoryLocaleCode;
  readonly personalLocked?: boolean;
  /** Whether `2026-11-13` already has an entry in the 3-Year Diary (set false on Today Hub to show write prompt). */
  readonly diaryWrittenToday?: boolean;
}

interface DiarySeedEntry {
  readonly id: string;
  readonly date: string;
  readonly mood: 'great' | 'good' | 'okay' | 'bad' | 'awful';
  readonly weather: string;
  readonly place: string;
  readonly text: string;
  readonly at: number;
}

function buildDiaryEntries(locale: StoryLocaleCode, diaryWrittenToday: boolean): DiarySeedEntry[] {
  const entries: DiarySeedEntry[] = [
    {
      id: 'diary-entry-2024-11-13',
      date: '2024-11-13',
      mood: 'good',
      weather: bi(locale, 'Crisp autumn sun', '맑고 선선한 가을'),
      place: bi(locale, 'Seoul', '서울'),
      text: bi(
        locale,
        'Sketched the first calm note-taking layout on paper over morning pour-over coffee.',
        '아침 드립 커피를 마시며 차분한 노트 레이아웃의 첫 스케치를 종이에 그렸다.',
      ),
      at: Date.UTC(2024, 10, 13, 12),
    },
    {
      id: 'diary-entry-2025-11-13',
      date: '2025-11-13',
      mood: 'great',
      weather: bi(locale, 'Partly cloudy', '구름 조금'),
      place: bi(locale, 'Busan', '부산'),
      text: bi(
        locale,
        'Walked along the harbor after wrapping up the prototype calendar view.',
        '프로토타입 캘린더 뷰를 마무리하고 항구 산책로를 걸었다.',
      ),
      at: Date.UTC(2025, 10, 13, 12),
    },
    {
      id: 'diary-entry-2026-11-11',
      date: '2026-11-11',
      mood: 'good',
      weather: bi(locale, 'Clear sky', '맑음'),
      place: bi(locale, 'Seoul', '서울'),
      text: bi(
        locale,
        'Tidied study notes and reviewed two tricky borrow checker snippets.',
        '학습 노트를 정리하고 까다로운 빌림 검사기 예제 두 개를 복습했다.',
      ),
      at: STORY_NOW - 2 * DAY,
    },
    {
      id: 'diary-entry-2026-11-12',
      date: '2026-11-12',
      mood: 'great',
      weather: bi(locale, 'Breezy', '선선한 바람'),
      place: bi(locale, 'Seoul', '서울'),
      text: bi(
        locale,
        'Great pair session polishing responsive spacing for small mobile screens.',
        '작은 모바일 화면의 반응형 여백을 다듬는 즐거운 페어 세션이었다.',
      ),
      at: STORY_NOW - DAY,
    },
  ];
  if (diaryWrittenToday) {
    entries.push({
      id: 'diary-entry-2026-11-13',
      date: '2026-11-13',
      mood: 'great',
      weather: bi(locale, 'Sunny 14°C', '맑음 14°C'),
      place: bi(locale, 'Jeju', '제주'),
      text: bi(
        locale,
        'Reading entries from 2024 and 2025 side by side makes steady progress feel tangible.',
        '2024년과 2025년 같은 날의 기록을 나란히 읽으니 꾸준한 성장이 실감 난다.',
      ),
      at: STORY_NOW - HOUR,
    });
  }
  return entries;
}

function seedPersonalDiary(world: World, options: PersonalSeedOptions): void {
  const { locale, diaryWrittenToday = true } = options;
  const diary: Container = {
    ...createBoard(),
    id: STORY_DIARY_ID,
    workspaceId: STORY_PERSONAL_WS_ID,
    kind: 'diary',
    createdBy: STORY_READER_ID,
    modifiedBy: STORY_READER_ID,
    visibility: 'private',
    minimumRole: 'admin',
    title: bi(locale, '3-Year Reflection Diary', '3년 회고 일기'),
    description: '',
    icon: '📓',
    cardProperties: [],
    createdAt: STORY_NOW - 750 * DAY,
    updatedAt: STORY_NOW - HOUR,
  };
  world.containers.set(diary.id, diary);
  world.members.set(diary.id, [memberOf(diary.id, STORY_READER_ID, 'admin')]);

  for (const item of buildDiaryEntries(locale, diaryWrittenToday)) {
    const block: StoredBlock = {
      id: item.id,
      type: 'entry',
      containerId: STORY_DIARY_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: item.date,
      fields: { date: item.date, mood: item.mood, weather: item.weather, place: item.place },
      body: doc(paragraph(item.text)),
      bodyUpdatedAt: item.at,
      createdAt: item.at,
      updatedAt: item.at,
    };
    world.blocks.set(block.id, block);
  }
}

function seedNotificationsAndTime(world: World, locale: StoryLocaleCode): void {
  world.notifications.set(STORY_READER_ID, [
    {
      id: 'notif-comment-1',
      recipientId: STORY_READER_ID,
      kind: 'comment',
      blockId: STORY_CARD_IDS.releaseChecklist,
      containerId: STORY_BOARD_ID,
      commentId: 'comment-roadmap-1',
      actorId: STORY_MEMBER_MINJUN_ID,
      doers: [STORY_MEMBER_MINJUN_ID],
      times: 1,
      createdAt: STORY_NOW - 2 * HOUR,
      updatedAt: STORY_NOW - 2 * HOUR,
      readAt: 0,
    },
    {
      id: 'notif-meeting-1',
      recipientId: STORY_READER_ID,
      kind: 'meeting_upcoming',
      blockId: STORY_MEETING_ID,
      containerId: STORY_COURSE_ID,
      commentId: '',
      actorId: '',
      doers: [],
      times: 1,
      createdAt: STORY_NOW - 30 * MINUTE,
      updatedAt: STORY_NOW - 30 * MINUTE,
      readAt: 0,
    },
  ]);

  world.timeEntries.set(STORY_READER_ID, [
    {
      id: 'time-entry-active',
      workspaceId: STORY_TEAM_WS_ID,
      containerId: STORY_BOARD_ID,
      blockId: STORY_CARD_IDS.releaseChecklist,
      targetKind: 'card',
      targetTitle: bi(locale, 'Finalize Q4 release checklist', '4분기 출시 체크리스트 최종 점검'),
      kind: 'work',
      startedAt: STORY_NOW - 42 * MINUTE,
      endedAt: null,
      note: bi(locale, 'Inspecting 6-viewport responsive polish', '6-뷰포트 반응형 마감 점검'),
      createdAt: STORY_NOW - 42 * MINUTE,
      updatedAt: STORY_NOW - 42 * MINUTE,
    },
    {
      id: 'time-entry-study',
      workspaceId: STORY_TEAM_WS_ID,
      containerId: STORY_COURSE_ID,
      blockId: STORY_COURSE_NODE_IDS.unitTokio,
      targetKind: 'unit',
      targetTitle: bi(locale, 'Cancellation safety in Tokio tasks', 'Tokio 태스크의 취소 안전성'),
      kind: 'study',
      startedAt: STORY_NOW - 3 * HOUR,
      endedAt: STORY_NOW - 2 * HOUR,
      note: bi(locale, 'Reviewed select! cancellation examples', 'select! 취소 예제 복습'),
      createdAt: STORY_NOW - 3 * HOUR,
      updatedAt: STORY_NOW - 2 * HOUR,
    },
    {
      id: 'time-entry-lecture',
      workspaceId: STORY_TEAM_WS_ID,
      containerId: STORY_COURSE_ID,
      blockId: STORY_COURSE_NODE_IDS.unitSqlx,
      targetKind: 'unit',
      targetTitle: bi(locale, 'Transactional RLS queries with SQLx', 'SQLx 트랜잭션과 RLS 쿼리'),
      kind: 'lecture',
      startedAt: STORY_NOW - 4 * HOUR - 30 * MINUTE,
      endedAt: STORY_NOW - 3 * HOUR - 45 * MINUTE,
      note: bi(locale, 'Watched SQLx transaction walkthrough', 'SQLx 트랜잭션 강의 시청'),
      createdAt: STORY_NOW - 4 * HOUR - 30 * MINUTE,
      updatedAt: STORY_NOW - 3 * HOUR - 45 * MINUTE,
    },
    {
      id: 'time-entry-yesterday',
      workspaceId: STORY_TEAM_WS_ID,
      containerId: STORY_BOARD_ID,
      blockId: STORY_CARD_IDS.mobileDrawer,
      targetKind: 'card',
      targetTitle: bi(
        locale,
        'Refine landscape phone header spacing',
        '가로 모드 모바일 상단 바 간격 조정',
      ),
      kind: 'work',
      startedAt: STORY_NOW - DAY - 2 * HOUR,
      endedAt: STORY_NOW - DAY - 35 * MINUTE,
      note: bi(locale, 'Verified 844×390 top bar wrap rules', '844×390 상단 바 줄바꿈 규칙 확인'),
      createdAt: STORY_NOW - DAY - 2 * HOUR,
      updatedAt: STORY_NOW - DAY - 35 * MINUTE,
    },
  ]);
}

export function seedPersonalAndActivity(world: World, options: PersonalSeedOptions): void {
  const { locale, personalLocked = false } = options;

  world.ownSpaces.set(STORY_READER_ID, {
    id: STORY_PERSONAL_WS_ID,
    title: '',
    kind: 'personal',
    ...(personalLocked ? { passwordRequired: true } : {}),
  });
  world.passwords.set(STORY_READER_ID, 'story-pass-1234');

  seedPersonalDiary(world, options);
  seedNotificationsAndTime(world, locale);
}

async function seedStoryRoutines(
  world: StoryWorld,
  backend: MemoryBackend,
  locale: StoryLocaleCode,
): Promise<void> {
  const minjun = backend.as(STORY_MEMBER_MINJUN_ID);
  minjun.latency = 0;
  const seoyeon = backend.as(STORY_MEMBER_SEOYEON_ID);
  seoyeon.latency = 0;
  const [routinesApi, minjunRoutines, seoyeonRoutines] = await Promise.all([
    backend.routines(),
    minjun.routines(),
    seoyeon.routines(),
  ]);

  // Made before the first day that is kept of them.
  const make = (input: CreateRoutineRequest): Promise<RoutineView> =>
    world.onDayBefore(90, () => routinesApi.create(STORY_TEAM_WS_ID, input));
  const focusHabit = await make({
    title: bi(locale, 'Morning Deep Work', '오전 딥워크'),
    icon: '🎯',
    color: 'green',
    kind: 'check',
    targetDaysPerWeek: 5,
  });
  const readingMetric = await make({
    title: bi(locale, 'Technical Reading', '기술 문서 읽기'),
    icon: '📖',
    color: 'blue',
    kind: 'metric',
    unit: bi(locale, 'min', '분'),
    targetValue: 30,
    targetDaysPerWeek: 5,
  });
  const weeklyReview = await make({
    title: bi(locale, 'Weekly Design Critique', '주간 디자인 점검'),
    icon: '✨',
    color: 'violet',
    kind: 'check',
    targetDaysPerWeek: 3,
  });

  const workdays = [0, 1, 2, 3, 4];
  await seedRoutineHistory(world, backend, [
    { routineId: focusHabit.id, weekdays: workdays, missedEvery: 9, valueOf: () => 1 },
    {
      routineId: readingMetric.id,
      weekdays: workdays,
      missedEvery: 7,
      valueOf: (daysAgo) => 22 + ((daysAgo * 7) % 26),
    },
    { routineId: weeklyReview.id, weekdays: [0, 2, 4], missedEvery: 11, valueOf: () => 1 },
  ]);

  // Seed recent days for streaks, today check-ins, and multi-member team rows.
  for (const date of [
    '2026-11-08',
    '2026-11-09',
    '2026-11-10',
    '2026-11-11',
    '2026-11-12',
    '2026-11-13',
  ]) {
    await routinesApi.putLog(STORY_TEAM_WS_ID, focusHabit.id, date, { value: 1 });
  }
  for (const date of ['2026-11-09', '2026-11-10', '2026-11-11', '2026-11-13']) {
    await minjunRoutines.putLog(STORY_TEAM_WS_ID, focusHabit.id, date, { value: 1 });
  }
  for (const date of ['2026-11-08', '2026-11-10', '2026-11-12', '2026-11-13']) {
    await seoyeonRoutines.putLog(STORY_TEAM_WS_ID, focusHabit.id, date, { value: 1 });
  }
  for (const date of ['2026-11-09', '2026-11-10', '2026-11-11', '2026-11-12']) {
    await routinesApi.putLog(STORY_TEAM_WS_ID, readingMetric.id, date, { value: 35 });
  }
  await routinesApi.putLog(STORY_TEAM_WS_ID, readingMetric.id, '2026-11-13', { value: 15 });
  for (const date of ['2026-11-10', '2026-11-12', '2026-11-13']) {
    await minjunRoutines.putLog(STORY_TEAM_WS_ID, readingMetric.id, date, { value: 40 });
  }
  for (const date of ['2026-11-09', '2026-11-11', '2026-11-13']) {
    await routinesApi.putLog(STORY_TEAM_WS_ID, weeklyReview.id, date, { value: 1 });
    await seoyeonRoutines.putLog(STORY_TEAM_WS_ID, weeklyReview.id, date, { value: 1 });
  }
}

/** Seeds WeakMap-backed memory domains (routines & FSRS flashcards) deterministically. */
export async function seedStoryAsyncDomains(
  world: StoryWorld,
  backend: MemoryBackend,
  locale: StoryLocaleCode,
): Promise<void> {
  const [fsrsApi, appearancesApi] = await Promise.all([backend.fsrs(), backend.pageAppearances()]);

  await appearancesApi.put(STORY_TEAM_WS_ID, 'block', STORY_CARD_IDS.releaseChecklist, {
    coverKind: 'gradient',
    coverPreset: 'ocean',
  });

  await seedStoryRoutines(world, backend, locale);
  await seedStudiedCards(world, backend, locale);
  await sealJournalEntries(world, backend, locale);

  // Seed due personal FSRS flashcards linked to the course units, new since the day before.
  const make = (card: CreateFsrsCardRequest): Promise<FsrsCardView> =>
    world.onDayBefore(1, () => fsrsApi.createCard(STORY_TEAM_WS_ID, card));
  await make({
    deckContainerId: STORY_COURSE_ID,
    cardKind: 'qa',
    front: bi(
      locale,
      'When is a Tokio `select!` branch cancellation-safe?',
      'Tokio `select!` 분기가 취소 안전(cancellation-safe)한 조건은 무엇인가요?',
    ),
    back: bi(
      locale,
      'When dropping the future before completion loses no partially read data or ownership state.',
      '완료 전에 Future가 드롭되더라도 부분적으로 읽은 데이터나 상태가 유실되지 않을 때입니다.',
    ),
    tags: ['rust', 'async'],
    source: {
      kind: 'unit',
      containerId: STORY_COURSE_ID,
      targetId: STORY_COURSE_NODE_IDS.unitTokio,
    },
  });
  await make({
    deckContainerId: STORY_COURSE_ID,
    cardKind: 'cloze',
    front: bi(
      locale,
      'In Rust, {{c1::RefCell<T>}} enforces borrowing rules dynamically at runtime for single-threaded interior mutability.',
      'Rust에서 {{c1::RefCell<T>}}은 단일 스레드 내부 가변성의 빌림 규칙을 런타임에 검사합니다.',
    ),
    tags: ['rust', 'ownership'],
    source: {
      kind: 'unit',
      containerId: STORY_COURSE_ID,
      targetId: STORY_COURSE_NODE_IDS.unitBorrowing,
    },
  });
}
