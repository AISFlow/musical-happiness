/**
 * Shared deterministic identifiers, locale helpers, and TipTap document
 * builders for assembled FVOCI screen stories.
 */
import type { DocNode } from '$lib/editor/schema.ts';

export type StoryLocaleCode = 'en' | 'ko';

export const STORY_ORG_ID = '01930000-0000-7000-8000-00000000f001';
export const STORY_TEAM_WS_ID = 'ws-team';
export const STORY_PERSONAL_WS_ID = 'ws-personal';

export const STORY_READER_ID = 'story-user-hana';
export const STORY_MEMBER_MINJUN_ID = 'story-user-minjun';
export const STORY_MEMBER_SEOYEON_ID = 'story-user-seoyeon';
export const STORY_MEMBER_ALEX_ID = 'story-user-alex';

export const STORY_BOARD_ID = 'board-roadmap';
export const STORY_WIKI_ID = 'wiki-handbook';
export const STORY_COURSE_ID = 'course-rust';
export const STORY_JOURNAL_ID = 'journal-log';
export const STORY_DIARY_ID = 'diary-personal';
export const STORY_TRIP_ID = 'trip-jeju';

export const STORY_VIEW_IDS = {
  kanban: 'view-roadmap-kanban',
  table: 'view-roadmap-table',
  calendar: 'view-roadmap-calendar',
  gallery: 'view-roadmap-gallery',
  gantt: 'view-roadmap-gantt',
  canvas: 'view-roadmap-canvas',
  map: 'view-roadmap-map',
} as const;

export const STORY_CARD_IDS = {
  releaseChecklist: 'card-release-checklist',
  mobileDrawer: 'card-mobile-drawer',
  offlineSync: 'card-offline-sync',
  searchIndex: 'card-search-index',
  designTokens: 'card-design-tokens',
  fieldAudit: 'card-field-audit',
  trashedDraft: 'card-trashed-draft',
} as const;

export const STORY_WIKI_PAGE_IDS = {
  overview: 'page-handbook-overview',
  architecture: 'page-handbook-architecture',
  conventions: 'page-handbook-conventions',
  releaseRunbook: 'page-handbook-release-runbook',
} as const;

export const STORY_COURSE_NODE_IDS = {
  chOwnership: 'chapter-rust-ownership',
  unitBorrowing: 'unit-rust-borrowing',
  unitLifetimes: 'unit-rust-lifetimes',
  chAsync: 'chapter-rust-async',
  unitTokio: 'unit-rust-tokio',
  unitSqlx: 'unit-rust-sqlx',
} as const;

export const STORY_MEETING_ID = 'meeting-rust-weekly';
export const STORY_JOURNAL_ENTRY_IDS = {
  today: 'journal-entry-2026-11-13',
  yesterday: 'journal-entry-2026-11-12',
  earlier: 'journal-entry-2026-11-10',
} as const;

export const STORY_TRIP_NOTE_IDS = {
  overview: 'trip-jeju-overview',
  day1: 'trip-jeju-day-1',
  day2: 'trip-jeju-day-2',
  planB: 'trip-jeju-plan-b',
} as const;

export const STORY_GOAL_ID = 'goal-q4-reliability';

export function bi(locale: StoryLocaleCode, en: string, ko: string): string {
  return locale === 'ko' ? ko : en;
}

export function text(value: string): DocNode {
  return { type: 'text', text: value };
}

export function paragraph(value: string): DocNode {
  return { type: 'paragraph', content: [text(value)] };
}

export function heading(level: 1 | 2 | 3, value: string): DocNode {
  return { type: 'heading', attrs: { level }, content: [text(value)] };
}

export function taskList(items: readonly { label: string; checked: boolean }[]): DocNode {
  return {
    type: 'taskList',
    content: items.map((item) => ({
      type: 'taskItem',
      attrs: { checked: item.checked },
      content: [paragraph(item.label)],
    })),
  };
}

export function bulletList(items: readonly string[]): DocNode {
  return {
    type: 'bulletList',
    content: items.map((item) => ({
      type: 'listItem',
      content: [paragraph(item)],
    })),
  };
}

export function doc(...content: DocNode[]): DocNode {
  return { type: 'doc', content };
}
