/**
 * What the slash menu offers (slash-menu.ts), in its order: the kinds of
 * block a line becomes or is wrapped in (three headings, a to-do list, a
 * bulleted and a numbered list, a quote, a toggle, a callout, a code block,
 * a formula on a line of its own, a divider), then a table, then a board
 * view where the body may show one, then a file or an image where the body
 * takes files, then the academic studio and the filing comparison studio
 * where the page offers them. In a table, what changes the table comes first.
 *
 * Each is offered only where it can be done (`editor.can()`): no heading
 * as the first line of a list entry, nothing a cell or a quote may not hold.
 * What is done keeps the document within what schema.ts allows.
 */
import type { Editor } from '@tiptap/core';

import { m } from '$lib/i18n/paraglide/messages.js';

import { actionButtonCount } from './action-button.ts';
import { boardViewPlace } from './board-view-place.ts';
import { runEditorTidy } from './body-tidy.ts';
import { bookmarkEntry } from './bookmark-card.ts';
import { CALLOUT } from './callout.ts';
import { columnEntries } from './columns.ts';
import { canOpenBlockFormula, openBlockFormula } from './math-nodes.ts';
import { DEFAULT_TONE, MAX_ACTION_BUTTONS, MAX_SYNCED_BLOCKS } from './schema-rules.ts';
import type { SlashEntry } from './slash-menu.ts';
import { syncedBlockCount } from './synced-block.ts';
import type { SyncedBlockHost } from './synced-block-read.ts';
import { tableEntries } from './table-menu.ts';

type Level = 1 | 2 | 3;

/** An entry, with whether it can be done where the reader is now. */
interface BlockEntry extends SlashEntry {
  can: (editor: Editor) => boolean;
}

const heading = (level: Level): BlockEntry => ({
  value: `heading-${String(level)}`,
  label: m.editor_slash_heading({ level }),
  words: ['heading', 'title', `h${String(level)}`, '제목', '머리말'],
  can: (editor) => editor.can().setHeading({ level }),
  run: (editor) => editor.chain().focus().setHeading({ level }).run(),
});

/** The kinds of block, in the order the menu offers them. */
const BLOCKS: readonly (() => BlockEntry)[] = [
  () => heading(1),
  () => heading(2),
  () => heading(3),
  () => ({
    value: 'task-list',
    label: m.editor_slash_task_list(),
    words: ['todo', 'to-do', 'task', 'check', 'checkbox', '할 일 목록', '체크', '체크박스'],
    can: (editor) => editor.can().toggleTaskList(),
    run: (editor) => editor.chain().focus().toggleTaskList().run(),
  }),
  () => ({
    value: 'bullet-list',
    label: m.editor_slash_bullet_list(),
    words: ['bullet', 'list', 'unordered', '목록', '글머리'],
    can: (editor) => editor.can().toggleBulletList(),
    run: (editor) => editor.chain().focus().toggleBulletList().run(),
  }),
  () => ({
    value: 'numbered-list',
    label: m.editor_slash_numbered_list(),
    words: ['numbered', 'ordered', 'list', '번호', '목록'],
    can: (editor) => editor.can().toggleOrderedList(),
    run: (editor) => editor.chain().focus().toggleOrderedList().run(),
  }),
  () => ({
    value: 'quote',
    label: m.editor_slash_quote(),
    words: ['quote', 'blockquote', 'citation', '인용', '인용문'],
    can: (editor) => editor.can().toggleBlockquote(),
    run: (editor) => editor.chain().focus().toggleBlockquote().run(),
  }),
  () => ({
    value: 'toggle',
    label: m.editor_slash_toggle(),
    words: ['toggle', 'details', 'collapse', '토글', '접기'],
    can: (editor) => editor.can().setDetails(),
    run: (editor) => editor.chain().focus().setDetails().run(),
  }),
  () => ({
    value: 'callout',
    label: m.editor_slash_callout(),
    words: ['callout', 'note', 'tip', 'warning', '콜아웃', '알림', '주의'],
    can: (editor) => editor.can().wrapIn(CALLOUT, { tone: DEFAULT_TONE }),
    run: (editor) => editor.chain().focus().wrapIn(CALLOUT, { tone: DEFAULT_TONE }).run(),
  }),
  () => ({
    value: 'code-block',
    label: m.editor_slash_code(),
    words: ['code', 'snippet', 'pre', '코드'],
    can: (editor) => editor.can().setCodeBlock(),
    run: (editor) => editor.chain().focus().setCodeBlock().run(),
  }),
  () => ({
    value: 'formula',
    label: m.editor_slash_formula(),
    words: ['math', 'formula', 'equation', 'latex', 'tex', '$$', '수식', '수학', '방정식'],
    can: (editor) => canOpenBlockFormula(editor.state),
    run: (editor) => openBlockFormula(editor),
  }),
  () => ({
    value: 'divider',
    label: m.editor_slash_divider(),
    words: ['divider', 'rule', 'line', 'separator', 'hr', '구분선', '가로줄', '줄'],
    can: (editor) => editor.can().setHorizontalRule(),
    run: (editor) => editor.chain().focus().setHorizontalRule().run(),
  }),
];

/** The kinds of block that can be made where the reader is now. */
export function blockEntries(editor: Editor): SlashEntry[] {
  return BLOCKS.map((made) => made()).flatMap(({ can, ...entry }) => (can(editor) ? [entry] : []));
}

