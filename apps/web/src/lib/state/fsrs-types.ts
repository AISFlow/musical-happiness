/**
 * Personal FSRS spaced-repetition flashcards, source anchors, and bounded Anki
 * `.tsv` I/O at the data boundary (`Backend.fsrs`). Fetched on demand when the
 * review workspace or flashcard dialog is opened so pre-auth, board, and wiki
 * entry chunks carry zero bytes of FSRS code.
 */
import type { DownloadedFile } from './backend-model.ts';

export type FsrsCardKind = 'qa' | 'cloze';
export type FsrsSourceKind = 'wiki' | 'card' | 'unit' | 'file' | 'paper' | 'reader';
export type FsrsState = 'new' | 'learning' | 'review' | 'relearning';
export type FsrsRating = 'again' | 'hard' | 'good' | 'easy';

export interface FsrsSourceAnchor {
  kind: FsrsSourceKind;
  containerId?: string | null;
  targetId: string;
  pageNumber?: number | null;
  sectionAnchor?: string;
  quote?: string;
}

export interface FsrsIntervalPreview {
  intervalSeconds: number;
  dueAt: number;
}

export interface FsrsIntervalPreviews {
  again: FsrsIntervalPreview;
  hard: FsrsIntervalPreview;
  good: FsrsIntervalPreview;
  easy: FsrsIntervalPreview;
}

export interface FsrsCardView {
  id: string;
  workspaceId: string;
  deckContainerId: string | null;
  cardKind: FsrsCardKind;
  front: string;
  back: string;
  clozeIndex: number;
  tags: string[];
  source: FsrsSourceAnchor | null;
  state: FsrsState;
  stability: number;
  difficulty: number;
  elapsedDays: number;
  scheduledDays: number;
  reps: number;
  lapses: number;
  dueAt: number;
  lastReviewAt: number | null;
  createdAt: number;
  updatedAt: number;
  nextIntervals: FsrsIntervalPreviews;
}

export interface FsrsCardList {
  cards: FsrsCardView[];
  dueCount: number;
  totalCount: number;
  canUseFsrs: boolean;
}

export interface FsrsReviewLog {
  id: string;
  cardId: string;
  rating: FsrsRating;
  stateBefore: FsrsState;
  stateAfter: FsrsState;
  stabilityBefore: number;
  stabilityAfter: number;
  difficultyBefore: number;
  difficultyAfter: number;
  elapsedDays: number;
  scheduledDays: number;
  reviewedAt: number;
}

export interface ReviewedFsrsCard {
  card: FsrsCardView;
  log: FsrsReviewLog;
}

export interface FsrsSourceJump {
  available: boolean;
  reason: string | null;
  sourceKind: FsrsSourceKind | null;
  containerId: string | null;
  targetId: string | null;
  containerTitle: string | null;
  targetTitle: string | null;
  fileSize: number | null;
  pageNumber: number | null;
  sectionAnchor: string | null;
  quote: string | null;
}

export interface AnkiImportResult {
  importedCount: number;
  skippedCount: number;
  warnings: string[];
  cards: FsrsCardView[];
}

export interface ListFsrsCardsQuery {
  dueOnly?: boolean | undefined;
  deckContainerId?: string | undefined;
  sourceKind?: FsrsSourceKind | undefined;
  sourceTargetId?: string | undefined;
  tag?: string | undefined;
  limit?: number | undefined;
}

export interface CreateFsrsCardRequest {
  cardKind: FsrsCardKind;
  front: string;
  back?: string;
  clozeIndex?: number | null;
  deckContainerId?: string | null;
  tags?: string[];
  source?: FsrsSourceAnchor | null;
}

export interface PatchFsrsCardRequest {
  front?: string | null;
  back?: string | null;
  clozeIndex?: number | null;
  tags?: string[] | null;
}

export interface ImportAnkiTsvRequest {
  content: string;
  deckContainerId?: string | null;
}

export interface ExportAnkiTsvOptions {
  deckContainerId?: string | undefined;
  bom?: boolean | undefined;
}

export interface FsrsApi {
  listCards(
    workspaceId: string,
    query?: ListFsrsCardsQuery,
    signal?: AbortSignal,
  ): Promise<FsrsCardList>;
  createCard(workspaceId: string, request: CreateFsrsCardRequest): Promise<FsrsCardView>;
  patchCard(
    workspaceId: string,
    cardId: string,
    request: PatchFsrsCardRequest,
  ): Promise<FsrsCardView>;
  deleteCard(workspaceId: string, cardId: string): Promise<void>;
  reviewCard(workspaceId: string, cardId: string, rating: FsrsRating): Promise<ReviewedFsrsCard>;
  resolveSource(workspaceId: string, cardId: string, signal?: AbortSignal): Promise<FsrsSourceJump>;
  importTsv(workspaceId: string, request: ImportAnkiTsvRequest): Promise<AnkiImportResult>;
  exportTsv(workspaceId: string, options?: ExportAnkiTsvOptions): Promise<DownloadedFile>;
}

export interface FsrsOfBackend {
  /** Personal FSRS flashcards API, dynamically imported on first use. */
  readonly fsrs?: () => Promise<FsrsApi>;
}
