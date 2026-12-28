/**
 * Deterministic zero-network `LibraryApi` stub with synthetic academic papers,
 * authors, venues, DOIs, citekeys, and citation backlinks (zero PDF fetches).
 */
import type { LibraryApi, LibraryItemView, PaperBacklinkView } from '$lib/state/library-types.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_BOARD_ID,
  STORY_CARD_IDS,
  STORY_MEMBER_MINJUN_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  STORY_WIKI_ID,
  STORY_WIKI_PAGE_IDS,
  type StoryLocaleCode,
} from './ids.ts';
import { storyAnnotations } from './story-library-marks.ts';

const DAY = 86_400_000;

function storyPapers(locale: StoryLocaleCode): [LibraryItemView, ...LibraryItemView[]] {
  return [
    {
      ownerId: STORY_READER_ID,
      libraryId: 'lib-story',
      itemKey: 'PAPER001',
      visibility: 'workspace',
      workspaceId: STORY_TEAM_WS_ID,
      isOwner: true,
      canOpenFile: false,
      title: bi(
        locale,
        'Local-First Collaborative Interfaces for Knowledge Work',
        '지식 작업을 위한 로컬 우선 협업 인터페이스',
      ),
      authors: [
        { family: 'Kim', given: 'Hana' },
        { family: 'Lee', given: 'Minjun' },
      ],
      year: 2026,
      doi: '10.1000/fvoci.2026.01',
      venue: 'FVOCI Technical Reports',
      citekey: 'kim2026localfirst',
      davNodeId: null,
      fileName: 'kim2026localfirst.pdf',
      pageCount: 14,
      pieceKind: 'page',
      ingestStatus: 'done',
      skipReason: null,
      backlinkCount: 2,
      createdAt: STORY_NOW - 14 * DAY,
      updatedAt: STORY_NOW - 2 * DAY,
    },
    {
      ownerId: STORY_MEMBER_MINJUN_ID,
      libraryId: 'lib-story',
      itemKey: 'PAPER002',
      visibility: 'workspace',
      workspaceId: STORY_TEAM_WS_ID,
      isOwner: false,
      canOpenFile: false,
      title: bi(
        locale,
        'Hybrid Bigram and Dense Retrieval for Bilingual Wikis',
        '한영 위키를 위한 바이그램·밀집 벡터 하이브리드 검색',
      ),
      authors: [
        { family: 'Lee', given: 'Minjun' },
        { family: 'Park', given: 'Seoyeon' },
      ],
      year: 2025,
      doi: '10.1000/fvoci.2025.09',
      venue: 'Workshop on Information Systems',
      citekey: 'lee2025hybrid',
      davNodeId: null,
      fileName: 'lee2025hybrid.pdf',
      pageCount: 10,
      pieceKind: 'page',
      ingestStatus: 'done',
      skipReason: null,
      backlinkCount: 1,
      createdAt: STORY_NOW - 18 * DAY,
      updatedAt: STORY_NOW - 4 * DAY,
    },
    {
      ownerId: STORY_READER_ID,
      libraryId: 'lib-story',
      itemKey: 'PAPER003',
      visibility: 'owner',
      workspaceId: STORY_TEAM_WS_ID,
      isOwner: true,
      canOpenFile: false,
      title: bi(
        locale,
        'Spaced Repetition Scheduling with FSRS-5 in Team Courses',
        '팀 스터디 코스에서의 FSRS-5 간격 반복 스케줄링',
      ),
      authors: [{ family: 'Rivera', given: 'Alex' }],
      year: 2026,
      doi: '10.1000/fvoci.2026.04',
      venue: 'Learning Systems Quarterly',
      citekey: 'rivera2026fsrs',
      davNodeId: null,
      fileName: 'rivera2026fsrs.pdf',
      pageCount: 18,
      pieceKind: 'page',
      ingestStatus: 'done',
      skipReason: null,
      backlinkCount: 0,
      createdAt: STORY_NOW - 10 * DAY,
      updatedAt: STORY_NOW - 3 * DAY,
    },
  ];
}

