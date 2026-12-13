/**
 * Types for importing archives and external exports (`fvoci`, `trello`, `notion`,
 * `obsidian`, `ics`, `todoist`, `ticktick`, `mstodo`, `dayone`, `confluence`, the issue
 * trackers `jira`, `linear`, `github`, `asana`, and the notes of `evernote`, `keep`,
 * `bear`, `applenotes`, `logseq`, `roam`) through the backend boundary; `obsidian` is a
 * vault as a ZIP.
 */
import type { UploadOptions } from './backend.ts';
import type { SpreadsheetWarning } from './spreadsheet-import-types.ts';

/** Source format selectable in workspace-level archive import. */
export type WorkspaceImportFormat =
  | 'fvoci'
  | 'trello'
  | 'notion'
  | 'obsidian'
  | 'ics'
  | 'todoist'
  | 'ticktick'
  | 'mstodo'
  | 'confluence'
  | 'jira'
  | 'linear'
  | 'github'
  | 'asana'
  | 'evernote'
  | 'keep'
  | 'bear'
  | 'applenotes'
  | 'logseq'
  | 'roam';

/** Source format selectable inside the board-level calendar & tasks import tab. */
export type BoardExternalFormat = 'ics' | 'todoist' | 'ticktick' | 'mstodo';

/** Source format accepted or reported across archive and diary imports. */
export type ImportFormat = WorkspaceImportFormat | 'dayone';

/** Supported workspace import formats in display order. */
export const IMPORT_FORMATS: readonly WorkspaceImportFormat[] = [
  'fvoci',
  'trello',
  'notion',
  'obsidian',
  'ics',
  'todoist',
  'ticktick',
  'mstodo',
  'confluence',
  'jira',
  'linear',
  'github',
  'asana',
  'evernote',
  'keep',
  'bear',
  'applenotes',
  'logseq',
  'roam',
];

/** Supported board-level calendar & task import formats in display order. */
export const BOARD_EXTERNAL_FORMATS: readonly BoardExternalFormat[] = [
  'ics',
  'todoist',
  'ticktick',
  'mstodo',
];

/** The formats whose notes become the pages of one wiki, which may be grouped by month. */
export const NOTE_FORMATS: ReadonlySet<ImportFormat> = new Set([
  'evernote',
  'keep',
  'bear',
  'applenotes',
  'logseq',
  'roam',
]);

/** How the pages of imported notes are grouped: as they are, or by the month each was made. */
export type NoteGrouping = 'none' | 'month';

/** Counts of entities created by an import. */
export interface ImportCounts {
  readonly boards: number;
  readonly wikis: number;
  readonly courses?: number;
  readonly cards: number;
  readonly pages: number;
  readonly units?: number;
  readonly entries?: number;
  readonly journals?: number;
  readonly journalEntries?: number;
  readonly comments: number;
  readonly files: number;
  readonly flashcards?: number;
  readonly references?: number;
}

/** Machine-readable category for a skipped or degraded import item. */
export type ImportWarningCode =
  | 'external_attachment_linked'
  | 'external_image_linked'
  | 'missing_local_asset'
  | 'closed_item_skipped'
  | 'content_truncated'
  | 'markdown_degraded'
  | 'unsupported_entry_skipped'
  | 'duplicate_skipped'
  | 'unresolved_reference'
  | 'csv_row_warning';

/** One skipped or degraded item recorded during an import. */
export interface ImportWarning {
  readonly code: ImportWarningCode;
  readonly item: string;
  readonly reason: string;
  readonly spreadsheetWarning?: SpreadsheetWarning;
}

/** Result summary returned after a completed import. */
export interface ImportSummary {
  readonly format: ImportFormat;
  readonly imported: ImportCounts;
  /** How many members of a native archive's boards were left out because they are not in the workspace. */
  readonly membersLeftOut: number;
  /** Identifiers of the newly created or targeted containers, in creation order. */
  readonly containerIds: readonly string[];
  /** Items skipped during conversion or import. */
  readonly skipped: readonly ImportWarning[];
  /** Non-fatal degradation notices (e.g. external URLs preserved as links). */
  readonly warnings: readonly ImportWarning[];
  /** Additional notices omitted past the server reporting cap, if any. */
  readonly warningsOmitted?: number;
}

/** Alias kept for callers that refer to the completed import summary as `Imported`. */
export type Imported = ImportSummary;

/** Options for uploading a file for the server to import, and asking it to. */
export interface ImportUploadOptions extends UploadOptions {
  /**
   * Told `true` as the import is asked for: from then on the server may hold the
   * upload, and giving the request up would not stop the import. Told `false` when the
   * server had no room and the import waits to be asked for again: nothing holds it then.
   */
  onHeld?: (held: boolean) => void;
}

/** Options for uploading and importing an archive or external export. */
export interface ImportOptions extends ImportUploadOptions {
  /** Source format; defaults to `'fvoci'` when omitted. */
  format?: ImportFormat;
  /** Optional target board ID when appending `.ics` or task-manager items onto an existing board. */
  boardId?: string;
  /** How the pages of notes are grouped; `'none'` when omitted. */
  grouping?: NoteGrouping;
}
