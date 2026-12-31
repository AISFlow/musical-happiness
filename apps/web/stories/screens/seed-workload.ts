/**
 * Two busy weeks on the roadmap board (`StoryExtras.workload`): the reader's cards over the days
 * to come, for the strip of the days ahead and for changing many at once, and cards in review
 * nobody has touched for weeks, which is where the board's insights find it stuck.
 */
import { spreadOrders } from '$lib/logic/card-places.ts';
import { createCard } from '$lib/logic/wire.ts';
import type { World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_BOARD_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  type StoryLocaleCode,
} from './ids.ts';

const DAY = 86_400_000;
/** The first number of these cards, past those of the board every story has. */
const FIRST_NUMBER = 101;

interface Work {
  readonly icon: string;
  readonly en: string;
  readonly ko: string;
  readonly status: 'backlog' | 'progress' | 'review';
  readonly priority: 'p0' | 'p1' | 'p2';
  /** The day of November it is due, where it has one. */
  readonly due?: number;
  /** Whose it is, where it is not the reader's. */
  readonly owner?: string;
  /** For how many days nobody has edited it. */
  readonly idle: number;
}

const WORK: readonly Work[] = [
  {
    icon: '📣',
    en: 'Write the launch announcement',
    ko: '출시 공지 글 쓰기',
    status: 'backlog',
    priority: 'p1',
    due: 16,
    idle: 1,
  },
  {
    icon: '🌐',
    en: 'Check the Korean onboarding copy',
    ko: '한국어 온보딩 문구 확인',
    status: 'progress',
    priority: 'p1',
    due: 17,
    idle: 1,
  },
  {
    icon: '🎬',
    en: 'Record the demo video',
    ko: '데모 영상 녹화',
    status: 'backlog',
    priority: 'p2',
    due: 17,
    idle: 2,
  },
  {
    icon: '🏋️',
    en: 'Load test the sync server',
    ko: '동기화 서버 부하 시험',
    status: 'progress',
    priority: 'p0',
    due: 18,
    idle: 0,
  },
  {
    icon: '🎤',
    en: 'Rehearse the launch talk',
    ko: '출시 발표 리허설',
    status: 'backlog',
    priority: 'p1',
    due: 20,
    idle: 2,
  },
  {
    icon: '💬',
    en: 'Answer the beta feedback',
    ko: '베타 의견에 답하기',
    status: 'progress',
    priority: 'p2',
    due: 20,
    idle: 1,
  },
  {
    icon: '🧾',
    en: 'Draft the first-quarter roadmap',
    ko: '1분기 로드맵 초안',
    status: 'backlog',
    priority: 'p2',
    due: 24,
    idle: 3,
  },
  {
    icon: '🔁',
    en: 'Prepare the retrospective',
    ko: '회고 준비',
    status: 'backlog',
    priority: 'p2',
    due: 25,
    idle: 3,
  },
  {
    icon: '📦',
    en: 'Decide on the export format',
    ko: '내보내기 형식 결정',
    status: 'review',
    priority: 'p1',
    owner: STORY_MEMBER_MINJUN_ID,
    idle: 33,
  },
  {
    icon: '🖍️',
    en: 'Approve the new icon set',
    ko: '새 아이콘 모음 승인',
    status: 'review',
    priority: 'p2',
    owner: STORY_MEMBER_SEOYEON_ID,
    idle: 21,
  },
  {
    icon: '🗝️',
    en: 'Agree on the keyboard map',
    ko: '단축키 배치 합의',
    status: 'review',
    priority: 'p2',
    owner: STORY_MEMBER_MINJUN_ID,
    idle: 17,
  },
];

export function seedWorkload(world: World, locale: StoryLocaleCode): void {
  const orders = spreadOrders(WORK.length);
  WORK.forEach((work, index) => {
    const number = FIRST_NUMBER + index;
    const owner = work.owner ?? STORY_READER_ID;
    const id = `01930000-0000-7000-8000-00000000c${number}`;
    world.blocks.set(id, {
      ...createCard({
        id,
        type: 'card',
        containerId: STORY_BOARD_ID,
        parentId: '',
        createdBy: STORY_READER_ID,
        modifiedBy: owner,
        title: bi(locale, work.en, work.ko),
        number,
        fields: {
          icon: work.icon,
          order: orders[index],
          properties: {
            status: work.status,
            priority: work.priority,
            owner,
            ...(work.due ? { due: { from: `2026-11-${work.due}` } } : {}),
          },
          contentOrder: [],
          isTemplate: false,
        },
        createdAt: STORY_NOW - (work.idle + 9) * DAY,
        updatedAt: STORY_NOW - work.idle * DAY,
      }),
      body: null,
    });
  });
  world.nextCardNumbers.set(STORY_BOARD_ID, FIRST_NUMBER + WORK.length);
}
