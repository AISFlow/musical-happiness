/**
 * What the roadmap's canvas view (`STORY_VIEW_IDS.canvas`) keeps beside its cards: three
 * numbered frames shown as slides, sticky notes, shapes, references to a wiki page and a
 * paper, and drawn edges with labels. What the app does not know of an item it leaves out
 * without a word, so each is held to the app's own types here.
 */
import type { CanvasItem, DrawnEdge } from '$lib/logic/canvas-items.ts';

import { bi, STORY_CARD_IDS, STORY_WIKI_PAGE_IDS, type StoryLocaleCode } from './ids.ts';

/** How many frames the canvas has: as many slides are presented. */
export const STORY_CANVAS_FRAMES = 3;

function frames(locale: StoryLocaleCode): Record<string, CanvasItem> {
  return {
    i_frame_foundations: {
      kind: 'frame',
      x: 0,
      y: 0,
      width: 620,
      height: 400,
      title: bi(locale, 'Foundations', '기반 다지기'),
      order: 0,
      color: 'green',
    },
    i_frame_release: {
      kind: 'frame',
      x: 700,
      y: 0,
      width: 900,
      height: 400,
      title: bi(locale, 'Release path', '출시 경로'),
      order: 1,
      color: 'blue',
    },
    i_frame_next: {
      kind: 'frame',
      x: 0,
      y: 480,
      width: 1600,
      height: 320,
      title: bi(locale, 'What comes next', '다음 단계'),
      order: 2,
      color: 'purple',
    },
  };
}

function notes(locale: StoryLocaleCode): Record<string, CanvasItem> {
  return {
    i_note_contrast: {
      kind: 'sticky',
      x: 40,
      y: 220,
      width: 240,
      height: 140,
      text: bi(
        locale,
        'Contrast holds at 4.5:1 in light and dark.',
        '라이트·다크 모두 명도 대비 4.5:1을 지킨다.',
      ),
      color: 'amber',
    },
    i_note_offline: {
      kind: 'sticky',
      x: 740,
      y: 220,
      width: 240,
      height: 140,
      text: bi(
        locale,
        'Queued writes replay in the order they were made.',
        '대기한 쓰기는 만든 순서대로 다시 보낸다.',
      ),
      color: 'pink',
    },
    i_note_question: {
      kind: 'sticky',
      x: 700,
      y: 560,
      width: 240,
      height: 160,
      text: bi(
        locale,
        'Which chord opens the palette on a tablet keyboard?',
        '태블릿 키보드에서는 어떤 단축키로 팔레트를 열까?',
      ),
      color: 'green',
    },
  };
}

function shapesAndReferences(locale: StoryLocaleCode): Record<string, CanvasItem> {
  return {
    i_shape_tokens: {
      kind: 'shape',
      shape: 'ellipse',
      x: 360,
      y: 230,
      width: 220,
      height: 120,
      label: bi(locale, 'Shared tokens', '공용 토큰'),
      color: 'green',
    },
    i_shape_gate: {
      kind: 'shape',
      shape: 'diamond',
      x: 1060,
      y: 200,
      width: 220,
      height: 170,
      label: bi(locale, 'All 6 viewports pass?', '6개 뷰포트 통과?'),
      color: 'blue',
    },
    i_shape_ship: {
      kind: 'shape',
      shape: 'rect',
      x: 1360,
      y: 245,
      width: 200,
      height: 80,
      label: bi(locale, 'Tag the release', '릴리스 태그'),
      color: 'green',
    },
    i_shape_idea: {
      kind: 'shape',
      shape: 'callout',
      x: 360,
      y: 560,
      width: 260,
      height: 120,
      label: bi(locale, 'Smaller steps, faster search', '더 작은 단계, 더 빠른 검색'),
      color: 'purple',
    },
    i_ref_handbook: {
      kind: 'reference',
      targetKind: 'wiki',
      targetId: STORY_WIKI_PAGE_IDS.overview,
      x: 1020,
      y: 560,
      width: 260,
      height: 180,
    },
    i_ref_paper: {
      kind: 'reference',
      targetKind: 'paper',
      targetId: 'lee2025hybrid',
      x: 1320,
      y: 560,
      width: 240,
      height: 180,
    },
  };
}

function edges(locale: StoryLocaleCode): Record<string, DrawnEdge> {
  return {
    e_tokens: {
      from: STORY_CARD_IDS.designTokens,
      to: 'i_shape_tokens',
      label: bi(locale, 'defines', '정의'),
      color: 'green',
    },
    e_gate: {
      from: STORY_CARD_IDS.fieldAudit,
      to: 'i_shape_gate',
      label: bi(locale, 'signs off', '승인'),
      color: 'blue',
    },
    e_ship: {
      from: 'i_shape_gate',
      to: 'i_shape_ship',
      label: bi(locale, 'yes', '예'),
      color: 'green',
    },
    e_evidence: {
      from: 'i_ref_paper',
      to: 'i_ref_handbook',
      label: bi(locale, 'backs', '근거'),
      fromEnd: 'none',
      toEnd: 'arrow',
      dashed: true,
    },
  };
}

/** The fields of the canvas view that its cards do not hold. */
export function storyCanvasFields(locale: StoryLocaleCode): Record<string, unknown> {
  return {
    canvasPositions: {
      [STORY_CARD_IDS.designTokens]: { x: 40, y: 80 },
      [STORY_CARD_IDS.mobileDrawer]: { x: 360, y: 80 },
      [STORY_CARD_IDS.releaseChecklist]: { x: 740, y: 80 },
      [STORY_CARD_IDS.offlineSync]: { x: 1340, y: 80 },
      [STORY_CARD_IDS.fieldAudit]: { x: 1040, y: 80 },
      [STORY_CARD_IDS.undatedBacklog]: { x: 40, y: 560 },
      [STORY_CARD_IDS.searchIndex]: { x: 40, y: 680 },
    },
    canvasItems: { ...frames(locale), ...notes(locale), ...shapesAndReferences(locale) },
    canvasEdges: edges(locale),
  };
}
