/**
 * Deterministic synthetic Engineering Handbook Wiki (`wiki-handbook`) with a
 * 3-level nested page tree, H2/H3 outline headings, callouts, code blocks,
 * a formula, dividers that part its overview into slides, and cross-references
 * / backlinks.
 */
import type { DocNode } from '$lib/editor/schema.ts';
import { spreadOrders } from '$lib/logic/card-places.ts';
import { createBoard, type Container } from '$lib/logic/wire.ts';
import { memberOf } from '$lib/state/memory/backend.ts';
import type { StoredBlock, World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  blockMath,
  blockquote,
  bulletList,
  callout,
  codeBlock,
  divider,
  doc,
  heading,
  paragraph,
  STORY_CARD_IDS,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  STORY_STUDIO_FILE_ID,
  STORY_STUDIO_NOTES_FILE_ID,
  STORY_TEAM_WS_ID,
  STORY_WIKI_ID,
  STORY_WIKI_PAGE_IDS,
  taskList,
  text,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

/** The page as a talk: a divider parts each slide from the next, and one has a note for the speaker. */
function overviewBody(locale: StoryLocaleCode): ReturnType<typeof doc> {
  return doc(
    ...boundariesSlides(locale),
    divider(),
    ...layoutSlide(locale),
    divider(),
    ...searchSlide(locale),
    divider(),
    ...referencesSlide(locale),
  );
}

function boundariesSlides(locale: StoryLocaleCode): DocNode[] {
  return [
    heading(2, bi(locale, 'Workspace Boundaries', '워크스페이스 경계')),
    paragraph(
      bi(
        locale,
        'Every organization table is isolated by row-level security, while personal spaces stay strictly private.',
        '모든 조직 테이블은 행 수준 보안으로 격리되며 개인 공간은 완전히 비공개로 유지됩니다.',
      ),
    ),
    callout(
      'info',
      paragraph(
        bi(
          locale,
          'FVOCI separates shared organization containers from personal spaces at every storage and UI boundary.',
          'FVOCI는 모든 저장소 및 UI 경계에서 공유 조직 컨테이너와 개인 공간을 엄격하게 분리합니다.',
        ),
      ),
    ),
    divider(),
    heading(3, bi(locale, 'Tenant Isolation Rules', '테넌트 격리 규칙')),
    codeBlock(
      'sql',
      '-- Every tenant query runs inside an org_wall transaction\nSELECT id, title FROM containers WHERE workspace_id = $1;',
    ),
  ];
}

function layoutSlide(locale: StoryLocaleCode): DocNode[] {
  return [
    heading(2, bi(locale, 'Responsive Layout Tiers', '반응형 레이아웃 단계')),
    bulletList([
      bi(
        locale,
        'Compact (< 600px or height < 500px): slide-in drawer and bottom sheets',
        '컴팩트 (< 600px 또는 높이 < 500px): 서랍과 바텀 시트',
      ),
      bi(
        locale,
        'Medium (600–839px): narrow sidebar strip and side panels',
        '미디엄 (600–839px): 사이드바 스트립과 측면 패널',
      ),
      bi(
        locale,
        'Wide (≥ 1440px): two-column Today Hub and side outline with local graph',
        '와이드 (≥ 1440px): 2열 오늘 허브 및 우측 목차·로컬 그래프',
      ),
    ]),
    heading(3, bi(locale, 'Pane Column Breakpoints', '패널 열 분기점')),
    paragraph(
      bi(
        locale,
        'Container queries at 544px, 704px, and 992px switch navigation rails and board controls without reloading state.',
        '544px, 704px, 992px 컨테이너 쿼리가 상태를 유지한 채 내비게이션 레일과 보드 도구를 전환합니다.',
      ),
    ),
  ];
}

function searchSlide(locale: StoryLocaleCode): DocNode[] {
  return [
    heading(2, bi(locale, 'How Search Ranks', '검색 순위를 매기는 법')),
    paragraph(
      bi(
        locale,
        'Keyword and meaning are ranked apart, then joined by reciprocal rank:',
        '낱말과 뜻의 순위를 따로 매긴 뒤 순위의 역수로 합칩니다:',
      ),
    ),
    blockMath(
      String.raw`\operatorname{score}(d) = \sum_{r \in R} \frac{1}{k + r(d)}, \quad k = 60`,
    ),
    blockquote(
      paragraph(
        bi(
          locale,
          'Note: ask the room for a query their last tool could not answer.',
          '노트: 예전 도구로 찾지 못했던 검색어를 청중에게 물어본다.',
        ),
      ),
    ),
  ];
}

function referencesSlide(locale: StoryLocaleCode): DocNode[] {
  return [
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
  ];
}

function childPages(locale: StoryLocaleCode, orders: readonly string[]): StoredBlock[] {
  return [
    {
      id: STORY_WIKI_PAGE_IDS.architecture,
      type: 'page',
      containerId: STORY_WIKI_ID,
      parentId: STORY_WIKI_PAGE_IDS.overview,
      createdBy: STORY_MEMBER_MINJUN_ID,
      modifiedBy: STORY_MEMBER_MINJUN_ID,
      title: bi(locale, 'Data & Sync Layer', '데이터 및 동기화 계층'),
      fields: { icon: '🧱', order: orders[0] },
      body: doc(heading(2, bi(locale, 'Local-First State', '로컬 우선 상태 관리')), {
        type: 'paragraph',
        content: [
          text(bi(locale, 'Extends the boundaries defined in ', '이 문서는 ')),
          { type: 'reference', attrs: { id: STORY_WIKI_PAGE_IDS.overview } },
          text(
            bi(
              locale,
              ' and reconciles WebSocket deltas against the active workspace epoch.',
              '에서 정의한 경계를 확장하고 활성 워크스페이스 세대 기준으로 델타를 병합합니다.',
            ),
          ),
        ],
      }),
      createdAt: STORY_NOW - 18 * DAY,
      updatedAt: STORY_NOW - 2 * DAY,
    },
    {
      id: STORY_WIKI_PAGE_IDS.syncProtocol,
      type: 'page',
      containerId: STORY_WIKI_ID,
      parentId: STORY_WIKI_PAGE_IDS.architecture,
      createdBy: STORY_MEMBER_MINJUN_ID,
      modifiedBy: STORY_MEMBER_MINJUN_ID,
      title: bi(locale, 'Delta Retry Protocol', '델타 재시도 규약'),
      fields: { icon: '🔁', order: orders[0] },
      body: doc(heading(2, bi(locale, 'Causal Ordering', '인과 순서 보장')), {
        type: 'paragraph',
        content: [
          text(bi(locale, 'Paired with ', '연계 작업: ')),
          { type: 'reference', attrs: { id: STORY_CARD_IDS.offlineSync } },
          text(bi(locale, ' and ', ' 및 ')),
          { type: 'reference', attrs: { id: STORY_WIKI_PAGE_IDS.overview } },
          text('.'),
        ],
      }),
      createdAt: STORY_NOW - 16 * DAY,
      updatedAt: STORY_NOW - DAY,
    },
    {
      id: STORY_WIKI_PAGE_IDS.conventions,
      type: 'page',
      containerId: STORY_WIKI_ID,
      parentId: STORY_WIKI_PAGE_IDS.overview,
      createdBy: STORY_MEMBER_SEOYEON_ID,
      modifiedBy: STORY_MEMBER_SEOYEON_ID,
      title: bi(locale, 'UI & Accessibility Guide', 'UI 및 접근성 가이드'),
      fields: { icon: '♿', order: orders[1] },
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
  ];
}

export function seedHandbookWiki(world: World, locale: StoryLocaleCode): void {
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
      body: overviewBody(locale),
      createdAt: STORY_NOW - 20 * DAY,
      updatedAt: STORY_NOW - 3 * HOUR,
    },
    ...childPages(locale, childOrders),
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
        {
          type: 'paragraph',
          content: [
            text(bi(locale, 'Follow the layout checklist in ', '레이아웃 기준은 ')),
            { type: 'reference', attrs: { id: STORY_WIKI_PAGE_IDS.overview } },
            text(bi(locale, ' before tagging.', '을 확인한 뒤 태그를 생성합니다.')),
          ],
        },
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
  seedStudioFiles(world, locale);
}

function seedStudioFiles(world: World, locale: StoryLocaleCode): void {
  const briefContent = bi(
    locale,
    [
      '# FVOCI Responsive Architecture Brief',
      '',
      '## Layout Breakpoints',
      '- Compact (`390×844` / `844×390`): drawer sidebar, full-screen dialogs.',
      '- Medium (`768×1024`): rail strip with floating drawer.',
      '- Expanded (`1024×768`+): fixed sidebar and split detail panes.',
      '',
      '## Verification Checklist',
      '- Zero network requests inside Storybook preview worlds.',
      '- Consistent `compact` and `comfortable` touch targets.',
    ].join('\n'),
    [
      '# FVOCI 반응형 아키텍처 브리프',
      '',
      '## 레이아웃 분기점',
      '- 좁은 화면 (`390×844` / `844×390`): 서랍 사이드바 및 전체 화면 다이얼로그.',
      '- 중간 화면 (`768×1024`): 아이콘 레일 및 서랍.',
      '- 넓은 화면 (`1024×768` 이상): 고정 사이드바 및 분할 상세 패널.',
      '',
      '## 검증 체크리스트',
      '- 스토리북 프리뷰에서 외부 네트워크 요청 0건 유지.',
      '- 촘촘하게·넉넉하게 밀도별 터치 영역 일관성 확인.',
    ].join('\n'),
  );
  const briefBlob = new Blob([briefContent], { type: 'text/markdown' });
  world.files.set(STORY_STUDIO_FILE_ID, {
    fileId: STORY_STUDIO_FILE_ID,
    containerId: STORY_WIKI_ID,
    name: 'architecture-brief.md',
    size: briefBlob.size,
    contentType: 'text/markdown',
    blob: briefBlob,
    createdAt: STORY_NOW - 4 * DAY,
    createdBy: STORY_READER_ID,
    versions: [
      {
        version: 1,
        createdAt: STORY_NOW - 4 * DAY,
        createdBy: STORY_READER_ID,
        size: Math.max(64, briefBlob.size - 48),
        restoredFrom: null,
        blob: new Blob(['# FVOCI Responsive Architecture Brief\n\nInitial outline.\n'], {
          type: 'text/markdown',
        }),
      },
      {
        version: 2,
        createdAt: STORY_NOW - 2 * HOUR,
        createdBy: STORY_MEMBER_MINJUN_ID,
        size: briefBlob.size,
        restoredFrom: null,
        blob: briefBlob,
      },
    ],
  });

  const notesContent = bi(
    locale,
    '# Release Notes Draft\n\n## Highlights\n- Full-screen 6-viewport Storybook gallery.\n',
    '# 릴리스 노트 초안\n\n## 주요 변경\n- 6-뷰포트 스토리북 전체 화면 갤러리 구축.\n',
  );
  const notesBlob = new Blob([notesContent], { type: 'text/markdown' });
  world.files.set(STORY_STUDIO_NOTES_FILE_ID, {
    fileId: STORY_STUDIO_NOTES_FILE_ID,
    containerId: STORY_WIKI_ID,
    name: 'release-notes.md',
    size: notesBlob.size,
    contentType: 'text/markdown',
    blob: notesBlob,
    createdAt: STORY_NOW - 2 * DAY,
    createdBy: STORY_MEMBER_SEOYEON_ID,
  });
}
