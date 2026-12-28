/**
 * Deterministic `Assistant` for the stories that ask for one: a single written answer that
 * cites the story's own page, card, unit and paper. Nothing is sent anywhere, and no model
 * is behind it, which the name it gives says.
 */
import type { Assistant, WorkspaceAiAskResult } from '$lib/state/assistant.ts';

import {
  bi,
  STORY_BOARD_ID,
  STORY_CARD_IDS,
  STORY_COURSE_ID,
  STORY_COURSE_NODE_IDS,
  STORY_READER_ID,
  STORY_WIKI_ID,
  STORY_WIKI_PAGE_IDS,
  type StoryLocaleCode,
} from './ids.ts';

/** What the briefing is asked. */
export const storyQuestion = (locale: StoryLocaleCode): string =>
  bi(
    locale,
    'What is left before the Q4 release of FVOCI?',
    'FVOCI 4분기 출시 전에 무엇이 남았나요?',
  );

function answerMarkdown(locale: StoryLocaleCode): string {
  return bi(
    locale,
    [
      '**Two checks are open** before the Q4 release [1]:',
      '',
      '- Sign off the accessibility contrast report [1].',
      '- Confirm that queued writes replay in causal order, as the handbook asks [2].',
      '',
      'The study unit on cancellation covers the retry path [3], and the local-first report explains why order matters [4].',
    ].join('\n'),
    [
      '4분기 출시 전에 **점검 두 가지가 남았습니다** [1]:',
      '',
      '- 접근성 명도 대비 보고서 승인 [1].',
      '- 핸드북이 정한 대로 대기 중인 쓰기가 인과 순서로 재전송되는지 확인 [2].',
      '',
      '재시도 경로는 취소 안전성 학습 단원에서 다루고 [3], 순서가 왜 중요한지는 로컬 우선 보고서가 설명합니다 [4].',
    ].join('\n'),
  );
}

function storyAnswer(locale: StoryLocaleCode): WorkspaceAiAskResult {
  return {
    answerMarkdown: answerMarkdown(locale),
    citations: [
      {
        index: 1,
        blockId: STORY_CARD_IDS.releaseChecklist,
        containerId: STORY_BOARD_ID,
        containerKind: 'board',
        containerTitle: bi(locale, 'FVOCI Product Roadmap', 'FVOCI 제품 로드맵'),
        title: bi(locale, 'Finalize Q4 release checklist', '4분기 출시 체크리스트 최종 점검'),
        excerpt: bi(
          locale,
          'Sign off accessibility contrast report',
          '접근성 명도 대비 보고서 승인',
        ),
      },
      {
        index: 2,
        blockId: STORY_WIKI_PAGE_IDS.syncProtocol,
        containerId: STORY_WIKI_ID,
        containerKind: 'wiki',
        containerTitle: bi(locale, 'Engineering Handbook', '엔지니어링 핸드북'),
        title: bi(locale, 'Delta Retry Protocol', '델타 재시도 규약'),
        excerpt: bi(locale, 'Causal Ordering', '인과 순서 보장'),
      },
      {
        index: 3,
        blockId: STORY_COURSE_NODE_IDS.unitTokio,
        containerId: STORY_COURSE_ID,
        containerKind: 'course',
        containerTitle: bi(locale, 'Systems Rust Intensive', '시스템 Rust 집중 스터디'),
        title: bi(locale, 'Cancellation safety in Tokio tasks', 'Tokio 태스크의 취소 안전성'),
        excerpt: bi(locale, 'Verify recv() cancellation safety', 'recv() 취소 안전성 확인'),
      },
    ],
    papers: [
      {
        index: 4,
        citekey: 'kim2026localfirst',
        title: bi(
          locale,
          'Local-First Collaborative Interfaces for Knowledge Work',
          '지식 작업을 위한 로컬 우선 협업 인터페이스',
        ),
        ownerId: STORY_READER_ID,
        libraryId: 'lib-story',
        itemKey: 'PAPER001',
        excerpt: bi(
          locale,
          'Causal order lets two devices agree without asking each other first.',
          '인과 순서가 있으면 두 기기는 서로 먼저 묻지 않고도 합의한다.',
        ),
      },
    ],
    model: 'story-offline',
    provider: 'story',
    truncated: false,
  };
}

export function createStoryAssistant(locale: StoryLocaleCode): Assistant {
  return {
    available: () => Promise.resolve(true),
    availability: () => Promise.resolve('available'),
    suggest: () => Promise.reject(new Error('static story')),
    askWorkspace: () => Promise.resolve(storyAnswer(locale)),
  };
}