function storyPaperBacklinks(locale: StoryLocaleCode): PaperBacklinkView[] {
  return [
    {
      citationId: 'cite-wiki-overview',
      workspaceId: STORY_TEAM_WS_ID,
      containerId: STORY_WIKI_ID,
      containerTitle: bi(locale, 'Engineering Handbook', '엔지니어링 핸드북'),
      blockId: STORY_WIKI_PAGE_IDS.overview,
      blockTitle: bi(locale, 'FVOCI Architecture Overview', 'FVOCI 아키텍처 개요'),
      targetKind: 'wiki_page',
      pageNumber: 4,
      quote: bi(
        locale,
        'Stores reconcile deltas against the active workspace epoch.',
        '스토어는 활성 워크스페이스 세대 기준으로 델타를 병합한다.',
      ),
      createdAt: STORY_NOW - 3 * DAY,
      inline: true,
    },
    {
      citationId: 'cite-board-checklist',
      workspaceId: STORY_TEAM_WS_ID,
      containerId: STORY_BOARD_ID,
      containerTitle: bi(locale, 'FVOCI Product Roadmap', 'FVOCI 제품 로드맵'),
      blockId: STORY_CARD_IDS.releaseChecklist,
      blockTitle: bi(locale, 'Finalize Q4 release checklist', '4분기 출시 체크리스트 최종 점검'),
      targetKind: 'card',
      pageNumber: 9,
      quote: null,
      createdAt: STORY_NOW - 2 * DAY,
      inline: false,
    },
  ];
}

export function createStoryLibraryApi(locale: StoryLocaleCode): LibraryApi {
  const papers = storyPapers(locale);
  const backlinks = storyPaperBacklinks(locale);
  const [firstPaper] = papers;
  const byKey = new Map(papers.map((one) => [one.itemKey, one]));

  return {
    listItems: (_ws, query) => {
      const scope = query?.scope;
      const filtered =
        scope === 'mine'
          ? papers.filter((one) => one.isOwner)
          : scope === 'shared'
            ? papers.filter((one) => one.visibility === 'workspace')
            : papers;
      return Promise.resolve({ items: filtered, total: filtered.length });
    },
    getItemDetail: (_ws, itemKey) => {
      const item = byKey.get(itemKey) ?? firstPaper;
      return Promise.resolve({
        item,
        backlinks: item.itemKey === firstPaper.itemKey ? backlinks : backlinks.slice(0, 1),
      });
    },
    batchUpdateVisibility: () => Promise.resolve({ updated: 0, rekeyed: [] }),
    searchPapers: () => Promise.resolve({ hits: [], queryCut: false, vectors: 'vectors_off' }),
    readPages: () =>
      Promise.resolve({
        davNodeId: '',
        item: firstPaper,
        pages: [],
        totalPages: 14,
        truncated: false,
      }),
    downloadFile: () => Promise.resolve({ bytes: new Blob([]), name: 'kim2026localfirst.pdf' }),
    ingestIdentifier: () => Promise.resolve({ item: firstPaper, pdfQueued: false }),
    importBibliography: () => Promise.resolve({ imported: 0, updated: 0, skipped: 0, items: [] }),
    listBacklinks: () => Promise.resolve({ backlinks }),
    similarPapers: () => Promise.resolve({ hits: [], vectors: 'vectors_off' }),
    listCardCitations: () => Promise.resolve([]),
    createCardCitation: () => Promise.reject(new Error('static story')),
    deleteCardCitation: () => Promise.resolve(),
    listAnnotations: (_ws, query) =>
      Promise.resolve({
        annotations: papers
          .filter((one) => query?.itemKey === undefined || one.itemKey === query.itemKey)
          .flatMap((one) => storyAnnotations(one, locale)),
        nextCursor: null,
      }),
    resolveCitekeys: (_ws, keys) =>
      Promise.resolve({
        citations: keys.map((key) => ({
          key,
          item: papers.find((paper) => paper.citekey === key) ?? null,
        })),
      }),
    exportBibliography: () => Promise.resolve({ bytes: new Blob([]), name: 'library.bib' }),
    exportCited: () => Promise.resolve({ bytes: new Blob([]), name: 'cited.bib' }),
    exportOverleaf: () => Promise.resolve({ bytes: new Blob([]), name: 'overleaf.zip' }),
  };
}
