/**
 * Deterministic synthetic cards, rich body content, comments, reactions,
 * activity lines, and soft-deleted trash for `board-roadmap`.
 */
import { spreadOrders } from '$lib/logic/card-places.ts';
import { createCard, relationLink } from '$lib/logic/wire.ts';
import type { CardActivityLine } from '$lib/state/activity-types.ts';
import type { StoredBlock, StoredCard, World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  bulletList,
  doc,
  heading,
  paragraph,
  STORY_BOARD_ID,
  STORY_CARD_IDS,
  STORY_EFFORT_IDS,
  STORY_MEMBER_ALEX_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  taskList,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

/**
 * The days each card takes, a number kept as it was typed: the table rolls them up over the
 * cards it depends on, reading the number that a text such as `3 days` begins with.
 */
const effortDays = (locale: StoryLocaleCode): Readonly<Record<string, string>> => ({
  [STORY_CARD_IDS.releaseChecklist]: bi(locale, '3 days', '3일'),
  [STORY_CARD_IDS.mobileDrawer]: '2.5',
  [STORY_CARD_IDS.offlineSync]: '4',
  [STORY_CARD_IDS.searchIndex]: '5',
  [STORY_CARD_IDS.designTokens]: '1.5',
  [STORY_CARD_IDS.fieldAudit]: '1',
  [STORY_CARD_IDS.undatedBacklog]: '2',
});

interface CardSpec {
  readonly id: string;
  readonly number: number;
  readonly icon: string;
  readonly title: string;
  readonly status: string;
  readonly priority: string;
  readonly owner: string;
  readonly due?: { from: string; to?: string };
  readonly before?: readonly string[];
  readonly tags: readonly string[];
  readonly location?: string;
  readonly body: ReturnType<typeof doc>;
}

function flagshipCardBody(locale: StoryLocaleCode): ReturnType<typeof doc> {
  return doc(
    heading(2, bi(locale, 'Launch Criteria', '출시 기준')),
    paragraph(
      bi(
        locale,
        'Verify all six layout viewports and bilingual contrast ratios before tagging the Q4 release.',
        '4분기 태그 발행 전 6개 뷰포트와 한영 대비 비율을 모두 검증합니다.',
      ),
    ),
    heading(3, bi(locale, 'Verification Checklist', '검증 체크리스트')),
    taskList([
      {
        label: bi(locale, 'Audit 390px compact drawer focus trap', '390px 서랍 포커스 갇힘 점검'),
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
        label: bi(locale, 'Sign off accessibility contrast report', '접근성 명도 대비 보고서 승인'),
        checked: false,
      },
    ]),
    heading(3, bi(locale, 'Rollout Notes', '배포 참고')),
    bulletList([
      bi(
        locale,
        'Keep compact and comfortable density spacing consistent across dialogs.',
        '대화상자 전반에서 촘촘/넉넉 밀도 간격을 일관되게 유지합니다.',
      ),
      bi(
        locale,
        'Capture visual verification across light and dark OKLCH themes.',
        '라이트·다크 OKLCH 테마 양쪽의 시각 검증을 완료합니다.',
      ),
    ]),
  );
}

function coreCardSpecs(locale: StoryLocaleCode): CardSpec[] {
  return [
    {
      id: STORY_CARD_IDS.releaseChecklist,
      number: 1,
      icon: '🚀',
      title: bi(locale, 'Finalize Q4 release checklist', '4분기 출시 체크리스트 최종 점검'),
      status: 'progress',
      priority: 'p0',
      owner: STORY_READER_ID,
      due: { from: '2026-11-11', to: '2026-11-13' },
      tags: ['ui', 'offline', 'a11y'],
      location: '37.5665, 126.9780; 37.5519, 126.9918',
      body: flagshipCardBody(locale),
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
      tags: ['mobile', 'a11y'],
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
      tags: ['offline'],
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
      tags: ['offline'],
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
  ];
}

function extraCardSpecs(locale: StoryLocaleCode): CardSpec[] {
  return [
    {
      id: STORY_CARD_IDS.designTokens,
      number: 5,
      icon: '🎨',
      title: bi(locale, 'Lock OKLCH dark surface tokens', 'OKLCH 다크 서피스 토큰 확정'),
      status: 'done',
      priority: 'p1',
      owner: STORY_MEMBER_SEOYEON_ID,
      due: { from: '2026-11-06', to: '2026-11-09' },
      tags: ['ui', 'a11y'],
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
        'Q4 release candidate milestone sign-off',
        '4분기 릴리즈 후보 마일스톤 승인',
      ),
      status: 'review',
      priority: 'p2',
      owner: STORY_READER_ID,
      due: { from: '2026-11-14', to: '2026-11-14' },
      before: [STORY_CARD_IDS.releaseChecklist],
      tags: ['ui'],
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
    {
      id: STORY_CARD_IDS.undatedBacklog,
      number: 7,
      icon: '⌨️',
      title: bi(locale, 'Explore keyboard chord palette', '키보드 단축키 팔레트 탐색'),
      status: 'backlog',
      priority: 'p2',
      owner: STORY_MEMBER_ALEX_ID,
      tags: ['ui', 'a11y'],
      body: doc(
        paragraph(
          bi(
            locale,
            'Unscheduled backlog idea for quick container switching without leaving the keyboard.',
            '키보드에서 손을 떼지 않고 컨테이너를 전환하는 일정 미정 백로그 아이디어.',
          ),
        ),
      ),
    },
  ];
}

export function seedBoardCards(world: World, locale: StoryLocaleCode): void {
  const specs = [...coreCardSpecs(locale), ...extraCardSpecs(locale)];
  const orders = spreadOrders(specs.length);
  const effort = effortDays(locale);

  specs.forEach((spec, index) => {
    const properties: Record<string, unknown> = {
      status: spec.status,
      priority: spec.priority,
      owner: spec.owner,
      tags: [...spec.tags],
      [STORY_EFFORT_IDS.effort]: effort[spec.id],
      ...(spec.due ? { due: spec.due } : {}),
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
}

export function seedFlagshipExtras(world: World, locale: StoryLocaleCode): void {
  const comments: StoredBlock[] = [
    {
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
    },
    {
      id: 'comment-roadmap-2',
      type: 'comment',
      containerId: STORY_BOARD_ID,
      parentId: STORY_CARD_IDS.releaseChecklist,
      createdBy: STORY_MEMBER_SEOYEON_ID,
      modifiedBy: STORY_MEMBER_SEOYEON_ID,
      title: '',
      fields: {},
      body: doc(
        paragraph(
          bi(
            locale,
            'Contrast audit passed on both compact and comfortable densities in dark mode.',
            '다크 모드의 촘촘·넉넉 밀도 모두 명도 대비 점검을 통과했습니다.',
          ),
        ),
      ),
      createdAt: STORY_NOW - HOUR,
      updatedAt: STORY_NOW - HOUR,
    },
  ];
  for (const comment of comments) world.blocks.set(comment.id, comment);

  world.reactions.set(STORY_CARD_IDS.releaseChecklist, [
    { emoji: '👍', userIds: [STORY_READER_ID, STORY_MEMBER_SEOYEON_ID] },
    { emoji: '🎉', userIds: [STORY_MEMBER_MINJUN_ID] },
  ]);

  const activity: CardActivityLine[] = [
    {
      id: 'act-release-1',
      kind: 'created',
      propertyId: null,
      before: null,
      after: null,
      actorId: STORY_READER_ID,
      actorTokenName: null,
      createdAt: STORY_NOW - 10 * DAY,
      updatedAt: STORY_NOW - 10 * DAY,
    },
    {
      id: 'act-release-2',
      kind: 'property',
      propertyId: 'priority',
      before: 'p1',
      after: 'p0',
      actorId: STORY_MEMBER_MINJUN_ID,
      actorTokenName: null,
      createdAt: STORY_NOW - 4 * DAY,
      updatedAt: STORY_NOW - 4 * DAY,
    },
    {
      id: 'act-release-3',
      kind: 'property',
      propertyId: 'status',
      before: 'backlog',
      after: 'progress',
      actorId: STORY_READER_ID,
      actorTokenName: null,
      createdAt: STORY_NOW - 2 * DAY,
      updatedAt: STORY_NOW - 2 * DAY,
    },
  ];
  world.cardEvents.set(STORY_CARD_IDS.releaseChecklist, activity);
}

export function seedTrashedCard(world: World, locale: StoryLocaleCode): void {
  const trashed: StoredCard = {
    ...createCard({
      id: STORY_CARD_IDS.trashedDraft,
      type: 'card',
      containerId: STORY_BOARD_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Archived Q3 telemetry spike', '보관된 3분기 탐색 초안'),
      number: 8,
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
