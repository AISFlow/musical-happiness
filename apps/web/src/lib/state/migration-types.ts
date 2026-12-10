/**
 * Types for the Soft-Landing Migration Wizard Hub (`/w/{workspaceId}/migrate`),
 * loaded lazily behind `Backend.migrations`.
 */
import type { ContainerKind } from '../logic/wire.ts';

import type { UploadOptions } from './backend-model.ts';
import type { ImportCounts, ImportWarning } from './import-types.ts';

/** Source format identifiers registered in the server's extensible `MIGRATION_REGISTRY`. */
export type MigrationFormat =
  | 'fvoci'
  | 'notion'
  | 'obsidian'
  | 'trello'
  | 'document'
  | 'spreadsheet'
  | 'anki'
  | 'bibliography'
  | 'common_cartridge'
  | ExportFormat;

/** Other apps' exports the import route reads, registered in the hub (29T, 29R, 29S). */
export type ExportFormat =
  | 'ics'
  | 'todoist'
  | 'ticktick'
  | 'ms_todo'
  | 'dayone'
  | 'confluence'
  | 'jira'
  | 'linear'
  | 'github'
  | 'asana'
  | 'evernote'
  | 'keep'
  | 'bear'
  | 'apple_notes'
  | 'logseq'
  | 'roam';

/** Concept & terminology bridge keys returned by the server (`fvoci` + 7 external source guides). */
export type ConceptBridgeKey =
  | 'fvoci'
  | 'notion'
  | 'obsidian'
  | 'trello_jira_linear'
  | 'confluence_office'
  | 'evernote_keep_day_one'
  | 'spreadsheet_csv'
  | 'academic_lms';

/** The 7 external source pills shown in `SoftLandingBridge.svelte`. */
export type BridgeSourcePillKey = Exclude<ConceptBridgeKey, 'fvoci'>;

/** Destination fvoci module badges returned by dry-run inspection. */
export type MigrationTargetModule =
  'board' | 'wiki' | 'diary' | 'journal' | 'reader' | 'library' | 'flashcards' | 'course';

/** External author discovered during read-only dry-run inspection. */
export interface DetectedMigrationAuthor {
  readonly externalKey: string;
  readonly displayName: string;
  readonly email: string | null;
  readonly suggestedMemberId: string | null;
}

/** Active non-guest member of the target workspace eligible as an author-mapping target. */
export interface MigrationWorkspaceMember {
  readonly id: string;
  readonly username: string;
  readonly displayName: string;
}

/** Read-only dry-run inspection response (`POST /api/v1/w/{workspaceId}/migrations/inspect`). */
export interface InspectMigrationResponse {
  readonly detectedFormat: MigrationFormat;
  readonly sourceProduct: string;
  readonly conceptBridgeKey: ConceptBridgeKey;
  readonly targetModules: readonly MigrationTargetModule[];
  readonly estimatedItems: number;
  readonly attachmentCount: number;
  readonly detectedAuthors: readonly DetectedMigrationAuthor[];
  readonly availableMembers: readonly MigrationWorkspaceMember[];
  readonly warnings: readonly ImportWarning[];
}

/** Prepared upload session + dry-run inspection ready for Step 2 preview and commit. */
export interface PreparedMigrationUpload {
  readonly uploadId: string;
  readonly fileName: string;
  readonly fileBytes: number;
  readonly inspection: InspectMigrationResponse;
}

/** Request payload for `POST /api/v1/w/{workspaceId}/migrations/commit`. */
export interface CommitMigrationInput {
  readonly uploadId: string;
  readonly format?: MigrationFormat;
  readonly authorMap?: Readonly<Record<string, string>>;
  readonly skipDuplicates?: boolean;
  /** For an Anki deck: keep where Anki's reviews left each card (default `true`). */
  readonly keepScheduling?: boolean;
}

/** Newly created container returned for 1-click navigation on the Soft-Landing Launchpad. */
export interface CreatedMigrationContainer {
  readonly id: string;
  readonly kind: ContainerKind;
  readonly title: string;
  readonly path: string;
}

/** Commit summary stamped with the exact committed `MigrationFormat`. */
export interface MigrationSummary {
  readonly format: MigrationFormat;
  readonly imported: ImportCounts;
  readonly membersLeftOut: number;
  readonly containerIds: readonly string[];
  readonly skipped: readonly ImportWarning[];
  readonly warnings: readonly ImportWarning[];
  readonly warningsOmitted?: number;
}

/** Commit response (`POST /api/v1/w/{workspaceId}/migrations/commit`). */
export interface CommitMigrationResponse {
  readonly summary: MigrationSummary;
  readonly createdContainers: readonly CreatedMigrationContainer[];
  readonly detectedFormat: MigrationFormat;
  readonly sourceProduct: string;
  readonly conceptBridgeKey: ConceptBridgeKey;
}

/** Lazy client boundary for `/w/{workspaceId}/migrate`. */
export interface MigrationHubApi {
  /**
   * Uploads `file` via resumable TUS (`purpose=import`) so large archives never upload
   * twice, then runs read-only dry-run format sniffing and author discovery.
   */
  uploadAndInspect(
    workspaceId: string,
    file: File,
    options?: UploadOptions,
  ): Promise<PreparedMigrationUpload>;
  /** Commits a previously inspected `uploadId` into `workspaceId` with optional `authorMap`. */
  commit(
    workspaceId: string,
    input: CommitMigrationInput,
    signal?: AbortSignal,
  ): Promise<CommitMigrationResponse>;
  /** Terminates an uncommitted TUS `purpose=import` upload session quietly. */
  discardUpload(workspaceId: string, uploadId: string): Promise<void>;
}

/** Mixin added to `Backend`. */
export interface MigrationsOfBackend {
  readonly migrations?: () => Promise<MigrationHubApi>;
}
