/**
 * Shared deterministic identifiers, locale helpers, and TipTap document
 * builders for assembled FVOCI screen stories.
 */
import type { DocNode } from '$lib/editor/schema.ts';

export type StoryLocaleCode = 'en' | 'ko';

export const STORY_ORG_ID = '01930000-0000-7000-8000-00000000f001';
export const STORY_TEAM_WS_ID = 'ws-team';
export const STORY_PERSONAL_WS_ID = 'ws-personal';

export const STORY_READER_ID = '01930000-0000-7000-8000-000000009001';
export const STORY_MEMBER_MINJUN_ID = '01930000-0000-7000-8000-000000009002';
export const STORY_MEMBER_SEOYEON_ID = '01930000-0000-7000-8000-000000009003';
export const STORY_MEMBER_ALEX_ID = '01930000-0000-7000-8000-000000009004';

export const STORY_BOARD_ID = 'board-roadmap';
export const STORY_WIKI_ID = 'wiki-handbook';
export const STORY_COURSE_ID = 'course-rust';
export const STORY_CSAT_COURSE_ID = 'course-csat';
export const STORY_JOURNAL_ID = 'journal-log';
export const STORY_DIARY_ID = 'diary-personal';
export const STORY_TRIP_ID = 'trip-jeju';
export const STORY_TRIP_EMPTY_ID = 'trip-empty';
export const STORY_RNR_BOARD_ID = 'board-revision';
export const STORY_RNR_VIEW_ID = 'view-revision';

export const STORY_VIEW_IDS = {
  kanban: 'view-kanban',
  table: 'view-table',
  calendar: 'view-calendar',
  gallery: 'view-gallery',
  gantt: 'view-gantt',
  canvas: 'view-canvas',
  map: 'view-map',
} as const;

export const STORY_CARD_IDS = {
  releaseChecklist: '01930000-0000-7000-8000-00000000c001',
  mobileDrawer: '01930000-0000-7000-8000-00000000c002',
  offlineSync: '01930000-0000-7000-8000-00000000c003',
  searchIndex: '01930000-0000-7000-8000-00000000c004',
  designTokens: '01930000-0000-7000-8000-00000000c005',
  fieldAudit: '01930000-0000-7000-8000-00000000c006',
  undatedBacklog: '01930000-0000-7000-8000-00000000c007',
  trashedDraft: '01930000-0000-7000-8000-00000000c008',
} as const;

/** The roadmap's number, and what is computed from it. */
export const STORY_EFFORT_IDS = {
  effort: 'effort',
  upstream: 'upstreamEffort',
  lead: 'leadTime',
} as const;

export const STORY_WIKI_PAGE_IDS = {
  overview: '01930000-0000-7000-8000-00000000a001',
  architecture: '01930000-0000-7000-8000-00000000a002',
  syncProtocol: '01930000-0000-7000-8000-00000000a003',
  conventions: '01930000-0000-7000-8000-00000000a004',
  releaseRunbook: '01930000-0000-7000-8000-00000000a005',
} as const;

export const STORY_COURSE_NODE_IDS = {
  chOwnership: '01930000-0000-7000-8000-00000000d001',
  unitBorrowing: '01930000-0000-7000-8000-00000000d002',
  unitLifetimes: '01930000-0000-7000-8000-00000000d003',
  chAsync: '01930000-0000-7000-8000-00000000d004',
  unitTokio: '01930000-0000-7000-8000-00000000d005',
  unitSqlx: '01930000-0000-7000-8000-00000000d006',
} as const;

export const STORY_MEETING_ID = '01930000-0000-7000-8000-00000000b001';
export const STORY_JOURNAL_ENTRY_IDS = {
  today: '01930000-0000-7000-8000-00000000e001',
  yesterday: '01930000-0000-7000-8000-00000000e002',
  earlier: '01930000-0000-7000-8000-00000000e003',
  sprintStart: '01930000-0000-7000-8000-00000000e004',
} as const;

export const STORY_TRIP_NOTE_IDS = {
  overview: 'trip-jeju-overview',
  day1: 'trip-jeju-day-1',
  day2: 'trip-jeju-day-2',
  day3: 'trip-jeju-day-3',
  planB: 'trip-jeju-plan-b',
} as const;

export const STORY_GOAL_ID = 'goal-q4-reliability';
export const STORY_STUDIO_FILE_ID = '01930000-0000-7000-8000-000000007001';
export const STORY_STUDIO_NOTES_FILE_ID = '01930000-0000-7000-8000-000000007002';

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

export function codeBlock(language: string, code: string): DocNode {
  return { type: 'codeBlock', attrs: { language }, content: [text(code)] };
}

export function callout(tone: 'info' | 'tip' | 'warn' | 'danger', ...content: DocNode[]): DocNode {
  return { type: 'callout', attrs: { tone }, content };
}

export function divider(): DocNode {
  return { type: 'horizontalRule' };
}

export function blockMath(latex: string): DocNode {
  return { type: 'blockMath', attrs: { latex } };
}

export function blockquote(...content: DocNode[]): DocNode {
  return { type: 'blockquote', content };
}

export function doc(...content: DocNode[]): DocNode {
  return { type: 'doc', content };
}
