/**
 * What an open file goes through in the editor (`EditingSession`, `editing.svelte.ts`): the
 * document handed over, the limits it is held to, how it opens, and how a save of it goes.
 */
import type { EditFailure, EditFormat, Loss, Recount } from './editor-protocol.ts';
import { ENGINE_FETCH_LIMIT } from './engine.ts';
import { VIEW_LIMIT_BYTES } from './formats.ts';
import { frameAddress, type BeforeFile } from './session.svelte.ts';
import type { FileVersion, VersionUpload } from './versions.svelte.ts';

/** The document handed to the editor. */
export interface EditedFile {
  name: string;
  format: EditFormat;
  /** The bytes of the version being edited. */
  bytes: ArrayBuffer;
  /** That version's number: what a new version is written from. */
  version: number;
}

export interface EditLimits {
  /** The largest file saved, in bytes. */
  bytes: number;
  /** How long the frame may take to get ready, to open the document, and to export it, in milliseconds. */
  ready: number;
  open: number;
  export: number;
  /** How long the app may take to fetch rhwp's engine, when it has not yet. */
  engine: number;
}

export const EDIT_LIMITS: EditLimits = {
  bytes: VIEW_LIMIT_BYTES,
  ready: 15_000,
  open: 60_000,
  export: 60_000,
  engine: ENGINE_FETCH_LIMIT,
};

export type EditStatus =
  | { name: 'opening' }
  | { name: 'ready'; pages: number }
  | { name: 'failed'; reason: EditFailure | 'slow' | BeforeFile };

/** Why a save did not go through. */
export type SaveFailure =
  /** The editor gave no document, or no report of what it loses. */
  | 'export'
  /** What it gave is not a file of the format opened, or is larger than is saved. */
  | 'not-a-document'
  | 'too-large'
  /** It did not go up, or the server refused it: the stack of uploads says why. */
  | 'upload'
  /** The reader gave its upload up, in the stack of uploads. */
  | 'stopped'
  /** The organization's plan does not allow Hangul web studio editing (`403 plan_limit`). */
  | 'plan'
  | 'refused';

/** What was exported and waits for the writer's choice. */
export interface Exported {
  request: number;
  file: File;
}

export type Saving =
  | { name: 'idle' }
  | { name: 'exporting' }
  /** A save asked from inside the sandboxed frame always confirms in the parent UI first. */
  | { name: 'confirm'; exported: Exported }
  /**
   * The saved file loses something (as rhwp says, or the frame finds), takes a distribution
   * document's protection away, or reads back with other counts of pages or controls than the
   * document in the editor: the writer chooses.
   */
  | {
      name: 'lossy';
      count: number;
      losses: readonly Loss[];
      unprotected: boolean;
      recounts: readonly Recount[];
      exported: Exported;
    }
  | { name: 'storing' }
  /** The file got a newer version meanwhile: the writer chooses. */
  | { name: 'stale'; request: number; upload: VersionUpload }
  | { name: 'failed'; reason: SaveFailure };

/** What the last save came to. */
export type Saved =
  | { as: 'version'; version: FileVersion }
  /** A file of its own beside the edited one, by the name the server kept it under. */
  | { as: 'apart'; name: string };

export const MIME: Record<EditFormat, string> = {
  hwp: 'application/x-hwp',
  hwpx: 'application/hwp+zip',
};

/** The address of the editor's frame: the editor's profile for a host that owns opening and saving. */
export function editorAddress(document: Document): string {
  return `${frameAddress(document).replace('viewer-frame.html', 'editor-frame.html')}?chrome=embed`;
}
