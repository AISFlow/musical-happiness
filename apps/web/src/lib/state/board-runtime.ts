/**
 * Permission resolution and live session runtime (watch subscription, write
 * queues, park/resume/close lifecycle, card previews, and open-card slot) for
 * `BoardStore` (`board.svelte.ts`).
 */
import type { Container, MemberRole } from '../logic/wire.ts';

import {
  READ_ONLY_PERMISSIONS,
  type CardSummary,
  type Change,
  type ContainerPermissions,
  type MyContainerPermissions,
} from './backend.ts';
import { handleBoardLoadFailure, readBoard } from './board-load.ts';
import {
  applyBoardChange,
  performBoardAction,
  receiveBoardCard,
  receiveBoardCards,
  refreshBoard,
  type BoardSyncInternals,
} from './board-sync.ts';
import { BoardWrites, cardWritesOf, viewWritesOf } from './board-writes.ts';
import type { BoardStore } from './board.svelte.ts';
import { CardPreviews } from './card-previews.svelte.ts';
import { ComputedValues } from './computed-values.svelte.ts';
import { CardStore } from './card.svelte.ts';
import { JoinOnWrite } from './join-on-write.ts';
import { lastCommentsOf } from './last-comments.ts';
import { MemberWrites } from './member-writes.ts';
import { propertyMovesOf } from './property-moves.ts';
import { receiveView } from './view-moves.ts';
import type { LoadStatus } from './workspace.svelte.ts';

export function isBoardJoinable(
  status: LoadStatus,
  board: Container | undefined,
  role: MemberRole,
  permissions?: MyContainerPermissions,
): boolean {
  if (status !== 'ready' || board?.visibility !== 'open' || board.isTemplate) return false;
  if (permissions?.joinRole !== undefined) return true;
  return role === '';
}

export function effectiveBoardPermissions(store: BoardStore): ContainerPermissions {
  if (store.joinsOnWrite && store.permissions.joinPermissions) {
    return store.permissions.joinPermissions;
  }
  return store.permissions;
}

export class BoardRuntime {
  readonly store: BoardStore;
  readonly lastComments;
  readonly boardWrites: BoardWrites;
  readonly cardWrites;
  readonly viewWrites;
  readonly people: MemberWrites;
  readonly propertyMoves;

  #previews: CardPreviews | undefined;
  #computed: ComputedValues | undefined;
  #refreshing = 0;
  #permSeq = 0;
  #permAppliedSeq = 0;
  #stopWatching: (() => void) | undefined;
  #evictionGen = 0;
  readonly #joinOnWrite: JoinOnWrite;
  #closed = false;
  #parked = false;
  readonly #sync: BoardSyncInternals;

