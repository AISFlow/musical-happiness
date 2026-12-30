/**
 * Deterministic zero-network `ReaderApi` stub with foldered RSS feeds,
 * offline Markdown articles, and an inline passage highlight.
 */
import type {
  ReaderApi,
  ReaderFeed,
  ReaderHighlight,
  ReaderItem,
} from '$lib/state/reader-types.ts';

import { STORY_NOW } from '../fixtures.ts';
import {
  bi,
  STORY_MEMBER_MINJUN_ID,
  STORY_READER_ID,
  STORY_TEAM_WS_ID,
  type StoryLocaleCode,
} from './ids.ts';

const HOUR = 3_600_000;
const DAY = 86_400_000;

function articleMarkdown(locale: StoryLocaleCode): string {
  return bi(
    locale,
    [
      'Container queries let every FVOCI pane adapt to its own available width instead of guessing from the window.',
      '',
      '## Key Breakpoints',
      '',
      'A compact phone at `390×844` and a landscape phone at `844×390` both share the compact stage so drawers never crowd short screens.',
      '',
      '> Calm layouts keep scroll position, caret focus, and open overlays intact whenever a pane crosses a width boundary.',
      '',
      '## Practical Checklist',
      '',
      '- Reserve `44px` minimum touch targets in comfortable density.',
      '- Keep side outlines docked at `1440px` and wider.',
      '- Never trigger external network fetches in offline previews.',
    ].join('\n'),
    [
      '컨테이너 쿼리를 쓰면 FVOCI의 각 패널이 전체 창 너비를 추측하지 않고 스스로 사용 가능한 너비에 맞춰 적응합니다.',
      '',
      '## 핵심 분기점',
      '',
      '`390×844` 세로 휴대폰과 `844×390` 가로 휴대폰은 모두 컴팩트 단계를 공유하므로 낮은 화면에서도 서랍과 도구가 겹치지 않습니다.',
      '',
      '> 차분한 레이아웃은 패널 너비가 경계를 넘나들어도 스크롤 위치와 캐럿 포커스, 열린 오버레이를 그대로 유지합니다.',
      '',
      '## 실전 점검표',
      '',
      '- 넉넉 밀도에서는 최소 `44px` 터치 영역을 보장합니다.',
      '- `1440px` 이상 화면에서는 우측 목차를 고정 배치합니다.',
      '- 오프라인 프리뷰에서는 외부 네트워크 요청을 발생시키지 않습니다.',
    ].join('\n'),
  );
}

function storyFeeds(locale: StoryLocaleCode): [ReaderFeed, ReaderFeed, ReaderFeed] {
  return [
    {
      id: 'feed-systems',
      workspaceId: STORY_TEAM_WS_ID,
      createdBy: STORY_READER_ID,
      title: bi(locale, 'Systems Engineering Notes', '시스템 엔지니어링 노트'),
      feedUrl: 'https://example.invalid/systems.xml',
      siteUrl: 'https://example.invalid',
      folder: bi(locale, 'Engineering', '엔지니어링'),
      lastFetchedAt: STORY_NOW - 2 * HOUR,
      lastError: '',
      unreadCount: 1,
      createdAt: STORY_NOW - 14 * DAY,
      updatedAt: STORY_NOW - 2 * HOUR,
    },
    {
      id: 'feed-ui',
      workspaceId: STORY_TEAM_WS_ID,
      createdBy: STORY_READER_ID,
      title: bi(locale, 'Calm Interface Journal', '차분한 인터페이스 저널'),
      feedUrl: 'https://example.invalid/ui.xml',
      siteUrl: 'https://example.invalid',
      folder: bi(locale, 'Design', '디자인'),
      lastFetchedAt: STORY_NOW - 3 * HOUR,
      lastError: '',
      unreadCount: 1,
      createdAt: STORY_NOW - 12 * DAY,
      updatedAt: STORY_NOW - 3 * HOUR,
    },
    {
      id: 'feed-postgres',
      workspaceId: STORY_TEAM_WS_ID,
      createdBy: STORY_MEMBER_MINJUN_ID,
      title: bi(locale, 'PostgreSQL Internals Weekly', 'PostgreSQL 내부 구조 주간지'),
      feedUrl: 'https://example.invalid/pg.xml',
      siteUrl: 'https://example.invalid',
      folder: bi(locale, 'Engineering', '엔지니어링'),
      lastFetchedAt: STORY_NOW - 5 * HOUR,
      lastError: '',
      unreadCount: 0,
      createdAt: STORY_NOW - 10 * DAY,
      updatedAt: STORY_NOW - 5 * HOUR,
    },
  ];
}

