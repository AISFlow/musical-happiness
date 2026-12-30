/**
 * Deterministic synthetic Rust study course (`course-rust`) with chapters,
 * units, completion progress, spaced-repetition reviews, schedule, and an
 * upcoming live meeting.
 */
import { spreadOrders } from '$lib/logic/card-places.ts';
import { createBoard, type Container } from '$lib/logic/wire.ts';
import { memberOf } from '$lib/state/memory/backend.ts';
import type { StoredBlock, World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  callout,
  codeBlock,
  doc,
  heading,
  paragraph,
  STORY_COURSE_ID,
  STORY_COURSE_NODE_IDS,
  STORY_MEETING_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  STORY_WIKI_PAGE_IDS,
  taskList,
  text,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

function tokioUnitBody(locale: StoryLocaleCode): ReturnType<typeof doc> {
  return doc(
    heading(2, bi(locale, 'Auditing select! Branches', 'select! 분기 점검')),
    paragraph(
      bi(
        locale,
        'Audit select! branches and bounded channels so half-finished operations never drop state.',
        'select! 분기와 유계 채널을 점검해 중단된 작업이 상태를 잃지 않도록 설계합니다.',
      ),
    ),
    callout(
      'tip',
      paragraph(
        bi(
          locale,
          'Prefer `tokio::select!` only over cancellation-safe futures, or move stateful streams outside the loop.',
          '취소 안전한 Future에서만 `tokio::select!`를 사용하고, 상태를 가진 스트림은 루프 바깥에 보관하세요.',
        ),
      ),
    ),
    codeBlock(
      'rust',
      'tokio::select! {\n    Some(msg) = rx.recv() => handle(msg).await,\n    _ = shutdown.cancelled() => break,\n}',
    ),
    heading(2, bi(locale, 'Practice Checklist', '실습 체크리스트')),
    taskList([
      {
        label: bi(locale, 'Verify recv() cancellation safety', 'recv() 취소 안전성 확인'),
        checked: true,
      },
      {
        label: bi(
          locale,
          'Replace buffered read_exact inside select!',
          'select! 내부 버퍼 read_exact 교체',
        ),
        checked: false,
      },
    ]),
    {
      type: 'paragraph',
      content: [
        text(bi(locale, 'See also: ', '관련 문서: ')),
        { type: 'reference', attrs: { id: STORY_WIKI_PAGE_IDS.architecture } },
      ],
    },
  );
}

function ownershipChapterNodes(
  locale: StoryLocaleCode,
  chapterOrder: string,
  unitOrders: readonly string[],
): StoredBlock[] {
  return [
    {
      id: STORY_COURSE_NODE_IDS.chOwnership,
      type: 'chapter',
      containerId: STORY_COURSE_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Chapter 1. Ownership & Lifetimes', '1장. 소유권과 라이프타임'),
      fields: { order: chapterOrder },
      body: null,
      createdAt: STORY_NOW - 21 * DAY,
      updatedAt: STORY_NOW - 21 * DAY,
    },
    {
      id: STORY_COURSE_NODE_IDS.unitBorrowing,
      type: 'unit',
      containerId: STORY_COURSE_ID,
      parentId: STORY_COURSE_NODE_IDS.chOwnership,
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Borrow checker & interior mutability', '빌림 검사기와 내부 가변성'),
      fields: {
        order: unitOrders[0],
        amount: 24,
        amountUnit: 'pages',
        scheduledDate: '2026-11-10',
      },
      body: doc(
        paragraph(
          bi(
            locale,
            'Distinguish shared vs exclusive references and choose RefCell, Mutex, or RwLock deliberately.',
            '공유 참조와 배타 참조를 구분하고 상황에 맞는 동기화 프리미티브를 선택합니다.',
          ),
        ),
      ),
      createdAt: STORY_NOW - 20 * DAY,
      updatedAt: STORY_NOW - 4 * DAY,
    },
    {
      id: STORY_COURSE_NODE_IDS.unitLifetimes,
      type: 'unit',
      containerId: STORY_COURSE_ID,
      parentId: STORY_COURSE_NODE_IDS.chOwnership,
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(
        locale,
        'Lifetime elision & HRTB patterns',
        '라이프타임 생략과 고차 트레이트 바운드',
      ),
      fields: {
        order: unitOrders[1],
        amount: 45,
        amountUnit: 'minutes',
        scheduledDate: '2026-11-11',
      },
      body: doc(
        paragraph(
          bi(
            locale,
            'Practice reading compiler borrow diagnostics and designing zero-copy parsers.',
            '컴파일러 빌림 진단을 읽고 제로 카피 파서를 설계하는 연습을 진행합니다.',
          ),
        ),
      ),
      createdAt: STORY_NOW - 19 * DAY,
      updatedAt: STORY_NOW - 3 * DAY,
    },
  ];
}

function asyncChapterNodes(
  locale: StoryLocaleCode,
  chapterOrder: string,
  unitOrders: readonly string[],
): StoredBlock[] {
  return [
    {
      id: STORY_COURSE_NODE_IDS.chAsync,
      type: 'chapter',
      containerId: STORY_COURSE_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Chapter 2. Async & Database Stores', '2장. 비동기와 데이터베이스 스토어'),
      fields: { order: chapterOrder },
      body: null,
      createdAt: STORY_NOW - 18 * DAY,
      updatedAt: STORY_NOW - 18 * DAY,
    },
    {
      id: STORY_COURSE_NODE_IDS.unitTokio,
      type: 'unit',
      containerId: STORY_COURSE_ID,
      parentId: STORY_COURSE_NODE_IDS.chAsync,
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Cancellation safety in Tokio tasks', 'Tokio 태스크의 취소 안전성'),
      fields: {
        order: unitOrders[0],
        amount: 50,
        amountUnit: 'minutes',
        scheduledDate: '2026-11-13',
      },
      body: tokioUnitBody(locale),
      createdAt: STORY_NOW - 17 * DAY,
      updatedAt: STORY_NOW - 2 * DAY,
    },
    {
      id: STORY_COURSE_NODE_IDS.unitSqlx,
      type: 'unit',
      containerId: STORY_COURSE_ID,
      parentId: STORY_COURSE_NODE_IDS.chAsync,
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Transactional RLS queries with SQLx', 'SQLx 트랜잭션과 RLS 쿼리'),
      fields: {
        order: unitOrders[1],
        amount: 30,
        amountUnit: 'minutes',
        scheduledDate: '2026-11-13',
      },
      body: doc(
        paragraph(
          bi(
            locale,
            'Keep tenant scope assertions inside every transaction boundary.',
            '모든 트랜잭션 경계 안에서 테넌트 스코프 보장을 유지합니다.',
          ),
        ),
      ),
      createdAt: STORY_NOW - 16 * DAY,
      updatedAt: STORY_NOW - DAY,
    },
  ];
}

function courseNodes(locale: StoryLocaleCode): StoredBlock[] {
  const [ch1Order = 'a0', ch2Order = 'a1'] = spreadOrders(2);
  const unitOrders = spreadOrders(2);
  return [
    ...ownershipChapterNodes(locale, ch1Order, unitOrders),
    ...asyncChapterNodes(locale, ch2Order, unitOrders),
  ];
}

function seedCourseScheduleAndEvents(world: World, locale: StoryLocaleCode): void {
  world.courseSchedules.set(STORY_COURSE_ID, {
    startDate: '2026-11-02',
    targetDate: '2026-11-27',
    studyDays: 31, // Mon-Fri
    updatedAt: STORY_NOW - 10 * DAY,
  });

  // Progress: unitBorrowing completed (drives scheduled review); unitLifetimes overdue; unitTokio & unitSqlx due today.
  world.unitProgress.set(
    STORY_READER_ID,
    new Map([
      [
        STORY_COURSE_NODE_IDS.unitBorrowing,
        {
          unitId: STORY_COURSE_NODE_IDS.unitBorrowing,
          completedAt: STORY_NOW - 3 * DAY,
          plannedDate: null,
          lastPosition: 'p.24',
          updatedAt: STORY_NOW - 3 * DAY,
        },
      ],
      [
        STORY_COURSE_NODE_IDS.unitLifetimes,
        {
          unitId: STORY_COURSE_NODE_IDS.unitLifetimes,
          completedAt: null,
          plannedDate: null,
          lastPosition: '24:15',
          updatedAt: STORY_NOW - 2 * DAY,
        },
      ],
      [
        STORY_COURSE_NODE_IDS.unitSqlx,
        {
          unitId: STORY_COURSE_NODE_IDS.unitSqlx,
          completedAt: null,
          plannedDate: '2026-11-13',
          lastPosition: null,
          updatedAt: STORY_NOW - HOUR,
        },
      ],
    ]),
  );

  // Due spaced-repetition unit reviews (UUIDv7 IDs for MemoryUnitReviews).
  world.unitReviews.set(STORY_READER_ID, [
    {
      id: world.newId(),
      unitId: STORY_COURSE_NODE_IDS.unitBorrowing,
      containerId: STORY_COURSE_ID,
      scheduledDate: '2026-11-12',
      completedAt: null,
      intervalDays: 3,
      createdAt: STORY_NOW - 3 * DAY,
      updatedAt: STORY_NOW - 3 * DAY,
    },
    {
      id: world.newId(),
      unitId: STORY_COURSE_NODE_IDS.unitLifetimes,
      containerId: STORY_COURSE_ID,
      scheduledDate: '2026-11-13',
      completedAt: null,
      intervalDays: 1,
      createdAt: STORY_NOW - DAY,
      updatedAt: STORY_NOW - DAY,
    },
  ]);

  // Upcoming study meeting 2 hours after STORY_NOW (14:00 KST on 2026-11-13).
  world.courseMeetings.set(STORY_COURSE_ID, [
    {
      id: STORY_MEETING_ID,
      containerId: STORY_COURSE_ID,
      title: bi(locale, 'Async Cancellation Live Review', '비동기 취소 안전성 코드 리뷰 세션'),
      startsAt: STORY_NOW + 2 * HOUR,
      location: bi(locale, 'Room 4B · Video call', '4B 회의실 · 화상 회의'),
      unitIds: [STORY_COURSE_NODE_IDS.unitTokio, STORY_COURSE_NODE_IDS.unitSqlx],
      presenterId: STORY_READER_ID,
      hostId: STORY_MEMBER_MINJUN_ID,
      notes: bi(
        locale,
        'Walk through two real-world select! cancellation bugs and mitigation patterns.',
        '실제 select! 취소 버그 사례 2건과 대응 패턴을 함께 검토합니다.',
      ),
      notifiedAt: null,
      createdAt: STORY_NOW - 5 * DAY,
      updatedAt: STORY_NOW - DAY,
      attendance: [
        { userId: STORY_READER_ID, status: 'present', updatedAt: STORY_NOW - DAY },
        { userId: STORY_MEMBER_MINJUN_ID, status: 'present', updatedAt: STORY_NOW - DAY },
      ],
    },
  ]);
}

export function seedRustCourse(world: World, locale: StoryLocaleCode): void {
  const course: Container = {
    ...createBoard(),
    id: STORY_COURSE_ID,
    workspaceId: STORY_TEAM_WS_ID,
    kind: 'course',
    createdBy: STORY_READER_ID,
    modifiedBy: STORY_READER_ID,
    visibility: 'open',
    minimumRole: 'editor',
    title: bi(locale, 'Systems Rust Intensive', '시스템 Rust 집중 스터디'),
    description: bi(
      locale,
      'Ownership, lifetimes, async concurrency, and PostgreSQL store patterns.',
      '소유권, 라이프타임, 비동기 동시성 및 PostgreSQL 스토어 패턴 학습.',
    ),
    icon: '🦀',
    showDescription: true,
    cardProperties: [],
    createdAt: STORY_NOW - 21 * DAY,
    updatedAt: STORY_NOW - HOUR,
  };
  world.containers.set(course.id, course);
  world.members.set(course.id, [
    memberOf(course.id, STORY_READER_ID, 'admin'),
    memberOf(course.id, STORY_MEMBER_MINJUN_ID, 'editor'),
    memberOf(course.id, STORY_MEMBER_SEOYEON_ID, 'editor'),
  ]);

  for (const node of courseNodes(locale)) world.blocks.set(node.id, node);
  seedCourseScheduleAndEvents(world, locale);
}
