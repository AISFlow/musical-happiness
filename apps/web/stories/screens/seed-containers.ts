/**
 * Deterministic synthetic workspace containers:
 * - Wiki (`wiki-handbook`) with nested tree, multi-heading TOC, and cross-links
 * - Course (`course-rust`) with chapters, overdue & today units, progress, meeting, and due reviews
 * - Journal (`journal-log`) with multi-day tagged entries
 * - Trip (`trip-jeju`) active on `STORY_NOW` (`2026-11-13`) with offline-only geo settings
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
  doc,
  heading,
  paragraph,
  STORY_CARD_IDS,
  STORY_COURSE_ID,
  STORY_COURSE_NODE_IDS,
  STORY_JOURNAL_ENTRY_IDS,
  STORY_JOURNAL_ID,
  STORY_MEETING_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  STORY_TRIP_ID,
  STORY_TRIP_NOTE_IDS,
  STORY_WIKI_ID,
  STORY_WIKI_PAGE_IDS,
  taskList,
  text,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

export function seedTeamContainers(world: World, locale: StoryLocaleCode): void {
  seedHandbookWiki(world, locale);
  seedRustCourse(world, locale);
  seedTeamJournal(world, locale);
  seedJejuTrip(world, locale);
}

function seedHandbookWiki(world: World, locale: StoryLocaleCode): void {
  const wiki: Container = {
    ...createBoard(),
    id: STORY_WIKI_ID,
    workspaceId: STORY_TEAM_WS_ID,
    kind: 'wiki',
    createdBy: STORY_READER_ID,
    modifiedBy: STORY_READER_ID,
    visibility: 'open',
    minimumRole: 'editor',
    title: bi(locale, 'Engineering Handbook', '엔지니어링 핸드북'),
    description: bi(
      locale,
      'Architecture guidelines, conventions, and release procedures for FVOCI.',
      'FVOCI 아키텍처 가이드, 코딩 규약 및 출시 절차 문서.',
    ),
    icon: '📘',
    showDescription: true,
    cardProperties: [],
    createdAt: STORY_NOW - 20 * DAY,
    updatedAt: STORY_NOW - 3 * HOUR,
  };
  world.containers.set(wiki.id, wiki);
  world.members.set(wiki.id, [
    memberOf(wiki.id, STORY_READER_ID, 'admin'),
    memberOf(wiki.id, STORY_MEMBER_MINJUN_ID, 'editor'),
    memberOf(wiki.id, STORY_MEMBER_SEOYEON_ID, 'editor'),
  ]);

  const topOrders = spreadOrders(2);
  const childOrders = spreadOrders(2);
  const pages: StoredBlock[] = [
    {
      id: STORY_WIKI_PAGE_IDS.overview,
      type: 'page',
      containerId: STORY_WIKI_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'FVOCI Architecture Overview', 'FVOCI 아키텍처 개요'),
      fields: { icon: '🏛️', order: topOrders[0] },
      body: doc(
        heading(2, bi(locale, 'Workspace Boundaries', '워크스페이스 경계')),
        paragraph(
          bi(
            locale,
            'Every organization table is isolated by row-level security, while personal spaces stay strictly private.',
            '모든 조직 테이블은 행 수준 보안으로 격리되며 개인 공간은 완전히 비공개로 유지됩니다.',
          ),
        ),
        heading(2, bi(locale, 'Responsive Layout Tiers', '반응형 레이아웃 단계')),
        bulletList([
          bi(
            locale,
            'Compact (< 600px or height < 500px): slide-in drawer and sheets',
            '컴팩트 (< 600px 또는 높이 < 500px): 서랍과 바텀 시트',
          ),
          bi(
            locale,
            'Medium (600–839px): narrow sidebar strip and side panels',
            '미디엄 (600–839px): 사이드바 스트립과 측면 패널',
          ),
          bi(
            locale,
            'Wide (≥ 1440px): two-column Today Hub and spacious reading panes',
            '와이드 (≥ 1440px): 2열 오늘 허브와 넉넉한 읽기 영역',
          ),
        ]),
        heading(2, bi(locale, 'Related References', '연관 문서')),
        {
          type: 'paragraph',
          content: [
            text(bi(locale, 'Track current milestones in ', '현재 마일스톤은 ')),
            { type: 'reference', attrs: { id: STORY_CARD_IDS.releaseChecklist } },
            text(bi(locale, ' and review ', '에서 추적하고, ')),
            { type: 'reference', attrs: { id: STORY_WIKI_PAGE_IDS.releaseRunbook } },
            text(bi(locale, ' before every release.', '을 출시 전에 검토합니다.')),
          ],
        },
      ),
      createdAt: STORY_NOW - 20 * DAY,
      updatedAt: STORY_NOW - 3 * HOUR,
    },
    {
      id: STORY_WIKI_PAGE_IDS.architecture,
      type: 'page',
      containerId: STORY_WIKI_ID,
      parentId: STORY_WIKI_PAGE_IDS.overview,
      createdBy: STORY_MEMBER_MINJUN_ID,
      modifiedBy: STORY_MEMBER_MINJUN_ID,
      title: bi(locale, 'Data & Sync Layer', '데이터 및 동기화 계층'),
      fields: { icon: '🧱', order: childOrders[0] },
      body: doc(
        heading(2, bi(locale, 'Local-First State', '로컬 우선 상태 관리')),
        paragraph(
          bi(
            locale,
            'Stores reconcile WebSocket deltas against the active workspace epoch to avoid stale responses.',
            '스토어는 오래된 응답이 덮어쓰지 않도록 활성 워크스페이스 세대 기준으로 델타를 병합합니다.',
          ),
        ),
      ),
      createdAt: STORY_NOW - 18 * DAY,
      updatedAt: STORY_NOW - 2 * DAY,
    },
    {
      id: STORY_WIKI_PAGE_IDS.conventions,
      type: 'page',
      containerId: STORY_WIKI_ID,
      parentId: STORY_WIKI_PAGE_IDS.overview,
      createdBy: STORY_MEMBER_SEOYEON_ID,
      modifiedBy: STORY_MEMBER_SEOYEON_ID,
      title: bi(locale, 'UI & Accessibility Guide', 'UI 및 접근성 가이드'),
      fields: { icon: '♿', order: childOrders[1] },
      body: doc(
        heading(2, bi(locale, 'Keyboard & Focus Management', '키보드 및 포커스 관리')),
        paragraph(
          bi(
            locale,
            'Drawers mark background panes inert and restore focus to the opener button upon closing.',
            '서랍이 열리면 배경 영역을 inert 처리하고 닫힐 때 원래 버튼으로 포커스를 복원합니다.',
          ),
        ),
      ),
      createdAt: STORY_NOW - 15 * DAY,
      updatedAt: STORY_NOW - DAY,
    },
    {
      id: STORY_WIKI_PAGE_IDS.releaseRunbook,
      type: 'page',
      containerId: STORY_WIKI_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Release Runbook', '출시 런북'),
      fields: { icon: '📋', order: topOrders[1] },
      body: doc(
        heading(2, bi(locale, 'Pre-Flight Checks', '사전 점검')),
        taskList([
          {
            label: bi(locale, 'Run full check & test suite', '전체 check 및 test 스위트 실행'),
            checked: true,
          },
          {
            label: bi(
              locale,
              'Inspect 6-viewport Storybook overview',
              '6-뷰포트 스토리북 개요 시각 확인',
            ),
            checked: false,
          },
        ]),
      ),
      createdAt: STORY_NOW - 10 * DAY,
      updatedAt: STORY_NOW - 4 * HOUR,
    },
  ];
  for (const page of pages) world.blocks.set(page.id, page);
}

function seedRustCourse(world: World, locale: StoryLocaleCode): void {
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
  world.courseSchedules.set(course.id, {
    startDate: '2026-11-02',
    targetDate: '2026-11-27',
    studyDays: 31, // Mon-Fri
    updatedAt: STORY_NOW - 10 * DAY,
  });

  const chapterOrders = spreadOrders(2);
  const unitOrders = spreadOrders(2);
  const nodes: StoredBlock[] = [
    {
      id: STORY_COURSE_NODE_IDS.chOwnership,
      type: 'chapter',
      containerId: STORY_COURSE_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Chapter 1. Ownership & Lifetimes', '1장. 소유권과 라이프타임'),
      fields: { order: chapterOrders[0] },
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
    {
      id: STORY_COURSE_NODE_IDS.chAsync,
      type: 'chapter',
      containerId: STORY_COURSE_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Chapter 2. Async & Database Stores', '2장. 비동기와 데이터베이스 스토어'),
      fields: { order: chapterOrders[1] },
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
      body: doc(
        paragraph(
          bi(
            locale,
            'Audit select! branches and bounded channels so half-finished operations never drop state.',
            'select! 분기와 유계 채널을 점검해 중단된 작업이 상태를 잃지 않도록 설계합니다.',
          ),
        ),
      ),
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
  for (const node of nodes) world.blocks.set(node.id, node);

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

  // Due spaced-repetition unit reviews (must use UUIDv7 IDs for MemoryUnitReviews).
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

function seedTeamJournal(world: World, locale: StoryLocaleCode): void {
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

  const entries: StoredBlock[] = [
    {
      id: STORY_JOURNAL_ENTRY_IDS.today,
      type: 'journal_entry',
      containerId: STORY_JOURNAL_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Six-viewport Storybook harness landed', '6-뷰포트 스토리북 하네스 구축'),
      fields: { recordedAt: STORY_NOW - 2 * HOUR, tags: ['storybook', 'responsive'] },
      body: doc(
        paragraph(
          bi(
            locale,
            'Assembled full-screen stories now render the real WorkspaceShellHost offline with deterministic time.',
            '완전 조립형 화면 스토리가 고정 시각과 오프라인 데이터로 실제 WorkspaceShellHost를 렌더링합니다.',
          ),
        ),
      ),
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
  ];
  for (const entry of entries) world.blocks.set(entry.id, entry);
}

function seedJejuTrip(world: World, locale: StoryLocaleCode): void {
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
  data.settings.defaultTripCurrency = 'KRW';
  data.settings.budgetHomeMinor = 1_800_000;
  data.travelers = [
    {
      id: 'traveler-hana',
      containerId: trip.id,
      name: bi(locale, 'Hana Kim', '김하나'),
      role: bi(locale, 'Organizer', '총괄'),
      userId: STORY_READER_ID,
      sortOrder: 10,
      createdAt: STORY_NOW - 12 * DAY,
      updatedAt: STORY_NOW - 12 * DAY,
    },
    {
      id: 'traveler-minjun',
      containerId: trip.id,
      name: bi(locale, 'Minjun Lee', '이민준'),
      role: bi(locale, 'Logistics', '이동 담당'),
      userId: STORY_MEMBER_MINJUN_ID,
      sortOrder: 20,
      createdAt: STORY_NOW - 12 * DAY,
      updatedAt: STORY_NOW - 12 * DAY,
    },
  ];
  data.expenses = [
    {
      id: 'expense-jeju-stay',
      containerId: trip.id,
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
  ];
  world.trips.set(trip.id, data);

  const noteOrders = spreadOrders(4);
  const notes: StoredBlock[] = [
    {
      id: STORY_TRIP_NOTE_IDS.overview,
      type: 'page',
      containerId: trip.id,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Overview', '개요'),
      fields: { order: noteOrders[0], tripSectionKind: 'overview' },
      body: doc(
        paragraph(
          bi(
            locale,
            '3-day product planning workshop in Jeju with offline maps and checklists.',
            '오프라인 지도와 체크리스트로 정리한 2박 3일 제주 제품 기획 워크숍.',
          ),
        ),
        taskList([
          {
            label: bi(locale, 'Confirm airport shuttle pickup', '공항 셔틀 탑승 확인'),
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
      containerId: trip.id,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Day 1 · Arrival & Coastal Kickoff', '1일차 · 도착 및 킥오프'),
      fields: { order: noteOrders[1], tripSectionKind: 'day', dayDate: '2026-11-13' },
      body: doc(
        paragraph(
          bi(
            locale,
            'Jeju International Airport (33.5066, 126.4929)',
            '제주국제공항 (33.5066, 126.4929)',
          ),
        ),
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
    {
      id: STORY_TRIP_NOTE_IDS.day2,
      type: 'page',
      containerId: trip.id,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Day 2 · Architecture Deep Dive', '2일차 · 아키텍처 심화 토론'),
      fields: { order: noteOrders[2], tripSectionKind: 'day', dayDate: '2026-11-14' },
      body: doc(
        paragraph(
          bi(
            locale,
            'Seongsan Coastal Trail (33.4581, 126.9425)',
            '성산 해안 산책로 (33.4581, 126.9425)',
          ),
        ),
      ),
      createdAt: STORY_NOW - 12 * DAY + 2000,
      updatedAt: STORY_NOW - DAY,
    },
    {
      id: STORY_TRIP_NOTE_IDS.planB,
      type: 'page',
      containerId: trip.id,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Plan B · Rainy Day Cafes', '우천 대안 · 실내 카페'),
      fields: { order: noteOrders[3], tripSectionKind: 'plan_b' },
      body: doc(
        paragraph(
          bi(
            locale,
            'Indoor quiet workspace options near Seogwipo if wind advisory is issued.',
            '강풍 특보 시 서귀포 인근 조용한 실내 작업 카페 대안 목록.',
          ),
        ),
      ),
      createdAt: STORY_NOW - 12 * DAY + 3000,
      updatedAt: STORY_NOW - DAY,
    },
  ];
  for (const note of notes) world.blocks.set(note.id, note);
}