function storyReaderItems(
  locale: StoryLocaleCode,
  feeds: readonly [ReaderFeed, ReaderFeed, ReaderFeed],
): [ReaderItem, ...ReaderItem[]] {
  const [systems, ui, postgres] = feeds;
  return [
    {
      id: 'reader-item-1',
      workspaceId: STORY_TEAM_WS_ID,
      feedId: ui.id,
      savedBy: STORY_READER_ID,
      sourceKind: 'rss',
      url: 'https://example.invalid/posts/container-queries',
      canonicalUrl: 'https://example.invalid/posts/container-queries',
      title: bi(
        locale,
        'Designing Calm Multi-Viewport Layouts',
        '차분한 다중 뷰포트 레이아웃 설계',
      ),
      siteName: ui.title,
      author: 'FVOCI Research',
      excerpt: bi(
        locale,
        'Using container query breakpoints and touch-density rules without layout shift.',
        '레이아웃 흔들림 없이 컨테이너 쿼리 분기점과 터치 밀도 규칙 적용하기.',
      ),
      readingMinutes: 4,
      publishedAt: STORY_NOW - 5 * HOUR,
      isRead: false,
      isStarred: true,
      isArchived: false,
      tags: ['layout', 'css'],
      highlightCount: 3,
      createdAt: STORY_NOW - 5 * HOUR,
      updatedAt: STORY_NOW - 5 * HOUR,
    },
    {
      id: 'reader-item-2',
      workspaceId: STORY_TEAM_WS_ID,
      feedId: systems.id,
      savedBy: STORY_READER_ID,
      sourceKind: 'rss',
      url: 'https://example.invalid/posts/causal-sync',
      canonicalUrl: 'https://example.invalid/posts/causal-sync',
      title: bi(
        locale,
        'Causal Ordering in Local-First Clients',
        '로컬 우선 클라이언트의 인과 순서 보장',
      ),
      siteName: systems.title,
      author: 'M. Lee',
      excerpt: bi(
        locale,
        'Reconciling optimistic mutations with WebSocket deltas without stale overwrites.',
        '오래된 응답 덮어쓰기 없이 낙관적 갱신과 WebSocket 델타를 병합하는 방법.',
      ),
      readingMinutes: 6,
      publishedAt: STORY_NOW - DAY,
      isRead: false,
      isStarred: false,
      isArchived: false,
      tags: ['sync', 'architecture'],
      highlightCount: 0,
      createdAt: STORY_NOW - DAY,
      updatedAt: STORY_NOW - DAY,
    },
    {
      id: 'reader-item-3',
      workspaceId: STORY_TEAM_WS_ID,
      feedId: postgres.id,
      savedBy: STORY_MEMBER_MINJUN_ID,
      sourceKind: 'clip',
      url: 'https://example.invalid/posts/rls-policies',
      canonicalUrl: 'https://example.invalid/posts/rls-policies',
      title: bi(
        locale,
        'Zero-Overhead Tenant Isolation with RLS',
        'RLS 기반 무오버헤드 테넌트 격리',
      ),
      siteName: postgres.title,
      author: 'S. Park',
      excerpt: bi(
        locale,
        'Structuring single-wall org policies and covering foreign-key indexes in PostgreSQL 18.',
        'PostgreSQL 18에서 단일 org_wall 정책과 외래 키 색인을 설계하는 실전 가이드.',
      ),
      readingMinutes: 5,
      publishedAt: STORY_NOW - 2 * DAY,
      isRead: true,
      isStarred: true,
      isArchived: false,
      tags: ['postgres', 'security'],
      highlightCount: 0,
      createdAt: STORY_NOW - 2 * DAY,
      updatedAt: STORY_NOW - 2 * DAY,
    },
  ];
}

