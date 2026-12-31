/**
 * Deterministic synthetic Journal (`journal-log`) for assembled FVOCI screen stories.
 */
import { createBoard, type Container } from '$lib/logic/wire.ts';
import { memberOf, type MemoryBackend } from '$lib/state/memory/backend.ts';
import type { StoredBlock, World } from '$lib/state/memory/world.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  bulletList,
  codeBlock,
  doc,
  heading,
  paragraph,
  STORY_CARD_IDS,
  STORY_JOURNAL_ENTRY_IDS,
  STORY_JOURNAL_ID,
  STORY_MEMBER_MINJUN_ID,
  STORY_MEMBER_SEOYEON_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  STORY_WIKI_PAGE_IDS,
  text,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

function todayJournalBody(locale: StoryLocaleCode): ReturnType<typeof doc> {
  return doc(
    heading(2, bi(locale, 'Highlights', '주요 변경 사항')),
    paragraph(
      bi(
        locale,
        'Assembled full-screen stories now render the real WorkspaceShellHost offline with deterministic time.',
        '완전 조립형 화면 스토리가 고정 시각과 오프라인 데이터로 실제 WorkspaceShellHost를 렌더링합니다.',
      ),
    ),
    bulletList([
      bi(
        locale,
        'Verified all 6 viewports from 390×844 to 1920×1080',
        '390×844부터 1920×1080까지 6개 뷰포트 검증',
      ),
      bi(
        locale,
        'Confirmed zero external network requests in offline maps',
        '오프라인 지도에서 외부 네트워크 요청 0건 확인',
      ),
    ]),
    codeBlock('sh', 'pnpm --filter web run storybook:site'),
    {
      type: 'paragraph',
      content: [
        text(bi(locale, 'Linked work: ', '연관 작업: ')),
        { type: 'reference', attrs: { id: STORY_CARD_IDS.releaseChecklist } },
        text(' · '),
        { type: 'reference', attrs: { id: STORY_WIKI_PAGE_IDS.overview } },
      ],
    },
  );
}

function buildJournalEntries(locale: StoryLocaleCode): StoredBlock[] {
  return [
    {
      id: STORY_JOURNAL_ENTRY_IDS.today,
      type: 'journal_entry',
      containerId: STORY_JOURNAL_ID,
      parentId: '',
      createdBy: STORY_READER_ID,
      modifiedBy: STORY_READER_ID,
      title: bi(locale, 'Six-viewport Storybook harness landed', '6-뷰포트 스토리북 하네스 구축'),
      fields: { recordedAt: STORY_NOW - 2 * HOUR, tags: ['storybook', 'responsive'] },
      body: todayJournalBody(locale),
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
            'Verified 90rem two-column transition for Today Hub and pane header controls. #responsive [[FVOCI Architecture Overview]]',
            '90rem 기준 오늘 허브 2열 전환과 패널 헤더 컨트롤을 검증했습니다. #responsive [[FVOCI 아키텍처 개요]]',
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
            'Disabled external geo tile lookups and cross-tab channels inside static preview worlds. #offline [[FVOCI Architecture Overview]]',
            '정적 프리뷰 월드에서 외부 지도 타일 요청과 탭 간 채널을 비활성화했습니다. #offline [[FVOCI 아키텍처 개요]]',
          ),
        ),
      ),
      createdAt: STORY_NOW - 3 * DAY,
      updatedAt: STORY_NOW - 3 * DAY,
    },
    {
      id: STORY_JOURNAL_ENTRY_IDS.sprintStart,
      type: 'journal_entry',
      containerId: STORY_JOURNAL_ID,
      parentId: '',
      createdBy: STORY_MEMBER_SEOYEON_ID,
      modifiedBy: STORY_MEMBER_SEOYEON_ID,
      title: bi(locale, 'Q4 visual token freeze', '4분기 시각 토큰 동결'),
      fields: { recordedAt: STORY_NOW - 5 * DAY, tags: ['design', 'a11y'] },
      body: doc(
        paragraph(
          bi(
            locale,
            'Finalized dark surface elevation steps and high-contrast option badges.',
            '다크 서피스 단계와 고대비 옵션 배지를 최종 확정했습니다.',
          ),
        ),
      ),
      createdAt: STORY_NOW - 5 * DAY,
      updatedAt: STORY_NOW - 5 * DAY,
    },
  ];
}

export function seedTeamJournal(world: World, locale: StoryLocaleCode): void {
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

  for (const entry of buildJournalEntries(locale)) world.blocks.set(entry.id, entry);
}

/** Seals the two oldest entries as they stand, as the record of an experiment is. */
export async function sealJournalEntries(
  world: World,
  backend: MemoryBackend,
  locale: StoryLocaleCode,
): Promise<void> {
  const revisions = await backend.journalRevisions();
  const note = bi(locale, 'Reviewed and signed off.', '검토를 마치고 확정함.');
  for (const id of [STORY_JOURNAL_ENTRY_IDS.earlier, STORY_JOURNAL_ENTRY_IDS.sprintStart]) {
    const entry = world.blocks.get(id);
    if (!entry) continue;
    const { body = null, createdBy, updatedAt } = entry;
    world.bodyVersions.set(id, {
      versions: [{ version: 1, keptAt: updatedAt, editors: [createdBy], body, cause: 'manual' }],
      unkept: new Set(),
      due: undefined,
    });
    await revisions.seal(STORY_JOURNAL_ID, id, 1, note);
  }
}
