/**
 * Deterministic synthetic product roadmap board (`board-roadmap`) with all 7
 * board views, rich card properties, relations, comments, reactions, and trash.
 */
import { spreadOrders } from '$lib/logic/card-places.ts';
import {
  createBoard,
  createBoardView,
  createCard,
  relationLink,
  type Container,
} from '$lib/logic/wire.ts';
import { memberOf } from '$lib/state/memory/backend.ts';
import type { StoredBlock, StoredCard, World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  doc,
  heading,
  paragraph,
  STORY_BOARD_ID,
  STORY_CARD_IDS,
  STORY_MEMBER_ALEX_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  STORY_VIEW_IDS,
  taskList,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

export function seedRoadmapBoard(world: World, locale: StoryLocaleCode): void {
  const board: Container = {
    ...createBoard(),
    id: STORY_BOARD_ID,
    workspaceId: STORY_TEAM_WS_ID,
    createdBy: STORY_READER_ID,
    modifiedBy: STORY_READER_ID,
    visibility: 'open',
    kind: 'board',
    minimumRole: 'editor',
    title: bi(locale, 'FVOCI Product Roadmap', 'FVOCI 제품 로드맵'),
    description: bi(
      locale,
      'Quarterly milestones, responsive polish, and release readiness checks.',
      '분기 마일스톤, 반응형 UI 점검 및 출시 준비 체크리스트.',
    ),
    icon: '🗺️',
    showDescription: true,
    cardProperties: [
      {
        id: 'status',
        name: bi(locale, 'Status', '상태'),
        type: 'select',
        options: [
          { id: 'backlog', label: bi(locale, 'Backlog', '대기'), color: 'gray' },
          { id: 'progress', label: bi(locale, 'In progress', '진행 중'), color: 'blue' },
          { id: 'review', label: bi(locale, 'In review', '검토 중'), color: 'purple' },
          { id: 'done', label: bi(locale, 'Done', '완료'), color: 'green' },
        ],
      },
      {
        id: 'priority',
        name: bi(locale, 'Priority', '우선순위'),
        type: 'select',
        options: [
          { id: 'p0', label: 'P0', color: 'red' },
          { id: 'p1', label: 'P1', color: 'orange' },
          { id: 'p2', label: 'P2', color: 'yellow' },
        ],
      },
      { id: 'owner', name: bi(locale, 'Owner', '담당자'), type: 'person', options: [] },
      { id: 'due', name: bi(locale, 'Due', '마감일'), type: 'date', options: [] },
      { id: 'before', name: bi(locale, 'Depends on', '선행 카드'), type: 'relation', options: [] },
      { id: 'location', name: bi(locale, 'Location', '위치'), type: 'text', options: [] },
    ],
    doneWhen: { kind: 'option', propertyId: 'status', optionIds: ['done'] },
    dueDatePropertyId: 'due',
    createdAt: STORY_NOW - 14 * DAY,
    updatedAt: STORY_NOW - HOUR,
  };

  world.containers.set(board.id, board);
  world.members.set(board.id, [
    memberOf(board.id, STORY_READER_ID, 'admin'),
    memberOf(board.id, STORY_MEMBER_MINJUN_ID, 'editor'),
    memberOf(board.id, STORY_MEMBER_SEOYEON_ID, 'editor'),
    memberOf(board.id, STORY_MEMBER_ALEX_ID, 'commenter'),
  ]);

  seedBoardViews(world, locale);
  seedBoardCards(world, locale);
}

function seedBoardViews(world: World, locale: StoryLocaleCode): void {
  const viewOrders = spreadOrders(7);
  const commonShown = ['status', 'priority', 'owner', 'due'];
  const visibleGroups = ['backlog', 'progress', 'review', 'done', ''];
  const definitions: {
    id: string;
    title: string;
    fields: Record<string, unknown>;
  }[] = [
    {
      id: STORY_VIEW_IDS.kanban,
      title: bi(locale, 'Board', '보드'),
      fields: { viewType: 'board', groupBy: 'status', shownProperties: commonShown, visibleGroups },
    },
    {
      id: STORY_VIEW_IDS.table,
      title: bi(locale, 'Table', '표'),
      fields: { viewType: 'table', shownProperties: [...commonShown, 'location'] },
    },
    {
      id: STORY_VIEW_IDS.calendar,
      title: bi(locale, 'Calendar', '캘린더'),
      fields: { viewType: 'calendar', dateProperty: 'due', shownProperties: ['status', 'owner'] },
    },
    {
      id: STORY_VIEW_IDS.gallery,
      title: bi(locale, 'Gallery', '갤러리'),
      fields: { viewType: 'gallery', shownProperties: ['status', 'priority', 'due'] },
    },
    {
      id: STORY_VIEW_IDS.gantt,
      title: bi(locale, 'Timeline', '타임라인'),
      fields: {
        viewType: 'gantt',
        dateProperty: 'due',
        dependencyPropertyId: 'before',
        ganttZoom: 'day',
        shownProperties: ['status', 'owner'],
      },
    },
    {
      id: STORY_VIEW_IDS.canvas,
      title: bi(locale, 'Canvas', '캔버스'),
      fields: {
        viewType: 'canvas',
        shownProperties: ['status', 'priority'],
        canvasPositions: {
          [STORY_CARD_IDS.releaseChecklist]: { x: 80, y: 80 },
          [STORY_CARD_IDS.mobileDrawer]: { x: 400, y: 80 },
          [STORY_CARD_IDS.offlineSync]: { x: 80, y: 280 },
          [STORY_CARD_IDS.searchIndex]: { x: 400, y: 280 },
          [STORY_CARD_IDS.designTokens]: { x: 720, y: 180 },
        },
      },
    },
    {
      id: STORY_VIEW_IDS.map,
      title: bi(locale, 'Field Map', '현장 지도'),
      fields: { viewType: 'map', shownProperties: ['status', 'location', 'due'] },
    },
  ];

  definitions.forEach((def, index) => {
    const view = createBoardView({
      id: def.id,
      type: 'view',
      containerId: STORY_BOARD_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: def.title,
      fields: { ...def.fields, order: viewOrders[index] },
      createdAt: STORY_NOW - 14 * DAY + index * 1000,
      updatedAt: STORY_NOW - HOUR,
    });
    world.blocks.set(view.id, view);
  });
}

function seedBoardCards(world: World, locale: StoryLocaleCode): void {
  const orders = spreadOrders(6);
  const specs: {
    id: string;
    number: number;
    icon: string;
    title: string;
    status: string;
    priority: string;
    owner: string;
    due: { from: string; to?: string };
    before?: string[];
    location?: string;
    body: ReturnType<typeof doc>;
  }[] = [
    {
      id: STORY_CARD_IDS.releaseChecklist,
      number: 1,
      icon: '🚀',
      title: bi(locale, 'Finalize Q4 release checklist', '4분기 출시 체크리스트 최종 점검'),
      status: 'progress',
      priority: 'p0',
      owner: STORY_READER_ID,
      due: { from: '2026-11-11', to: '2026-11-13' },
      location: '37.5665, 126.9780',
      body: doc(
        heading(2, bi(locale, 'Launch Criteria', '출시 기준')),
        paragraph(
          bi(
            locale,
            'Verify all six layout viewports and bilingual contrast ratios before tagging.',
            '태그 발행 전 6개 뷰포트와 한영 대비 비율을 모두 검증합니다.',
          ),
        ),
        taskList([
          {
            label: bi(
              locale,
              'Audit 390px compact drawer focus trap',
              '390px 서랍 포커스 갇힘 점검',
            ),
            checked: true,
          },
          {
            label: bi(
              locale,
              'Confirm zero-network offline Storybook build',
              '무네트워크 오프라인 스토리북 빌드 확인',
            ),
            checked: true,
          },
          {
            label: bi(
              locale,
              'Sign off accessibility contrast report',
              '접근성 명도 대비 보고서 승인',
            ),
            checked: false,
          },
        ]),
      ),
    },
    {
      id: STORY_CARD_IDS.mobileDrawer,
      number: 2,
      icon: '📱',
      title: bi(
        locale,
        'Refine landscape phone header spacing',
        '가로 모드 모바일 상단 바 간격 조정',
      ),
      status: 'review',
      priority: 'p1',
      owner: STORY_READER_ID,
      due: { from: '2026-11-10', to: '2026-11-12' },
      before: [STORY_CARD_IDS.designTokens],
      location: '37.4979, 127.0276',
      body: doc(
        paragraph(
          bi(
            locale,
            'Ensure 844×390 low-height viewports stay in compact stage without clipping top bar controls.',
            '844×390 낮은 높이 뷰포트에서 상단 바 조작 버튼이 잘리지 않도록 유지합니다.',
          ),
        ),
      ),
    },
    {
      id: STORY_CARD_IDS.offlineSync,
      number: 3,
      icon: '🔄',
      title: bi(
        locale,
        'Validate offline queue retry ordering',
        '오프라인 저장 큐 재시도 순서 검증',
      ),
      status: 'progress',
      priority: 'p0',
      owner: STORY_READER_ID,
      due: { from: '2026-11-13', to: '2026-11-15' },
      before: [STORY_CARD_IDS.releaseChecklist],
      location: '35.1796, 129.0756',
      body: doc(
        paragraph(
          bi(
            locale,
            'Replays queued writes strictly in causal order once connectivity resumes.',
            '연결이 복구되면 대기 중인 쓰기 요청을 인과 순서대로 재전송합니다.',
          ),
        ),
      ),
    },
    {
      id: STORY_CARD_IDS.searchIndex,
      number: 4,
      icon: '🔎',
      title: bi(
        locale,
        'Benchmark hybrid Korean bigram search',
        '한국어 바이그램 하이브리드 검색 벤치마크',
      ),
      status: 'backlog',
      priority: 'p1',
      owner: STORY_MEMBER_MINJUN_ID,
      due: { from: '2026-11-16', to: '2026-11-19' },
      before: [STORY_CARD_IDS.offlineSync],
      location: '33.4996, 126.5312',
      body: doc(
        paragraph(
          bi(
            locale,
            'Compare latency and recall across 50k bilingual wiki blocks.',
            '5만 개 한영 위키 블록 기준으로 지연 시간과 재현율을 비교합니다.',
          ),
        ),
      ),
    },
    {
      id: STORY_CARD_IDS.designTokens,
      number: 5,
      icon: '🎨',
      title: bi(locale, 'Lock OKLCH dark surface tokens', 'OKLCH 다크 서피스 토큰 확정'),
      status: 'done',
      priority: 'p1',
      owner: STORY_MEMBER_SEOYEON_ID,
      due: { from: '2026-11-06', to: '2026-11-09' },
      location: '37.5519, 126.9918',
      body: doc(
        paragraph(
          bi(
            locale,
            'All option badges and diff highlights verified at >= 4.5:1 contrast.',
            '모든 옵션 배지와 비교 강조 색상이 4.5:1 이상 대비를 충족합니다.',
          ),
        ),
      ),
    },
    {
      id: STORY_CARD_IDS.fieldAudit,
      number: 6,
      icon: '🧭',
      title: bi(
        locale,
        'Document regional date formatting edge cases',
        '지역 날짜 서식 경계 사례 문서화',
      ),
      status: 'review',
      priority: 'p2',
      owner: STORY_READER_ID,
      due: { from: '2026-11-14', to: '2026-11-14' },
      body: doc(
        paragraph(
          bi(
            locale,
            'Verify Asia/Seoul week start and 24-hour clock across Today and Calendar views.',
            '오늘 허브와 캘린더 뷰에서 서울 시간대 주 시작일과 24시간 표기를 확인합니다.',
          ),
        ),
      ),
    },
  ];

  specs.forEach((spec, index) => {
    const properties: Record<string, unknown> = {
      status: spec.status,
      priority: spec.priority,
      owner: spec.owner,
      due: spec.due,
      ...(spec.before ? { before: spec.before.map((id) => relationLink(id)) } : {}),
      ...(spec.location ? { location: spec.location } : {}),
    };
    const base = createCard({
      id: spec.id,
      type: 'card',
      containerId: STORY_BOARD_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: spec.owner,
      title: spec.title,
      number: spec.number,
      fields: {
        icon: spec.icon,
        order: orders[index],
        properties,
        contentOrder: [],
        isTemplate: false,
      },
      createdAt: STORY_NOW - (10 - index) * DAY,
      updatedAt: STORY_NOW - (index + 1) * HOUR,
    });
    const stored: StoredCard = { ...base, body: spec.body };
    world.blocks.set(stored.id, stored);
  });

  world.nextCardNumbers.set(STORY_BOARD_ID, specs.length + 2);

  // Comment + reaction on the flagship release checklist card.
  const comment: StoredBlock = {
    id: 'comment-roadmap-1',
    type: 'comment',
    containerId: STORY_BOARD_ID,
    parentId: STORY_CARD_IDS.releaseChecklist,
    createdBy: STORY_MEMBER_MINJUN_ID,
    modifiedBy: STORY_MEMBER_MINJUN_ID,
    title: '',
    fields: {},
    body: doc(
      paragraph(
        bi(
          locale,
          'Confirmed 1440×900 switches Today Hub cleanly into two balanced columns.',
          '1440×900 해상도에서 오늘 허브가 두 열 레이아웃으로 깔끔하게 전환되는 것을 확인했습니다.',
        ),
      ),
    ),
    createdAt: STORY_NOW - 2 * HOUR,
    updatedAt: STORY_NOW - 2 * HOUR,
  };
  world.blocks.set(comment.id, comment);
  world.reactions.set(STORY_CARD_IDS.releaseChecklist, [
    {
      emoji: '👍',
      userIds: [STORY_READER_ID, STORY_MEMBER_SEOYEON_ID],
    },
  ]);

  // One soft-deleted card in board trash for trash drawer inspection.
  const trashed: StoredCard = {
    ...createCard({
      id: STORY_CARD_IDS.trashedDraft,
      type: 'card',
      containerId: STORY_BOARD_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Archived Q3 telemetry spike', '보관된 3분기 탐색 초안'),
      number: specs.length + 1,
      fields: {
        icon: '🗂️',
        properties: { status: 'backlog' },
        contentOrder: [],
        isTemplate: false,
      },
      createdAt: STORY_NOW - 12 * DAY,
      updatedAt: STORY_NOW - 3 * DAY,
      deletedAt: STORY_NOW - DAY,
    }),
    body: doc(paragraph(bi(locale, 'Superseded by Q4 checklist.', '4분기 체크리스트로 대체됨.'))),
  };
  world.deletedBlocks.set(trashed.id, {
    containerId: STORY_BOARD_ID,
    blocks: [trashed],
    deletedAt: STORY_NOW - DAY,
    deletedBy: STORY_READER_ID,
  });
}
