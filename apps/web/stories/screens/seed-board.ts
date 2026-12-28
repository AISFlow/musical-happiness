/**
 * Deterministic synthetic product roadmap board (`board-roadmap`) with all 7
 * board views and rich card property schemas (`status`, `priority`, `owner`,
 * `due`, `before`, `tags`, `location`, `effort`), a rollup over the relation
 * and a formula over both.
 */
import { spreadOrders } from '$lib/logic/card-places.ts';
import {
  createBoard,
  createBoardView,
  TITLE_COLUMN_ID,
  type Container,
  type PropertyTemplate,
} from '$lib/logic/wire.ts';
import { memberOf } from '$lib/state/memory/backend.ts';
import type { World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_BOARD_ID,
  STORY_EFFORT_IDS,
  STORY_MEMBER_ALEX_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  STORY_VIEW_IDS,
  type StoryLocaleCode,
} from './ids.ts';
import { seedBoardCards, seedFlagshipExtras, seedTrashedCard } from './seed-board-cards.ts';
import { storyCanvasFields } from './seed-canvas.ts';
import { leadTimeFormula } from './story-computed.ts';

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
    cardProperties: roadmapProperties(locale),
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
  seedFlagshipExtras(world, locale);
  seedTrashedCard(world, locale);
}

function roadmapProperties(locale: StoryLocaleCode): PropertyTemplate[] {
  return [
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
    {
      id: 'tags',
      name: bi(locale, 'Tags', '태그'),
      type: 'multiSelect',
      options: [
        { id: 'ui', label: bi(locale, 'UI', 'UI'), color: 'blue' },
        { id: 'offline', label: bi(locale, 'Offline', '오프라인'), color: 'orange' },
        { id: 'mobile', label: bi(locale, 'Mobile', '모바일'), color: 'purple' },
        { id: 'a11y', label: bi(locale, 'Accessibility', '접근성'), color: 'green' },
      ],
    },
    { id: 'location', name: bi(locale, 'Location', '위치'), type: 'text', options: [] },
    ...effortProperties(locale),
  ];
}

/** A number, its sum over the cards a card depends on, and a formula of the two (`story-computed.ts`). */
function effortProperties(locale: StoryLocaleCode): PropertyTemplate[] {
  const effort = bi(locale, 'Effort (days)', '공수(일)');
  const upstream = bi(locale, 'Upstream effort', '선행 공수');
  return [
    { id: STORY_EFFORT_IDS.effort, name: effort, type: 'number', options: [] },
    {
      id: STORY_EFFORT_IDS.upstream,
      name: upstream,
      type: 'rollup',
      options: [],
      rollup: {
        source: 'relation',
        relationPropertyId: 'before',
        aggregate: 'sum',
        propertyId: STORY_EFFORT_IDS.effort,
      },
    },
    {
      id: STORY_EFFORT_IDS.lead,
      name: bi(locale, 'Lead time', '누적 공수'),
      type: 'formula',
      options: [],
      formula: leadTimeFormula(effort, upstream),
    },
  ];
}

function seedBoardViews(world: World, locale: StoryLocaleCode): void {
  const viewOrders = spreadOrders(7);
  const visibleGroups = ['backlog', 'progress', 'review', 'done', ''];
  const definitions: { id: string; title: string; fields: Record<string, unknown> }[] = [
    {
      id: STORY_VIEW_IDS.kanban,
      title: bi(locale, 'Board', '보드'),
      fields: {
        viewType: 'board',
        groupBy: 'status',
        shownProperties: ['priority', 'owner', 'due', 'tags'],
        visibleGroups,
      },
    },
    {
      id: STORY_VIEW_IDS.table,
      title: bi(locale, 'Table', '표'),
      fields: {
        viewType: 'table',
        groupBy: 'status',
        shownProperties: [
          'status',
          'priority',
          ...Object.values(STORY_EFFORT_IDS),
          'owner',
          'due',
          'tags',
          'location',
        ],
        columnCalculations: {
          [TITLE_COLUMN_ID]: 'count',
          priority: 'countNotEmpty',
          due: 'dateRange',
          [STORY_EFFORT_IDS.effort]: 'sum',
        },
      },
    },
    {
      id: STORY_VIEW_IDS.calendar,
      title: bi(locale, 'Calendar', '캘린더'),
      fields: { viewType: 'calendar', dateProperty: 'due', shownProperties: ['status', 'owner'] },
    },
    {
      id: STORY_VIEW_IDS.gallery,
      title: bi(locale, 'Gallery', '갤러리'),
      fields: { viewType: 'gallery', shownProperties: ['status', 'priority', 'due', 'tags'] },
    },
    {
      id: STORY_VIEW_IDS.gantt,
      title: bi(locale, 'Timeline', '타임라인'),
      fields: {
        viewType: 'gantt',
        groupBy: 'status',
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
        shownProperties: ['status', 'priority', 'tags'],
        ...storyCanvasFields(locale),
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
