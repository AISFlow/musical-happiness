/**
 * Deterministic zero-network `GoalsApi` stub with aligned objectives, key
 * results linked to the roadmap board, and weekly check-in history.
 */
import type { GoalDetail, GoalList, GoalsApi, GoalView } from '$lib/state/goal-types.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_BOARD_ID,
  STORY_GOAL_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  type StoryLocaleCode,
} from './ids.ts';

const DAY = 86_400_000;
const CHILD_GOAL_ID = 'goal-q4-mobile-polish';
const SEARCH_GOAL_ID = 'goal-q4-search-speed';

function primaryKeyResults(
  locale: StoryLocaleCode,
): [GoalView['keyResults'][number], ...GoalView['keyResults']] {
  return [
    {
      id: 'kr-viewport-audit',
      goalId: STORY_GOAL_ID,
      title: bi(locale, 'Verify all 6 layout viewports across screens', '전 화면 6개 뷰포트 검증'),
      unit: '%',
      startValue: 0,
      currentValue: 72,
      targetValue: 100,
      weight: 2,
      sourceKind: 'board_cards_percent',
      sourceContainerId: STORY_BOARD_ID,
      sourceTitle: bi(locale, 'FVOCI Product Roadmap', 'FVOCI 제품 로드맵'),
      sourceReadable: true,
      live: true,
      syncedAt: STORY_NOW,
      progressPercent: 72,
      sortOrder: 0,
      createdAt: STORY_NOW - 30 * DAY,
      updatedAt: STORY_NOW - DAY,
    },
    {
      id: 'kr-a11y-contrast',
      goalId: STORY_GOAL_ID,
      title: bi(
        locale,
        'Zero contrast & keyboard-trap regressions',
        '명도 대비 · 포커스 갇힘 결함 0건',
      ),
      unit: 'screens',
      startValue: 0,
      currentValue: 18,
      targetValue: 26,
      weight: 1,
      sourceKind: 'manual',
      sourceContainerId: null,
      sourceTitle: null,
      sourceReadable: false,
      live: false,
      syncedAt: null,
      progressPercent: 69,
      sortOrder: 1,
      createdAt: STORY_NOW - 28 * DAY,
      updatedAt: STORY_NOW - 2 * DAY,
    },
  ];
}

function primaryCheckins(
  locale: StoryLocaleCode,
): [NonNullable<GoalView['latestCheckin']>, ...NonNullable<GoalView['latestCheckin']>[]] {
  return [
    {
      id: 'checkin-q4-2',
      goalId: STORY_GOAL_ID,
      authorId: STORY_READER_ID,
      status: 'on_track',
      progressPercent: 71,
      progressNote: bi(
        locale,
        'Board views, Wiki, Course, Diary, and Trip verified offline across all 6 viewports.',
        '보드 뷰·위키·학습·일기·여행 화면의 6개 뷰포트 오프라인 검증을 마쳤습니다.',
      ),
      blockersNote: '',
      nextFocusNote: bi(
        locale,
        'Finish workspace pages and settings dialogs.',
        '워크스페이스 기능 페이지와 설정 대화상자 마무리.',
      ),
      createdAt: STORY_NOW - 2 * DAY,
    },
    {
      id: 'checkin-q4-1',
      goalId: STORY_GOAL_ID,
      authorId: STORY_MEMBER_SEOYEON_ID,
      status: 'on_track',
      progressPercent: 48,
      progressNote: bi(
        locale,
        'Today Hub and AppShell responsive tiers landed.',
        '오늘 허브와 앱 셸 반응형 단계를 반영했습니다.',
      ),
      blockersNote: '',
      nextFocusNote: bi(locale, 'Audit Kanban, Table, and Gantt panes.', '칸반·표·간트 패널 점검.'),
      createdAt: STORY_NOW - 9 * DAY,
    },
  ];
}

function mobileDrawerGoal(locale: StoryLocaleCode): GoalView {
  return {
    goal: {
      id: CHILD_GOAL_ID,
      workspaceId: STORY_TEAM_WS_ID,
      parentGoalId: STORY_GOAL_ID,
      ownerUserId: STORY_MEMBER_SEOYEON_ID,
      createdBy: STORY_READER_ID,
      title: bi(
        locale,
        'Polish 390px & 844×390 compact drawers',
        '390px · 844×390 컴팩트 서랍 마감',
      ),
      description: bi(
        locale,
        'Ensure inert background and clean focus return on every drawer.',
        '모든 서랍의 배경 inert 처리 및 포커스 복원을 보장합니다.',
      ),
      periodLabel: '2026 Q4',
      startDate: '2026-10-15',
      dueDate: '2026-12-15',
      status: 'on_track',
      sortOrder: 1,
      archivedAt: null,
      createdAt: STORY_NOW - 24 * DAY,
      updatedAt: STORY_NOW - 3 * DAY,
    },
    progressPercent: 85,
    keyResults: [
      {
        id: 'kr-mobile-drawers',
        goalId: CHILD_GOAL_ID,
        title: bi(
          locale,
          'Verify sidebar, wiki, and journal drawers',
          '사이드바·위키·저널 서랍 검증',
        ),
        unit: '%',
        startValue: 0,
        currentValue: 85,
        targetValue: 100,
        weight: 1,
        sourceKind: 'manual',
        sourceContainerId: null,
        sourceTitle: null,
        sourceReadable: false,
        live: false,
        syncedAt: null,
        progressPercent: 85,
        sortOrder: 0,
        createdAt: STORY_NOW - 24 * DAY,
        updatedAt: STORY_NOW - 3 * DAY,
      },
    ],
    latestCheckin: null,
    needsCheckin: false,
  };
}