/** What is marked in the open article: where each passage begins in it, its marks left out. */
function storyHighlights(
  locale: StoryLocaleCode,
  itemId: string,
  markdown: string,
): ReaderHighlight[] {
  const words = markdown.replace(/^(?:#+|>|-) /gm, '').replace(/[`\n]/g, '');
  const marked: readonly Pick<ReaderHighlight, 'quoteText' | 'note' | 'color'>[] = [
    {
      quoteText: bi(
        locale,
        'Calm layouts keep scroll position, caret focus, and open overlays intact whenever a pane crosses a width boundary.',
        '차분한 레이아웃은 패널 너비가 경계를 넘나들어도 스크롤 위치와 캐럿 포커스, 열린 오버레이를 그대로 유지합니다.',
      ),
      note: bi(
        locale,
        'Core principle for FVOCI pane transitions.',
        'FVOCI 패널 전환의 핵심 원칙.',
      ),
      color: 'yellow',
    },
    {
      quoteText: bi(
        locale,
        'Reserve 44px minimum touch targets in comfortable density.',
        '넉넉 밀도에서는 최소 44px 터치 영역을 보장합니다.',
      ),
      note: bi(locale, 'Add to the review checklist.', '리뷰 점검표에 넣기.'),
      color: 'green',
    },
    {
      quoteText: bi(
        locale,
        'Keep side outlines docked at 1440px and wider.',
        '1440px 이상 화면에서는 우측 목차를 고정 배치합니다.',
      ),
      note: '',
      color: 'blue',
    },
  ];
  return marked.map((one, index) => {
    const startOffset = words.indexOf(one.quoteText);
    return {
      ...one,
      id: `hl-reader-${index + 1}`,
      itemId,
      createdBy: STORY_READER_ID,
      mine: true,
      startOffset,
      endOffset: startOffset + one.quoteText.length,
      fsrsCardId: null,
      createdAt: STORY_NOW - 2 * HOUR,
      updatedAt: STORY_NOW - 2 * HOUR,
    };
  });
}

export function createStoryReaderApi(locale: StoryLocaleCode): ReaderApi {
  const feeds = storyFeeds(locale);
  const items = storyReaderItems(locale, feeds);
  const [firstFeed] = feeds;
  const [firstItem] = items;
  const byId = new Map(items.map((one) => [one.id, one]));
  const markdown = articleMarkdown(locale);
  const highlights = storyHighlights(locale, firstItem.id, markdown);

  return {
    feeds: () =>
      Promise.resolve({
        feeds,
        counts: {
          inboxUnread: 2,
          inbox: items.length,
          starred: 2,
          archived: 0,
          total: items.length,
        },
        feedLimit: 50,
        itemLimit: 500,
      }),
    subscribe: () => Promise.resolve(firstFeed),
    patchFeed: () => Promise.resolve(firstFeed),
    deleteFeed: () => Promise.resolve(),
    refreshFeed: () => Promise.resolve({ feed: firstFeed, outcome: 'not_modified', added: 0 }),
    refreshAll: () => Promise.resolve({ refreshed: [], remaining: 0 }),
    clip: () => Promise.resolve({ item: firstItem, contentMarkdown: markdown, highlights }),
    items: () => Promise.resolve({ items, nextCursor: null }),
    item: (_ws, id) => {
      const target = byId.get(id) ?? firstItem;
      return Promise.resolve({
        item: target,
        contentMarkdown:
          target.id === firstItem.id ? markdown : `# ${target.title}\n\n${target.excerpt}`,
        highlights: target.id === firstItem.id ? highlights : [],
      });
    },
    patchItem: () => Promise.resolve(firstItem),
    deleteItem: () => Promise.resolve(),
    highlight: () => Promise.reject(new Error('static story')),
    patchHighlight: () => Promise.reject(new Error('static story')),
    deleteHighlight: () => Promise.resolve(),
    makeCard: () => Promise.reject(new Error('static story')),
    importOpml: () =>
      Promise.resolve({
        added: 0,
        existing: 0,
        skipped: 0,
        overLimit: 0,
        warnings: [],
        warningsLeftOut: 0,
      }),
    importBookmarks: () =>
      Promise.resolve({
        added: 0,
        existing: 0,
        skipped: 0,
        overLimit: 0,
        warnings: [],
        warningsLeftOut: 0,
      }),
    snapshot: () => Promise.resolve({ items: [], missed: [] }),
  };
}
