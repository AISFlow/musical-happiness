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
  STORY_MEETING_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  STORY_WIKI_ID,
  STORY_WIKI_PAGE_IDS,
  taskList,
  text,
  type StoryLocaleCode,
} from './ids.ts';
import { seedJejuTrip, seedTeamJournal } from './seed-journal-trip.ts';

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
