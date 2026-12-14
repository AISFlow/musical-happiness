/**
 * Server-authority types and backend surface extensions: caller-scoped
 * `ContainerPermissions`, atomic board view/card operations (one property
 * value on many cards among them), cross-workspace
 * container copy, and the account/workspace `'Today'` hub.
 */
import type {
  ContainerPermissions,
  MemberRole,
  MyContainerPermissions,
} from '../logic/container-members.ts';
import type { Recurrence } from '../logic/recurrence.ts';
import type { BoardView, Container, DeadlineTzMode, PropertyValue } from '../logic/wire.ts';

import type { CardPatch, CardSummary, CardTelling, Comment, ViewDraft } from './backend.ts';
import type { LearningTodayItem, TodayReviewItem } from './course-types.ts';

export type { ContainerPermissions, MyContainerPermissions };

/** Container returned by `GET /containers/{id}` with caller-scoped server permissions. */
export interface ContainerRead extends Container {
  permissions: ContainerPermissions;
  joinPermissions?: ContainerPermissions;
  joinRole?: Exclude<MemberRole, ''>;
}

/** Maximum initial user or team grants accepted per container creation request (`InitialContainerMembers`). */
export const INITIAL_MEMBERS_MAX = 200;

export const READ_ONLY_PERMISSIONS: ContainerPermissions = {
  canEdit: false,
  canComment: false,
  canManageProperties: false,
  canManageVisibility: false,
  canManageRoles: false,
  canDelete: false,
  canShare: false,
  canManageOthersComments: false,
};

/** Extracts caller-scoped `MyContainerPermissions` from a container or snapshot read. */
export function accessOf(read: {
  permissions: ContainerPermissions;
  joinPermissions?: ContainerPermissions;
  joinRole?: Exclude<MemberRole, ''>;
}): MyContainerPermissions {
  return {
    ...read.permissions,
    ...(read.joinPermissions === undefined ? {} : { joinPermissions: read.joinPermissions }),
    ...(read.joinRole === undefined ? {} : { joinRole: read.joinRole }),
  };
}

/** Strips caller-scoped permission fields so `Container` records stay safe in shared caches. */
export function containerOnly(read: ContainerRead): Container {
  const { permissions: _permissions, joinPermissions: _join, joinRole: _role, ...container } = read;
  return container;
}

/** Result of creating, moving, or duplicating a board view in one fractional-indexing transaction. */
export interface BoardViewWriteResult {
  view: BoardView;
  companionViews: BoardView[];
}

/** Atomic multi-card move request (`POST /boards/{boardId}/views/{viewId}/card-moves`). */
export interface CardMovesInput {
  cardIds: readonly string[];
  groupPropertyId?: string | null;
  groupValue?: PropertyValue | null;
  afterCardId?: string | null;
  /**
   * The `updatedAt` of moved cards as they were read, by card: where the move gives
   * them the group's value, it is refused (409) if one changed since. Sent for the cards
   * it completes that advance their own due date, so that one occurrence is not
   * completed twice.
   */
  readAt?: Readonly<Record<string, number>>;
}

export interface CardMovesOutput {
  /** The moved cards, in their new places. */
  cards: CardSummary[];
  /** The other cards the server numbered anew to leave the moved ones room. */
  companionCards: CardSummary[];
}

/**
 * One card an undo sets back (`revertCards`): values it gets back and loses,
 * its place back (`''` for none), and the next card a completion made, which
 * goes again while the card repeats as it did; or the rule a completion of its
 * last occurrence took away (`recurrence`, not with `takeBackNext`); and the
 * body before a completion that advanced it in place unchecked its task items
 * (`restoreTasks`), given back only while nothing was written in it since.
 */
export interface CardRevertInput {
  cardId: string;
  updatedProperties?: Record<string, PropertyValue>;
  deletedProperties?: readonly string[];
  order?: string;
  takeBackNext?: { nextId: string; recurrence: Recurrence };
  recurrence?: Recurrence;
  restoreTasks?: boolean;
}

/**
 * What `revertCards` set back: the cards, the next cards it took back, and the
 * cards asked to have their task items back whose body stays (it was written
 * since the completion).
 */
