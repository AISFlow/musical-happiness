/**
 * What the editor of a body (BodyEditor.svelte) takes and gives. Kept in a
 * file of its own so that a caller can name these types without importing
 * the component, which it fetches only when a body is first edited.
 */
import type { Editor } from '@tiptap/core';
import type { Snippet } from 'svelte';
import { on } from 'svelte/events';
import type { Awareness } from 'y-protocols/awareness';
import type { Doc } from 'yjs';

import type { ActionButtonHost } from './action-button-read.ts';
import type { AttachmentInput } from './attachments-markdown.ts';
import type { BoardViewHost } from './board-view-read.ts';
import type { UnfurlBookmarkFn } from './bookmark-card.ts';
import type { NoteQueryHost } from './note-query.ts';
import type { SyncedBlockHost } from './synced-block-read.ts';
import type { TransclusionHost } from './transclusion-read.ts';
import type { SuggestionEntry } from './extensions.ts';
import type { ReferenceDrawing } from './reference-chip.ts';
import type { DocNode } from './schema.ts';
import type { HeldRange } from './shared-place.ts';
import type { EditorReviewMode } from './suggestion-marks.ts';
import type { UploadKind } from './uploads.ts';

/** Selected text range handed to the inline comment composer from the bubble bar. */
export interface InlineCommentSelection {
  from: number;
  to: number;
  quote: string;
  /** The range held in the shared document, which follows what anybody types meanwhile. */
  held?: HeldRange | undefined;
}

/** Who is told of a press on a mark of review: on a thread's highlight, on a suggestion. */
type ReviewMarkHandlers = Pick<BodyEditorProps, 'onClickInlineThread' | 'onClickSuggestion'>;

/** Tells presses on the marks of review in an element to the handlers `told` gives then. */
export const reviewMarkClicks =
  (told: () => ReviewMarkHandlers) =>
  (element: HTMLElement): (() => void) =>
    on(element, 'click', (event) => {
      reviewMarkClicked(event, told());
    });

function reviewMarkClicked(event: MouseEvent, handlers: ReviewMarkHandlers): void {
  if (!(event.target instanceof Element)) return;
  const sug = event.target.closest<HTMLElement>('[data-suggestion-id]');
  if (sug?.dataset.suggestionId) {
    handlers.onClickSuggestion?.(sug.dataset.suggestionId, sug);
    return;
  }
  const thread = event.target.closest<HTMLElement>('[data-inline-comment-thread]');
  if (thread?.dataset.inlineCommentThread) {
    handlers.onClickInlineThread?.(thread.dataset.inlineCommentThread, thread);
  }
}

/**
 * The shared type of a body's Y document that the editor binds to, and the
 * server makes the document in (`contracts/ydoc-vectors.json`).
 */
export const BODY_FIELD = 'default';

/** What a toolbar gets: the editor to run commands on, and a count that changes with its state. */
export interface BodyEditorTools {
  editor: Editor;
  /** Goes up with every change of the document or the selection; read it to stay current. */
  changes: number;
}

/**
 * What an editor draws its references from and puts them with: beyond the
 * drawing of a body that is only shown, what `[[` offers and what a pasted
 * address names.
 */
export interface BodyReferences extends ReferenceDrawing {
  /** What may be named whose title matches what was typed after `[[`. */
  search: (query: string) => SuggestionEntry[] | Promise<SuggestionEntry[]>;
  /** The cards of the same board that what was typed after `#` names; none without a board. */
  numbered?: (query: string) => SuggestionEntry[];
  /** The identifier an address names, if it is the address of a card or a page of the workspace. */
  named: (address: string) => string | undefined;
  /** Whether the reader may see what the identifier names. */
  seen: (id: string) => Promise<boolean>;
  /**
   * Makes the page a link by title (`[[Title]]`) waits for, or opens the one
   * there is; such links are drawn as waiting. A wiki's page alone has it.
   */
  stub?: (title: string) => void;
  /** What the questions of the notes in the body ask (note-query.ts); without it they are their text. */
  notes?: NoteQueryHost;
}

export interface BodyEditorProps {
  /** The stored document, `null` for an empty body. Read on creation and when `revision` changes. */
  doc: DocNode | null;
  /** Raise it to have `doc` read again after a change from outside. Unless it is raised, what is being written is never overwritten. */
  revision?: number;
  /** True unless given. */
  editable?: boolean;
  /**
   * The people who can be mentioned: by the name they are shown by, or by one
   * of the other names they are found by (`also`: the handle and the
   * parts of their name).
   */
  users?: readonly { id: string; name: string; also?: readonly string[] }[];
  /** The name of a user a document mentions; undefined when it is not known. */
  resolveUser?: (userId: string) => string | undefined;
  /** Every change, as the document that would be stored; `null` for an empty body. Debouncing is the caller's business. */
  onChange?: (doc: DocNode | null) => void;
  onFocus?: () => void;
  onBlur?: () => void;
  /**
   * What references are drawn from and put with. Without it every reference
   * shows as what the reader may not see, and none can be put.
   */
  references?: BodyReferences;
  /**
   * The body may show board views (that of a card, a page or a unit), drawn
   * and put in by this (board-view.ts). Without it the body shows none to be
   * read, `/` offers none, and a pasted one is no block: a comment's, a
   * diary entry's.
   */
  boardViews?: BoardViewHost | undefined;
  /**
   * What the questions of the notes of the body ask (note-query.ts): where
   * it is given, `/` offers one, and each is drawn with what it finds.
   */
  notes?: NoteQueryHost | undefined;
  /**
   * The body may show transclusions (that of a card, a page or a unit), drawn
   * and offered by this (transclusion.ts). Without it `![[` and `/` offer
   * none, a pasted one is no block, and one the body holds says it cannot be
   * seen: a comment's, a diary entry's.
   */
  transclusions?: TransclusionHost | undefined;
  /** Bi-directional synced blocks host (`synced-block.ts`); omitted in diaries, comments, and nested synced editors. */
  syncedBlocks?: SyncedBlockHost | undefined;
  /** Declarative `/button` action blocks host (`action-button.ts`); omitted in diaries and comments. */
  actionButtons?: ActionButtonHost | undefined;
  /**
   * Uploads a file for the body (pasted, dropped or chosen through the slash
   * menu; a picture becomes an image, any other file a file block) and gives
   * its identifier. Without it no file can be added.
   */
  uploadFile?: (file: File) => Promise<string>;
  /**
   * The files of the board or wiki, which an image written as Markdown may
   * name (image-syntax.ts) and a copy as Markdown names its files by. Without
   * it those the body shows are all that are known.
   */
  loadAttachments?: (() => Promise<readonly AttachmentInput[]>) | undefined;
  /** What an empty body says while it can be written. */
  placeholder?: string;
  /** What an empty body says while it can only be read; nothing unless given. */
  readPlaceholder?: string;
  /** Classes for the text field itself, next to `doc-body`. */
  class?: string;