  constructor(store: BoardStore) {
    this.store = store;
    this.lastComments = lastCommentsOf(store);
    this.boardWrites = new BoardWrites(store);
    this.cardWrites = cardWritesOf(store);
    this.viewWrites = viewWritesOf(store);
    this.people = new MemberWrites(store);
    this.propertyMoves = propertyMovesOf(store);
    this.#joinOnWrite = new JoinOnWrite(store, () =>
      this.refreshPermissions(
        store.permissions.joinPermissions
          ? { ...store.permissions.joinPermissions }
          : store.role === ''
            ? { ...READ_ONLY_PERMISSIONS }
            : undefined,
      ),
    );
    this.#sync = {
      store,
      lastComments: this.lastComments,
      boardWrites: this.boardWrites,
      cardWrites: this.cardWrites,
      viewWrites: this.viewWrites,
      people: this.people,
      isInactive: this.isInactive,
      nextRefresh: () => ++this.#refreshing,
      currentRefresh: () => this.#refreshing,
      evictionGen: () => this.#evictionGen,
      nextPermSeq: () => this.nextPermSeq(),
      applyPermissions: (permissions, seq) => {
        this.applyPermissions(permissions, seq);
      },
      clampPermissions: () => {
        this.clampPermissions();
      },
      promoteJoinPermissions: (permissions) => {
        this.promoteJoinPermissions(permissions);
      },
      takeBoard: (board) => {
        if (!store.board || board.updatedAt >= store.board.updatedAt) store.board = board;
      },
      receiveCard: (card) => {
        receiveBoardCard(store, this.lastComments, this.cardWrites, card);
      },
      receiveCards: (cards) => {
        receiveBoardCards(store, this.lastComments, this.cardWrites, cards);
      },
      receiveView: (view) => {
        receiveView(store, this.viewWrites, view);
      },
      refreshPermissions: () => this.refreshPermissions(),
      refresh: () => this.refresh(),
    };
  }

  get previews(): CardPreviews {
    return (this.#previews ??= new CardPreviews(this.store.workspace.backend, this.store.boardId));
  }

  get computed(): ComputedValues {
    return (this.#computed ??= new ComputedValues(this.store.workspace, this.store.boardId));
  }

  isClosed(): boolean {
    return this.#closed;
  }

  readonly isInactive = (): boolean => this.#closed || this.#parked;

  markEvicted(): void {
    this.#evictionGen += 1;
    this.store.evicted = true;
  }

  nextPermSeq(): number {
    return ++this.#permSeq;
  }

  applyPermissions(permissions: MyContainerPermissions, seq: number): void {
    if (seq <= this.#permAppliedSeq) return;
    this.#permAppliedSeq = seq;
    const store = this.store;
    const before = store.permissions;
    const commentsChanged =
      before.canComment !== permissions.canComment ||
      before.canManageOthersComments !== permissions.canManageOthersComments;
    store.permissions = permissions;
    if (commentsChanged) void store.openCard?.refreshComments();
  }

  clampPermissions(): void {
    this.applyPermissions({ ...READ_ONLY_PERMISSIONS }, this.nextPermSeq());
  }

  promoteJoinPermissions(permissions: ContainerPermissions): void {
    this.applyPermissions({ ...permissions }, this.nextPermSeq());
  }

  /** Reads authoritative server permissions and optional join offer for the open board. */
  async refreshPermissions(fallback?: MyContainerPermissions): Promise<void> {
    const store = this.store;
    const visit = store.visit;
    const seq = this.nextPermSeq();
    try {
      const permissions = await store.workspace.backend.myPermissions(store.boardId);
      if (!this.isInactive() && store.visit === visit) {
        this.applyPermissions(permissions, seq);
      }
    } catch (error) {
      if (fallback && !this.isInactive() && store.visit === visit) {
        this.applyPermissions(fallback, seq);
      }
      // A session or workspace that ended is left; a board no longer open is told on its next reading.
      store.workspace.ends(error, true);
    }
  }

  #listen(): void {
    this.#stopWatching?.();
    this.#stopWatching = this.store.workspace.backend.watchContainer(
      this.store.boardId,
      (change: Change) => {
        applyBoardChange(this.#sync, change);
      },
    );
  }

  #detach(): void {
    this.#refreshing += 1;
    this.lastComments.cancel();
    this.#previews?.dispose();
    this.#computed?.pause();
    this.#stopWatching?.();
    this.#stopWatching = undefined;
    this.closeCard();
  }

  async load(): Promise<void> {
    const store = this.store;
    store.visit += 1;
    [this.#parked, store.revalidating, store.evicted] = [false, false, false];
    [store.status, store.missing] = ['loading', false];
    try {
      this.#listen();
      this.#computed?.resume();
      const permSeq = this.nextPermSeq();
      const [board, views, cards, members, permissions] = await readBoard(
        store.workspace,
        store.boardId,
      );
      if (this.isInactive()) return;
      [store.board, store.views, store.cards, store.members] = [board, views, cards, members];
      this.applyPermissions(permissions, permSeq);
      store.status = 'ready';
    } catch (error) {
      if (this.isClosed()) return;
      await handleBoardLoadFailure(store, error);
    }
  }

  writeJoined<T>(write: () => Promise<T>): Promise<T> {
    return this.#joinOnWrite.run(this.store.boardId, write);
  }

  park(): void {
    [this.#parked, this.store.revalidating] = [true, false];
    this.#detach();
  }

  async resume(): Promise<void> {
    if (this.#closed) return;
    const store = this.store;
    [this.#parked, store.revalidating] = [false, true];
    store.visit += 1;
    const visit = store.visit;
    this.#listen();
    this.#computed?.resume();
    try {
      await this.refresh();
    } finally {
      if (store.visit === visit) store.revalidating = false;
    }
  }

  close(): void {
    [this.#closed, this.#parked, this.store.revalidating] = [true, false, false];
    this.#detach();
  }

  refresh(): Promise<void> {
    return refreshBoard(this.#sync);
  }

  deleting(blockId: string, cardId?: string): void {
    this.lastComments.deleting(blockId, cardId);
  }

  receiveCard(card: CardSummary): void {
    receiveBoardCard(this.store, this.lastComments, this.cardWrites, card);
  }

  receiveCards(cards: readonly CardSummary[]): void {
    receiveBoardCards(this.store, this.lastComments, this.cardWrites, cards);
  }

  async moveProperty(propertyId: string, step: -1 | 1, among?: readonly string[]): Promise<void> {
    let moved = false;
    await performBoardAction(
      this.store,
      async () => {
        moved = await this.propertyMoves.move(propertyId, step, among);
      },
      async () => {
        if (moved) await this.propertyMoves.move(propertyId, step === 1 ? -1 : 1, among);
      },
      'moveProperty',
    );
  }

  async showCard(cardId: string): Promise<CardStore> {
    const store = this.store;
    if (store.openCard?.cardId === cardId) return store.openCard;
    store.openCard?.close();
    const card = new CardStore(store, cardId, () => void this.refresh());
    store.openCard = card;
    await card.load();
    return card;
  }

  closeCard(): void {
    this.store.openCard?.close();
    this.store.openCard = undefined;
  }
}