export interface CardRevertOutput {
  cards: CardSummary[];
  deletedNextIds: string[];
  tasksNotRestored: string[];
}

/** The most cards one request of the board's batch routes takes (`batchPatchCards`, `batchDeleteCards`, card moves). */
export const CARD_BATCH_LIMIT = 200;

/** What `batchPatchCards` sets and clears on every card it is given alike: property values only. */
export type CardPropertiesPatch = Pick<CardPatch, 'updatedProperties' | 'deletedProperties'>;

/**
 * What `batchPatchCards` sends: the values, and the `updatedAt` of cards as they were
 * read, by card, refused (409) if one changed since. Sent for the cards it completes
 * that advance their own due date, so that one occurrence is not completed twice.
 */
export interface CardBatchWrite extends CardPropertiesPatch {
  readAt?: Readonly<Record<string, number>>;
}

/** Request and response for `POST /w/{ws}/containers/{containerId}/copy-to-workspace`. */
export interface CopyToWorkspaceInput {
  targetWorkspaceId: string;
  title?: string | null;
}

export interface CopiedContainerOutput {
  container: Container;
  missingFilesCount: number;
}

export interface TodayWorkspaceMeta {
  workspaceId: string;
  workspaceName: string;
  orgId: string;
  orgName: string;
  isPersonal: boolean;
}

export interface TodayCardItem {
  workspace: TodayWorkspaceMeta;
  boardId: string;
  boardTitle: string;
  boardIcon: string;
  cardId: string;
  cardNumber?: number | null;
  title: string;
  icon: string;
  dueDate: string;
  dueAtMillis?: number | null;
  /** Where a whole day it is due on ends: `utc` or `aoe` (its `dueAtMillis` is then that moment); left out for the reader's. */
  deadlineTzMode?: DeadlineTzMode | undefined;
  overdueDays: number;
  recurrence?: Recurrence | undefined;
  /** When the card last changed: the `readAt` of its completion from here. */
  updatedAt: number;
}

export type TodayUnitEntry = LearningTodayItem & { workspace: TodayWorkspaceMeta };
export type TodayReviewEntry = TodayReviewItem & { workspace: TodayWorkspaceMeta };

export interface TodayMeetingItem {
  workspace: TodayWorkspaceMeta;
  containerId: string;
  courseTitle: string;
  meetingId: string;
  title: string;
  startsAt: number;
  endsAt?: number | null;
  location: string;
}

/** A trip under way or soon, on the hub of today. */
export interface TodayTripItem {
  workspace: TodayWorkspaceMeta;
  containerId: string;
  tripTitle: string;
  tripIcon: string;
  startDate: string;
  endDate: string;
  /** 0 or less: under way. */
  daysUntilStart: number;
  /** The trip's checklists, ticked of all. */
  tasksDone: number;
  tasksTotal: number;
  /** The day note whose day is today, if the trip has one. */
  todayNote?: TodayTripNote | null;
}

/** A trip's note of today, with its checklist. */
export interface TodayTripNote {
  noteId: string;
  /** Empty for a day its writers did not name, which the reader's language names. */
  title: string;
  /** Its place among the trip's days in their order, from 1. */
  place: number;
  tasksDone: number;
  tasksTotal: number;
}

export interface AccountToday {
  today: string;
  lockedWorkspaceCount: number;
  cards: TodayCardItem[];
  hasMoreCards: boolean;
  units: TodayUnitEntry[];
  hasMoreUnits: boolean;
  reviews: TodayReviewEntry[];
  hasMoreReviews: boolean;
  meetings: TodayMeetingItem[];
  hasMoreMeetings: boolean;
  /** Trips under way or starting within a week. */
  trips: TodayTripItem[];
  hasMoreTrips: boolean;
  /** The reader's goals under way that ask for this week's check-in. */
  dueGoalCheckins: TodayGoalCheckin[];
  hasMoreDueGoalCheckins: boolean;
}

/** A goal of the reader's that asks for this week's check-in, on Today. */
export interface TodayGoalCheckin {
  goalId: string;
  title: string;
  periodLabel: string;
  status: 'on_track' | 'at_risk' | 'off_track' | 'achieved' | 'dropped';
  lastCheckinAt: number | null;
  workspace: TodayWorkspaceMeta;
}