  // Beyond the agreed shape, all optional:

  /** The accessible name of the text field; "Body" in the app's language unless given. */
  label?: string;
  /** Drawn above the text, inside the editor's frame: the caller's formatting buttons. */
  toolbar?: Snippet<[BodyEditorTools]>;
  /**
   * Called when `doc` has been read, on creation and after every `revision`:
   * with what the editor would store for it, or with `undefined` when the
   * document was refused and the editor is read-only. For a valid document
   * that is the document itself, but for what the editor settles its own
   * way (the marks of a text come in the editor's order).
   */
  onLoad?: (stored: DocNode | null | undefined) => void;
  /**
   * A body edited together: the editor is bound to this shared document
   * (its type `default`) instead of `doc`, which is then not read, nor is
   * `revision`. The undo of the editor takes back the reader's own changes
   * only. Another document needs another editor.
   */
  collab?: Doc;
  /**
   * With `collab`: the carets of that document (carets.ts). The others' are
   * drawn with their name (`resolveUser`) and their colour (`colorOf`, a CSS
   * colour by the user's identifier); where the reader's own is is written
   * into `awareness`. Read when the editor is made, as `collab` is.
   */
  carets?: { awareness: Awareness; colorOf: (userId: string) => string };
  /**
   * With `collab`: the reader began (`true`) or ended composing a syllable
   * with an input method. A change from outside in the line being composed
   * would end the composition: whoever brings such changes holds them back
   * meanwhile.
   */
  onComposing?: (composing: boolean) => void;
  /**
   * With `collab`: takes what has the editor read the selection of the page
   * and gives what takes it back. Whoever brings the others' changes calls
   * it before each (moves-kept.ts).
   */
  readsFirst?: (read: () => void) => () => void;
  /** Called once the editor is made, with it: for whoever puts the caret back where it was. */
  onEditor?: (editor: Editor) => void;
  /**
   * With `collab`: the reader may write, though the editor is read-only for
   * a moment (the connection away). What they did before (an image that
   * went up, a formula's field) is still written then; the room sends it.
   */
  canWrite?: boolean;
  /** With `collab`: an image or a file that went up had no place left, the editor being made anew meanwhile. */
  onUploadDropped?: (kind: UploadKind) => void;
  /**
   * With `collab`: the shared document holds something the editor could not
   * draw no longer. The editor took nothing from it meanwhile and is to be
   * made anew.
   */
  onFitsAgain?: () => void;
  /** With `collab`: the editor went away with a formula's source written and not yet in the body. */
  onDraftDropped?: () => void;
  /**
   * ⌘S or Ctrl+S was pressed in the editor (`save-key.ts`): a version of the
   * body is to be kept now. The browser's dialog to save the page never
   * opens, also without this.
   */
  onSave?: (() => void) | undefined;
  /**
   * Opens the academic table and citation studio for this editor, which
   * puts what it builds at the caret. With it, `/` offers the studio
   * outside a table. Read whenever the slash menu opens.
   */
  academic?: ((editor: Editor) => void) | undefined;
  /** Opens the filing comparison studio for this editor, as `academic` opens its studio. */
  filing?: ((editor: Editor) => void) | undefined;
  /** Track-changes mode (`'edit'` writes directly; `'suggest'` records tracked marks). */
  reviewMode?: EditorReviewMode | undefined;
  /** Signed-in user ID attributed to newly created suggestion marks. */
  authorId?: string | undefined;
  /** Offered in SelectionBubbleBar to start a new inline comment thread on the selection. */
  onRequestInlineComment?: ((selection: InlineCommentSelection) => void) | undefined;
  /** Invoked when a reader clicks an anchored inline comment highlight span. */
  onClickInlineThread?: ((threadId: string, anchor: HTMLElement) => void) | undefined;
  /** Invoked when a reader clicks a tracked suggestion mark (`ins` or `del`). */
  onClickSuggestion?: ((suggestionId: string, anchor: HTMLElement) => void) | undefined;
  /** Invoked after every document-changing editor transaction (e.g. to refresh suggestion list). */
  onEditorDocChange?: ((editor: Editor) => void) | undefined;
  /** Optional SSRF-safe `/북마크` unfurl callback (`POST /w/{ws}/bookmarks/unfurl`). */
  unfurlBookmark?: UnfurlBookmarkFn | undefined;
}