function searchLatencyGoal(locale: StoryLocaleCode): GoalView {
  return {
    goal: {
      id: SEARCH_GOAL_ID,
      workspaceId: STORY_TEAM_WS_ID,
      parentGoalId: null,
      ownerUserId: STORY_MEMBER_MINJUN_ID,
      createdBy: STORY_MEMBER_MINJUN_ID,
      title: bi(
        locale,
        'Keep hybrid Korean search under 40ms p95',
        '한국어 하이브리드 검색 p95 40ms 이내 유지',
      ),
      description: bi(
        locale,
        'Benchmark bigram + vector retrieval across 50k workspace blocks.',
        '5만 개 워크스페이스 블록 기준 바이그램+벡터 검색 성능을 유지합니다.',
      ),
      periodLabel: '2026 Q4',
      startDate: '2026-10-01',
      dueDate: '2026-12-20',
      status: 'at_risk',
      sortOrder: 2,
      archivedAt: null,
      createdAt: STORY_NOW - 26 * DAY,
      updatedAt: STORY_NOW - 4 * DAY,
    },
    progressPercent: 60,
    keyResults: [
      {
        id: 'kr-search-latency',
        goalId: SEARCH_GOAL_ID,
        title: bi(locale, 'Reduce p95 query latency to 40ms', 'p95 쿼리 지연 40ms 달성'),
        unit: 'ms',
        startValue: 95,
        currentValue: 62,
        targetValue: 40,
        weight: 1,
        sourceKind: 'manual',
        sourceContainerId: null,
        sourceTitle: null,
        sourceReadable: false,
        live: false,
        syncedAt: null,
        progressPercent: 60,
        sortOrder: 0,
        createdAt: STORY_NOW - 26 * DAY,
        updatedAt: STORY_NOW - 4 * DAY,
      },
    ],
    latestCheckin: null,
    needsCheckin: true,
  };
}

function secondaryGoals(locale: StoryLocaleCode): GoalView[] {
  return [mobileDrawerGoal(locale), searchLatencyGoal(locale)];
}

export function createStoryGoalsApi(locale: StoryLocaleCode): GoalsApi {
  const keyResults = primaryKeyResults(locale);
  const checkins = primaryCheckins(locale);
  const [firstKr] = keyResults;
  const [latestCheckin] = checkins;
  const primary: GoalView = {
    goal: {
      id: STORY_GOAL_ID,
      workspaceId: STORY_TEAM_WS_ID,
      parentGoalId: null,
      ownerUserId: STORY_READER_ID,
      createdBy: STORY_READER_ID,
      title: bi(
        locale,
        'Ship responsive FVOCI workspace experience',
        '반응형 FVOCI 워크스페이스 완성',
      ),
      description: bi(
        locale,
        'Keep every core screen legible and keyboard-accessible from 390px to 1920px.',
        '390px부터 1920px까지 모든 핵심 화면의 가독성과 키보드 접근성을 유지합니다.',
      ),
      periodLabel: '2026 Q4',
      startDate: '2026-10-01',
      dueDate: '2026-12-31',
      status: 'on_track',
      sortOrder: 0,
      archivedAt: null,
      createdAt: STORY_NOW - 30 * DAY,
      updatedAt: STORY_NOW - 2 * DAY,
    },
    progressPercent: 71,
    keyResults,
    latestCheckin,
    needsCheckin: true,
  };
  const allGoals = [primary, ...secondaryGoals(locale)];
  const byId = new Map(allGoals.map((one) => [one.goal.id, one]));

  const list: GoalList = {
    goals: allGoals,
    periods: ['2026 Q4'],
    activeCount: allGoals.length,
    activeLimit: 20,
  };
  const detailOf = (goalId: string): GoalDetail => {
    const view = byId.get(goalId) ?? primary;
    return {
      view,
      childGoalIds: view.goal.id === STORY_GOAL_ID ? [CHILD_GOAL_ID] : [],
      history: [
        { postedAt: STORY_NOW - 16 * DAY, progressPercent: 34, status: 'on_track' },
        { postedAt: STORY_NOW - 9 * DAY, progressPercent: 48, status: 'on_track' },
        {
          postedAt: STORY_NOW - 2 * DAY,
          progressPercent: view.progressPercent,
          status: view.goal.status === 'dropped' ? 'off_track' : view.goal.status,
        },
      ],
    };
  };

  return {
    list: () => Promise.resolve(list),
    get: (_ws, goalId) => Promise.resolve(detailOf(goalId)),
    create: () => Promise.resolve(primary),
    patch: () => Promise.resolve(primary),
    remove: () => Promise.resolve(),
    createKeyResult: () => Promise.resolve(firstKr),
    patchKeyResult: () => Promise.resolve(firstKr),
    removeKeyResult: () => Promise.resolve(),
    checkins: (_ws, goalId) =>
      Promise.resolve({ checkins: goalId === STORY_GOAL_ID ? checkins : [], nextCursor: null }),
    postCheckin: () => Promise.resolve({ checkin: latestCheckin, goal: primary }),
    removeCheckin: () => Promise.resolve(),
  };
}