/** The entry that asks for files to put in (uploads.ts), where the body takes them. */
function fileEntry(): SlashEntry {
  return {
    value: 'file',
    label: m.editor_slash_file(),
    words: [
      'file',
      'attachment',
      'upload',
      'image',
      'picture',
      'photo',
      '파일',
      '첨부',
      '이미지',
      '사진',
      '그림',
    ],
    run: (chosen) => chosen.storage.bodyUpload.choose(),
  };
}

/** The entry that tidies the whole document (body-tidy.ts), when the editor is editable. */
function tidyEntry(): SlashEntry {
  return {
    value: 'tidy',
    label: m.editor_slash_tidy(),
    words: ['tidy', 'format', 'clean', 'prettify', '정돈', '포맷', '정리', '문서 정돈'],
    run: (chosen) => runEditorTidy(chosen),
  };
}

/** The entry that opens the academic table and citation studio for the editor. */
function academicEntry(open: (editor: Editor) => void): SlashEntry {
  return {
    value: 'academic',
    label: m.academic_slash_label(),
    words: [
      'academic',
      'statistics',
      'regression',
      'correlation',
      'citation',
      'cite',
      'reference',
      'bibliography',
      'bibtex',
      'apa',
      'kci',
      'latex',
      '학술',
      '통계',
      '회귀',
      '상관',
      '인용',
      '참고문헌',
      '논문',
    ],
    run: (chosen) => {
      open(chosen);
      return true;
    },
  };
}

/** The entry that opens the studio comparing two years of a company's filings (DART, 10-K). */
function filingEntry(open: (editor: Editor) => void): SlashEntry {
  return {
    value: 'filing',
    label: m.filing_slash_label(),
    words: [
      'filing',
      'dart',
      'sec',
      '10-k',
      '10k',
      '20-f',
      'kam',
      'cam',
      'audit',
      'footnote',
      'disclosure',
      'annual report',
      '공시',
      '주석',
      '감사',
      '감사보고서',
      '사업보고서',
      '핵심감사사항',
      '전기',
      '당기',
      '비교',
    ],
    run: (chosen) => {
      open(chosen);
      return true;
    },
  };
}

/** The slash entry that creates a bi-directional synced block where the body allows one. */
export function syncedBlockEntry(editor: Editor, host: SyncedBlockHost): SlashEntry[] {
  if (
    !editor.isEditable ||
    !host.createSyncedBlock ||
    !boardViewPlace(editor.state.selection) ||
    syncedBlockCount(editor.state.doc) >= MAX_SYNCED_BLOCKS
  ) {
    return [];
  }
  return [
    {
      value: 'synced-block',
      label: m.editor_slash_synced_block(),
      words: ['synced', 'synced-block', 'sync', '동기화', '동기화 블록', '공유 블록'],
      run: (chosen) => {
        void host.createSyncedBlock?.().then((id) => {
          if (id && !chosen.isDestroyed) chosen.chain().focus().setSyncedBlock(id).run();
        });
        return true;
      },
    },
  ];
}

/** The slash entry that inserts a 1-click declarative `/button` (`/버튼`) action block. */
export function actionButtonEntry(editor: Editor): SlashEntry[] {
  if (
    !editor.isEditable ||
    !boardViewPlace(editor.state.selection) ||
    actionButtonCount(editor.state.doc) >= MAX_ACTION_BUTTONS
  ) {
    return [];
  }
  const defaultActionsJson = JSON.stringify([
    { type: 'insert_blocks', placement: 'below', markdown: '## {{today}}\n\n- [ ] ' },
  ]);
  return [
    {
      value: 'action-button',
      label: m.editor_slash_action_button(),
      words: ['button', 'action', 'action-button', '버튼', '액션', '자동화 버튼'],
      run: (chosen) =>
        chosen
          .chain()
          .focus()
          .setActionButton({
            label: m.editor_action_button_default_label(),
            icon: 'plus',
            actionsJson: defaultActionsJson,
          })
          .run(),
    },
  ];
}

/**
 * Everything the slash menu offers where the reader is now. `boardViews`
 * gives the entry of a board view where the body may show one (board-view.ts);
 * `academic` opens the academic studio and `filing` the filing comparison
 * studio, each offered outside a table in a body that can be written.
 */
export function slashEntries(
  editor: Editor,
  uploads: boolean,
  boardViews?: (editor: Editor) => SlashEntry[],
  academic?: (editor: Editor) => void,
  filing?: (editor: Editor) => void,
): SlashEntry[] {
  const tables = tableEntries(editor);
  const columns = columnEntries(editor);
  const bookmarks = bookmarkEntry(editor);
  const files = uploads ? [fileEntry()] : [];
  const views = boardViews?.(editor) ?? [];
  const studio = [
    ...(!import.meta.env.STORYBOOK && academic && editor.isEditable
      ? [academicEntry(academic)]
      : []),
    ...(!import.meta.env.STORYBOOK && filing && editor.isEditable ? [filingEntry(filing)] : []),
  ];
  const tidy = editor.isEditable ? [tidyEntry()] : [];
  // Outside a table its one entry makes one; inside, its entries change it, and come first.
  const inTable = tables.some((entry) => entry.value !== 'table');
  return inTable
    ? [...tables, ...blockEntries(editor), ...bookmarks, ...files, ...tidy]
    : [
        ...blockEntries(editor),
        ...columns,
        ...bookmarks,
        ...tables,
        ...views,
        ...files,
        ...studio,
        ...tidy,
      ];
}
