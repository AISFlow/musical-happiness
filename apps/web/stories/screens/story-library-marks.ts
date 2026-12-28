/**
 * What the reader marked in the story's papers (`story-library.ts`): the highlights and
 * notes that the comparison of papers sets side by side.
 */
import type { LibraryAnnotation, LibraryItemView } from '$lib/state/library-types.ts';

import { STORY_NOW } from '../fixtures.ts';
import { bi, type StoryLocaleCode } from './ids.ts';

const DAY = 86_400_000;

interface Mark {
  readonly page: number;
  readonly text: string;
  readonly comment?: string;
}

function marksOf(itemKey: string, locale: StoryLocaleCode): readonly Mark[] {
  switch (itemKey) {
    case 'PAPER001':
      return [
        {
          page: 3,
          text: bi(
            locale,
            'Edits made apart converge once each device has seen the same history.',
            '떨어져 만든 편집은 각 기기가 같은 이력을 보면 하나로 수렴한다.',
          ),
          comment: bi(locale, 'Use for the offline queue.', '오프라인 큐 설계에 쓴다.'),
        },
        {
          page: 9,
          text: bi(
            locale,
            'Readers trusted a copy more when it said how old it was.',
            '사본이 언제 저장됐는지 알릴 때 독자는 더 신뢰했다.',
          ),
        },
      ];
    case 'PAPER002':
      return [
        {
          page: 5,
          text: bi(
            locale,
            'Bigrams keep recall for Korean where stemming fails.',
            '어간 추출이 실패하는 한국어에서도 바이그램은 재현율을 지킨다.',
          ),
          comment: bi(locale, 'Compare with our 50k block set.', '우리 5만 블록 자료와 비교한다.'),
        },
      ];
    default:
      return [
        {
          page: 12,
          text: bi(
            locale,
            'Teams that review together keep shorter intervals.',
            '함께 복습하는 팀은 더 짧은 간격을 유지한다.',
          ),
        },
      ];
  }
}

export function storyAnnotations(
  { ownerId, libraryId, itemKey }: LibraryItemView,
  locale: StoryLocaleCode,
): LibraryAnnotation[] {
  return marksOf(itemKey, locale).map(({ page, text, comment }, index) => ({
    annotationKey: `${itemKey}-${String(index + 1)}`,
    annotationType: 'highlight',
    comment: comment ?? null,
    createdAt: STORY_NOW - (5 - index) * DAY,
    itemKey,
    itemVersion: 1,
    libraryId,
    ownerId,
    pageLabel: String(page),
    position: { pageIndex: page - 1 },
    text,
    updatedAt: STORY_NOW - (5 - index) * DAY,
  }));
}
