/**
 * A journal revision as a board (`board-revision`), for the story that opens the R&R studio
 * on it: what an editor and two reviewers asked, how far each answer is, and where the
 * manuscript changed. The paper, the reviewers and their words are all made up.
 */
import type { DocNode } from '$lib/editor/schema.ts';
import { spreadOrders } from '$lib/logic/card-places.ts';
import {
  SEVERITY_LABELS,
  SOURCE_LABELS,
  type RnrSeverity,
  type RnrSource,
  type RnrStage,
} from '$lib/logic/rnr-schema.ts';
import { HEADINGS_EN, HEADINGS_KO } from '$lib/logic/rnr-sections.ts';
import {
  createBoard,
  createBoardView,
  createCard,
  type PropertyColor,
  type PropertyTemplate,
} from '$lib/logic/wire.ts';
import { memberOf } from '$lib/state/memory/backend.ts';
import type { StoredCard, World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  blockquote,
  doc,
  heading,
  paragraph,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  STORY_RNR_BOARD_ID,
  STORY_RNR_VIEW_ID,
  STORY_TEAM_WS_ID,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

interface ItemSpec {
  readonly code: string;
  readonly source: RnrSource;
  readonly severity: RnrSeverity;
  readonly stage: RnrStage;
  readonly owner: string;
  readonly title: string;
  readonly comment: string;
  /** What the authors answer; left out where nothing is written yet. */
  readonly response?: string;
  readonly location?: string;
}

function editorItems(locale: StoryLocaleCode): ItemSpec[] {
  return [
    {
      code: 'E.1',
      source: 'editor',
      severity: 'major',
      stage: 'answered',
      owner: STORY_READER_ID,
      title: bi(locale, 'State the contribution up front', '기여를 앞부분에 밝힐 것'),
      comment: bi(
        locale,
        'The introduction should say what the interface makes possible that earlier work did not.',
        '서론에서 이 인터페이스가 앞선 연구와 달리 무엇을 가능하게 하는지 밝혀 주십시오.',
      ),
      response: bi(
        locale,
        'We now open with the three guarantees and name the earlier systems each goes beyond.',
        '세 가지 보장을 첫머리에 두고, 각각 어떤 기존 시스템을 넘어서는지 적었습니다.',
      ),
      location: bi(locale, 'Section 1, p. 2', '1절, 2쪽'),
    },
  ];
}

function firstReviewerItems(locale: StoryLocaleCode): ItemSpec[] {
  return [
    {
      code: 'R1.1',
      source: 'reviewer1',
      severity: 'major',
      stage: 'revised',
      owner: STORY_READER_ID,
      title: bi(locale, 'Describe how conflicts are shown', '충돌을 어떻게 보여 주는지 설명할 것'),
      comment: bi(
        locale,
        'It is unclear what a reader sees when two people change the same line offline.',
        '두 사람이 오프라인에서 같은 줄을 고쳤을 때 독자가 무엇을 보게 되는지 분명하지 않습니다.',
      ),
      response: bi(
        locale,
        'A new figure walks through one conflict from both devices, step by step.',
        '한 충돌을 두 기기에서 단계별로 따라가는 그림을 새로 넣었습니다.',
      ),
      location: bi(locale, 'Section 4.2, Figure 3', '4.2절, 그림 3'),
    },
    {
      code: 'R1.2',
      source: 'reviewer1',
      severity: 'minor',
      stage: 'answered',
      owner: STORY_MEMBER_MINJUN_ID,
      title: bi(locale, 'Define causal order', '인과 순서를 정의할 것'),
      comment: bi(
        locale,
        'Please define causal order before it is used in Section 3.',
        '3절에서 쓰기 전에 인과 순서를 먼저 정의해 주십시오.',
      ),
      response: bi(
        locale,
        'The definition now stands at the start of Section 3, with an example.',
        '3절 첫머리에 예시와 함께 정의를 두었습니다.',
      ),
      location: bi(locale, 'Section 3.1, p. 6', '3.1절, 6쪽'),
    },
  ];
}

function secondReviewerItems(locale: StoryLocaleCode): ItemSpec[] {
  return [
    {
      code: 'R2.1',
      source: 'reviewer2',
      severity: 'major',
      stage: 'analysis',
      owner: STORY_MEMBER_SEOYEON_ID,
      title: bi(locale, 'Report how many people took part', '참여 인원을 보고할 것'),
      comment: bi(
        locale,
        'The field study needs the number of participants and how they were recruited.',
        '현장 연구의 참여자 수와 모집 방법이 필요합니다.',
      ),
    },
    {
      code: 'R2.2',
      source: 'reviewer2',
      severity: 'editorial',
      stage: 'todo',
      owner: STORY_MEMBER_MINJUN_ID,
      title: bi(locale, 'Fix the labels of Figure 5', '그림 5의 표기를 고칠 것'),
      comment: bi(
        locale,
        'The labels of Figure 5 are too small to read in print.',
        '그림 5의 글자가 인쇄하면 읽기 어려울 만큼 작습니다.',
      ),
    },
  ];
}

const SOURCES: readonly (readonly [RnrSource, PropertyColor])[] = [
  ['editor', 'purple'],
  ['reviewer1', 'blue'],
  ['reviewer2', 'orange'],
];
const SEVERITIES: readonly (readonly [RnrSeverity, PropertyColor])[] = [
  ['major', 'red'],
  ['minor', 'yellow'],
  ['editorial', 'gray'],
];

/** The six properties the studio finds an R&R board by, named as it reads them. */
function revisionProperties(locale: StoryLocaleCode): PropertyTemplate[] {
  return [
    {
      id: 'source',
      name: bi(locale, 'Reviewer', '심사자'),
      type: 'select',
      options: SOURCES.map(([id, color]) => ({ id, label: SOURCE_LABELS[id], color })),
    },
    { id: 'code', name: bi(locale, 'Code', '항목 번호'), type: 'text', options: [] },
    {
      id: 'severity',
      name: bi(locale, 'Severity', '구분'),
      type: 'select',
      options: SEVERITIES.map(([id, color]) => ({ id, label: SEVERITY_LABELS[id], color })),
    },
    {
      id: 'stage',
      name: bi(locale, 'Response status', '대응 상태'),
      type: 'select',
      options: [
        { id: 'todo', label: bi(locale, 'Not started', '미착수'), color: 'gray' },
        { id: 'analysis', label: bi(locale, 'Analysis', '분석/추가분석'), color: 'orange' },
        { id: 'revised', label: bi(locale, 'Revised', '원고 반영'), color: 'blue' },
        { id: 'answered', label: bi(locale, 'Answered', '답변 완료'), color: 'green' },
      ],
    },
    {
      id: 'location',
      name: bi(locale, 'Manuscript location', '원고 반영 위치'),
      type: 'text',
      options: [],
    },
    { id: 'owner', name: bi(locale, 'Owner', '담당자'), type: 'person', options: [] },
  ];
}

function itemBody(item: ItemSpec, locale: StoryLocaleCode): DocNode {
  const names = locale === 'ko' ? HEADINGS_KO : HEADINGS_EN;
  return doc(
    heading(2, names.comment),
    blockquote(paragraph(item.comment)),
    heading(2, names.response),
    item.response === undefined ? { type: 'paragraph' } : paragraph(item.response),
  );
}

function seedItems(world: World, locale: StoryLocaleCode): number {
  const items = [
    ...editorItems(locale),
    ...firstReviewerItems(locale),
    ...secondReviewerItems(locale),
  ];
  const orders = spreadOrders(items.length);
  for (const [index, item] of items.entries()) {
    const { code, source, severity, stage, owner, location } = item;
    const card: StoredCard = {
      ...createCard({
        id: `01930000-0000-7000-8000-00000000c1${String(index + 1).padStart(2, '0')}`,
        type: 'card',
        containerId: STORY_RNR_BOARD_ID,
        parentId: '',
        createdBy: STORY_READER_ID,
        modifiedBy: owner,
        title: item.title,
        number: index + 1,
        fields: {
          order: orders[index],
          properties: { source, code, severity, stage, owner, ...(location ? { location } : {}) },
          contentOrder: [],
          isTemplate: false,
        },
        createdAt: STORY_NOW - 6 * DAY,
        updatedAt: STORY_NOW - (index + 2) * HOUR,
      }),
      body: itemBody(item, locale),
    };
    world.blocks.set(card.id, card);
  }
  return items.length;
}

export function seedRevisionBoard(world: World, locale: StoryLocaleCode): void {
  const made = {
    createdBy: STORY_READER_ID,
    modifiedBy: STORY_READER_ID,
    createdAt: STORY_NOW - 6 * DAY,
    updatedAt: STORY_NOW - HOUR,
  };
  world.containers.set(STORY_RNR_BOARD_ID, {
    ...createBoard(),
    ...made,
    id: STORY_RNR_BOARD_ID,
    workspaceId: STORY_TEAM_WS_ID,
    visibility: 'open',
    kind: 'board',
    minimumRole: 'editor',
    title: bi(locale, 'Revision · Local-First Interfaces', '수정본 · 로컬 우선 인터페이스'),
    description: '',
    icon: '🎓',
    cardProperties: revisionProperties(locale),
  });
  world.members.set(STORY_RNR_BOARD_ID, [
    memberOf(STORY_RNR_BOARD_ID, STORY_READER_ID, 'admin'),
    memberOf(STORY_RNR_BOARD_ID, STORY_MEMBER_MINJUN_ID, 'editor'),
    memberOf(STORY_RNR_BOARD_ID, STORY_MEMBER_SEOYEON_ID, 'editor'),
  ]);
  const view = createBoardView({
    ...made,
    id: STORY_RNR_VIEW_ID,
    type: 'view',
    containerId: STORY_RNR_BOARD_ID,
    parentId: '',
    title: bi(locale, 'Items', '항목'),
    fields: {
      viewType: 'table',
      groupBy: 'source',
      shownProperties: ['code', 'severity', 'stage', 'location', 'owner'],
      order: spreadOrders(1)[0],
    },
  });
  world.blocks.set(view.id, view);
  world.nextCardNumbers.set(STORY_RNR_BOARD_ID, seedItems(world, locale) + 1);
}