export interface WorkspaceToday {
  today: string;
  workspace: TodayWorkspaceMeta;
  cards: TodayCardItem[];
  hasMoreCards: boolean;
  units: TodayUnitEntry[];
  hasMoreUnits: boolean;
  reviews: TodayReviewEntry[];
  hasMoreReviews: boolean;
  meetings: TodayMeetingItem[];
  hasMoreMeetings: boolean;
  trips: TodayTripItem[];
  hasMoreTrips: boolean;
}

/** Server-authority endpoints on `Backend`. */
export interface ServerAuthorityOfBackend {
  /** Number of days deleted items stay in the trash before permanent deletion (`ClientConfig`). */
  trashRetentionDays(): Promise<number>;
  /** Maximum archive import size in bytes (`ClientConfig.maxImportBytes`). */
  maxImportBytes?(): Promise<number>;
  /** Caller-specific effective permissions and optional join offer on `containerId`. */
  myPermissions(containerId: string): Promise<MyContainerPermissions>;
  /** Copies a live board, wiki, or course into `request.targetWorkspaceId`. */
  copyContainerToWorkspace(
    containerId: string,
    request: CopyToWorkspaceInput,
  ): Promise<CopiedContainerOutput>;
  /** Account-wide `'Today'` hub summary across session-opened workspaces. */
  accountToday(): Promise<AccountToday>;
  /** Single-workspace `'Today'` summary. */
  workspaceToday(workspaceId: string): Promise<WorkspaceToday>;
  /** Creates a board view via fractional-indexing (`POST /boards/{boardId}/views`). */
  writeView(boardId: string, draft: ViewDraft): Promise<BoardViewWriteResult>;
  /** Moves a board view right after `after` (`""` or `null` for start). */
  moveView(boardId: string, viewId: string, after: string | null): Promise<BoardViewWriteResult>;
  /** Duplicates a board view (`POST /boards/{boardId}/views/{viewId}/duplicate`). */
  duplicateView(
    boardId: string,
    viewId: string,
    title?: string,
    after?: string | null,
  ): Promise<BoardViewWriteResult>;
  /** Atomically duplicates a card and its files (`POST /boards/{boardId}/cards/{cardId}/duplicate`). */
  duplicateCard(boardId: string, cardId: string, asTemplate?: boolean): Promise<CardSummary>;
  /** Atomically moves cards in a view and optionally updates their grouping property. */
  moveViewCards(
    boardId: string,
    viewId: string,
    move: CardMovesInput,
    telling?: CardTelling,
  ): Promise<CardMovesOutput>;
  /**
   * Sets and clears the same property values on `1..=200` distinct cards of
   * a board, all or none (`POST /boards/{boardId}/cards/batch-patch`): each
   * card as `patchCard` with only those values would change it. The cards as
   * they are then, in the order of `cardIds`.
   */
  batchPatchCards(
    boardId: string,
    cardIds: readonly string[],
    patch: CardBatchWrite,
    telling?: CardTelling,
  ): Promise<CardSummary[]>;
  /**
   * Sets `1..=200` distinct cards of a board back, all or none
   * (`POST /boards/{boardId}/cards/batch-revert`): what an undo of a change
   * of several cards writes. A card in the trash is passed over.
   */
  revertCards(
    boardId: string,
    cards: readonly CardRevertInput[],
    telling?: CardTelling,
  ): Promise<CardRevertOutput>;
  /** Deletes up to 200 cards in a single transaction as individually restorable entries. */
  batchDeleteCards(boardId: string, cardIds: readonly string[]): Promise<void>;
  /** Restores up to 200 deleted cards in a single transaction. */
  batchRestoreCards(boardId: string, cardIds: readonly string[]): Promise<CardSummary[]>;
  /** Deletes a card comment via the formal card comments endpoint. */
  deleteComment(boardId: string, cardId: string, commentId: string): Promise<void>;
  /** Restores a deleted card comment via the formal card comments endpoint. */
  restoreComment(boardId: string, cardId: string, commentId: string): Promise<Comment>;
}
