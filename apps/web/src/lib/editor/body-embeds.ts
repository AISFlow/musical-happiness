/**
 * What a body editor puts in as wide as the page (board views, transclusions,
 * synced blocks and buttons) and the bookmark cards it unfurls: their options
 * for the editor's extensions, and what the slash menu offers of them. The
 * hosts are read once, when the editor is made: a body that may show one
 * always may.
 */
import type { Editor } from '@tiptap/core';

import { m } from '$lib/i18n/paraglide/messages.js';

import { actionButtonEntry, syncedBlockEntry } from './block-menu.ts';
import type { BodyEditorProps } from './body-editor.ts';
import { boardViewEntry, type BoardViewOptions } from './board-view.ts';
import type { BookmarkCardOptions } from './bookmark-card.ts';
import { noteQueryEntry } from './note-query.ts';
import type { SlashEntry } from './slash-menu.ts';
import { choiceList, suggestionList } from './suggestion-list.ts';
import type { TransclusionOptions } from './transclusion.ts';
import { transclusionEntry } from './transclusion-suggest.ts';

type Hosts = Pick<
  BodyEditorProps,
  'boardViews' | 'transclusions' | 'syncedBlocks' | 'actionButtons'
>;

/** What is asked as it is when asked: the editor outlives a change of either. */
interface Live {
  notes: () => BodyEditorProps['notes'];
  unfurl: () => BodyEditorProps['unfurlBookmark'];
}

/** The embeds' options of a body editor, and the wide entries of its slash menu. */
export function bodyEmbeds(hosts: Hosts, live: Live) {
  const { boardViews: viewHost, transclusions: shownHost } = hosts;
  const { syncedBlocks: syncedHost, actionButtons: buttonHost } = hosts;
  /** Drawn by the app, put in by the slash menu and by pasting a view's address (board-view.ts). */
  const boardView: BoardViewOptions = viewHost
    ? {
        ...viewHost,
        allowed: true,
        choices: choiceList({ kind: 'board-view', label: m.editor_board_view_paste_label }),
      }
    : { allowed: false };
  const viewEntries = viewHost ? boardViewEntry(viewHost.choose) : undefined;
  const transclusion: TransclusionOptions = shownHost
    ? {
        ...shownHost,
        allowed: true,
        render: suggestionList({ kind: 'transclusion', label: m.editor_suggest_transclusions }),
      }
    : { allowed: false };
  const bookmark: BookmarkCardOptions = {
    unfurl: (url: string) => {
      const unfurl = live.unfurl();
      return unfurl ? unfurl(url) : Promise.reject(new Error('unfurl unavailable'));
    },
    choices: choiceList({ kind: 'bookmark-paste', label: m.editor_bookmark_paste_label }),
  };
  const syncedBlock = syncedHost ? { ...syncedHost, allowed: true } : { allowed: false };
  const actionButton = buttonHost ? { ...buttonHost, allowed: true } : { allowed: false };
  /** What the slash menu offers to put in a body as wide as the page: a board view, a transclusion, a note query, a synced block or a button. */
  const wideEntries = (current: Editor): SlashEntry[] => [
    ...(viewEntries?.(current) ?? []),
    ...(shownHost ? transclusionEntry(current) : []),
    ...(live.notes() ? [noteQueryEntry()] : []),
    ...(syncedHost ? syncedBlockEntry(current, syncedHost) : []),
    ...(buttonHost ? actionButtonEntry(current) : []),
  ];
  return { options: { boardView, transclusion, bookmark, syncedBlock, actionButton }, wideEntries };
}
