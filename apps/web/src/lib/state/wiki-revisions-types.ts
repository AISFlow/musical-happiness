/**
 * Types for wiki revision line diffing, immutable SHA-256 ELN revision sealing
 * (`연구노트 시점 봉인`), reviewer/PI counter-sign (`점검자 확인`), verification receipts,
 * and 1-click atomic `EDU`/`IRB`/`TEAM` workspace starter templates.
 *
 * Pure TypeScript types (0 B emitted at runtime).
 */
import type { Container, ContainerVisibility } from '../logic/wire.ts';
import type { BoardForm } from './board-form-types.ts';

export type WikiDiffLineKind = 'equal' | 'added' | 'removed';

export interface WikiDiffLine {
  kind: WikiDiffLineKind;
  fromLine: number | null;
  toLine: number | null;
  text: string;
}

export interface WikiDiffHunk {
  fromStart: number;
  fromCount: number;
  toStart: number;
  toCount: number;
  lines: WikiDiffLine[];
}

export interface WikiRevisionDiff {
  fromVersion: number;
  toVersion: number;
  truncated: boolean;
  addedLines: number;
  removedLines: number;
  hunks: WikiDiffHunk[];
}

export interface SealSignOff {
  id: string;
  reviewerId: string;
  signedAt: number;
  note: string;
}

/** An attachment of a sealed revision, as the file version that was sealed. */
export interface SealedAttachment {
  name: string;
  fileId: string;
  fileVersion: number;
  blobId: string | null;
  sha256: string;
}

export interface WikiRevisionSeal {
  id: string;
  wikiId: string;
  pageId: string;
  version: number;
  contentSha256: string;
  attachments: SealedAttachment[];
  sealedBy: string;
  sealedAt: number;
  note: string;
  signOffs: SealSignOff[];
}

export interface SealVerification {
  verified: boolean;
  expectedSha256: string;
  computedSha256?: string | null | undefined;
  digestAlgorithm: string;
  digestVersion: string;
  sealedAtRfc3339: string;
  attachmentCount: number;
  missingAttachments: string[];
  seal: WikiRevisionSeal;
}

export interface DownloadedReceipt {
  bytes: Blob;
  name: string;
}

export interface WikiRevisions {
  diff(
    wikiId: string,
    pageId: string,
    fromVersion: number,
    toVersion: number,
  ): Promise<WikiRevisionDiff>;
  /** Every seal of the page, newest first: the server lists them a page at a time. */
  listSeals(wikiId: string, pageId: string): Promise<WikiRevisionSeal[]>;
  seal(wikiId: string, pageId: string, version: number, note: string): Promise<WikiRevisionSeal>;
  verifySeal(wikiId: string, pageId: string, version: number): Promise<SealVerification>;
  counterSign(
    wikiId: string,
    pageId: string,
    version: number,
    note: string,
  ): Promise<WikiRevisionSeal>;
  downloadReceipt(wikiId: string, pageId: string, version: number): Promise<DownloadedReceipt>;
}

export interface WikiRevisionsOfBackend {
  readonly wikiRevisions?: () => Promise<WikiRevisions>;
}

export type StarterTemplatePreset = 'edu_lab_seminar' | 'irb_recruitment' | 'team_project';

export interface StarterTemplateCreated {
  preset: StarterTemplatePreset;
  containers: Container[];
  form: BoardForm | null;
}

export interface StarterTemplates {
  create(
    workspaceId: string,
    preset: StarterTemplatePreset,
    visibility?: ContainerVisibility,
  ): Promise<StarterTemplateCreated>;
}

export interface StarterTemplatesOfBackend {
  readonly starterTemplates?: () => Promise<StarterTemplates>;
}
