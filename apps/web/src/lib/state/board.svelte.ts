/**
 * One open board: its definition, views, cards and members, kept up to date
 * while it is open, and every change a screen can make to them.
 */
import { formatCardKey } from '../logic/card-numbers.ts';
import {
  buildHierarchyIndex,
  statusPropertyOf,
  type HierarchyIndex,
} from '../logic/card-hierarchy.ts';
import type { BoardGroups, NoValueLabel } from '../logic/group.ts';
import type {
  BlockPatch,
  BoardView,
  Card,
  Container,
  ContainerMember,
  MemberRole,
  PropertyTemplate,
  PropertyValue,
} from '../logic/wire.ts';

import type { CardPropertiesPatch } from './authority-types.ts';
import {
  READ_ONLY_PERMISSIONS,
  type CardDraft,
  type CardSummary,
  type ContainerPermissions,
  type ContainerRole,
  type MyContainerPermissions,
  type ViewDraft,
} from './backend.ts';
import { joinOpenBoard } from './board-load.ts';
import {
  changeBoardCard,
  changeBoardContainer,
  changeBoardView,
  createBoardCard,
  createBoardView,
  deleteBoardView,
  duplicateBoardCard,
  rereadBoardViews,
} from './board-mutations.ts';
import {
  canDeleteBlockComment,
  canEditBlockComment,
  cardsOfBoardView,
  filteredCardsOfBoardView,
  groupingPropertyOf,
  groupsOfView,
  narrowBoardCards,
  roleOf,
  withCardProperty,
  withVisibility,
  type CardDrop,
  type CommentRightsTarget,
} from './board-parts.ts';
import { BoardRuntime, effectiveBoardPermissions, isBoardJoinable } from './board-runtime.ts';
import { deleteBoardCards } from './board-sync.ts';
import { showsDrop } from './card-drop-shown.ts';
import { dropCardsOn } from './card-drop.ts';
import type { CardPreviews } from './card-previews.svelte.ts';
import type { CardStore } from './card.svelte.ts';
import type { ComputedValues } from './computed-values.svelte.ts';
import { joinsOnWrite } from './join-on-write.ts';
import { noteMembership } from './memberships.svelte.ts';
import { orderMembers, orderViews } from './order.ts';
import type { LoadStatus, Workspace } from './workspace.svelte.ts';

export type { CardDrop } from './board-parts.ts';

export class BoardStore {
  readonly kind = 'board' as const;
  readonly workspace: Workspace;
  readonly boardId: string;

  get containerId(): string {
    return this.boardId;
  }
  get container(): Container | undefined {
    return this.board;
  }
  set container(board: Container | undefined) {
    this.board = board;
  }

  status = $state<LoadStatus>('idle');
  missing = $state(false);
  board = $state.raw<Container | undefined>(undefined);
  views = $state.raw<BoardView[]>([]);
  cards = $state.raw<CardSummary[]>([]);
  #members = $state.raw<ContainerMember[]>([]);
  /** Its members as read; whether the reader is one is told to the sidebar (`noteMembership`). */
  get members(): ContainerMember[] {
    return this.#members;
  }
  set members(members: ContainerMember[]) {
    this.#members = members;
    noteMembership(this.workspace, this.boardId, members);
  }
  permissions = $state.raw<MyContainerPermissions>({ ...READ_ONLY_PERMISSIONS });
  openCard = $state.raw<CardStore | undefined>(undefined);

  readonly orderedViews = $derived.by(() => orderViews(this.views, this.workspace.locale));
  readonly realCards = $derived.by(() => {
    const prefix = this.board?.cardIdPrefix ?? undefined;
    return this.cards
      .filter((card) => !card.fields.isTemplate)
      .map((card) => {
        const key = formatCardKey(prefix, card.number);
        if (key === card.cardKey) return card;
        if (key) return { ...card, cardKey: key };
        if (card.cardKey === undefined) return card;
        const { cardKey: _drop, ...rest } = card;
        return rest;
      });
  });
  readonly cardsById: ReadonlyMap<string, CardSummary> = $derived(
    // eslint-disable-next-line svelte/prefer-svelte-reactivity -- made anew from the cards, never mutated
    new Map(this.realCards.map((card) => [card.id, card])),
  );
  readonly hierarchy: HierarchyIndex<CardSummary> = $derived(buildHierarchyIndex(this.realCards));
  readonly statusProperty = $derived(statusPropertyOf(this.board?.cardProperties ?? []));

  readonly orderedMembers = $derived.by(() => {
    const nameOf = (id: string) => this.workspace.userName(id) ?? '';
    return orderMembers(this.members, nameOf, this.workspace.locale);
  });
  readonly people = $derived(
    this.orderedMembers.flatMap((member) => this.workspace.user(member.userId) ?? []),
  );

  readonly role = $derived<MemberRole>(
    roleOf(this.members.find((member) => member.userId === this.workspace.me?.id)),
  );
  readonly joinable = $derived(
    isBoardJoinable(this.status, this.board, this.role, this.permissions),
  );
  /** Server-provided role joining this open board would grant, when joinable. */
  readonly joinRole = $derived(this.permissions.joinRole);
  /** Joined by the reader's first write (`join-on-write.ts`): what they may do is a member's. */
  readonly joinsOnWrite = $derived.by(() => joinsOnWrite(this.joinable, this.permissions));
  /** What the reader may do: as joined where a write joins, else as read from the server. */
  readonly effectivePermissions = $derived.by<ContainerPermissions>(() =>
    effectiveBoardPermissions(this),
  );
  readonly canEdit = $derived(this.effectivePermissions.canEdit);
  readonly canManageProperties = $derived(this.effectivePermissions.canManageProperties);
  readonly canManageVisibility = $derived(this.effectivePermissions.canManageVisibility);
  readonly canManageRoles = $derived(this.effectivePermissions.canManageRoles);
  readonly canDelete = $derived(this.effectivePermissions.canDelete);
  readonly canShare = $derived(this.effectivePermissions.canShare);
  readonly canComment = $derived(this.effectivePermissions.canComment);
  readonly canManageOthersComments = $derived(this.effectivePermissions.canManageOthersComments);
  readonly canReadCommentHistory = $derived(this.role !== '' || this.joinable);

  canDeleteComment(target: CommentRightsTarget): boolean {
    return canDeleteBlockComment(target, this.effectivePermissions, this.workspace.me?.id);
  }
  canEditComment(target: CommentRightsTarget): boolean {
    return canEditBlockComment(target, this.effectivePermissions, this.workspace.me?.id);
  }

  visit = 0;
  evicted = false;
  joining = $state(false);
  revalidating = $state(false);
  readonly #runtime: BoardRuntime;

  constructor(workspace: Workspace, boardId: string) {
    this.workspace = workspace;
    this.boardId = boardId;
    this.#runtime = new BoardRuntime(this);
  }

  get previews(): CardPreviews {
    return this.#runtime.previews;
  }
  /** The values of its formulas and rollups, read while something holds them (`retain`). */
  get computed(): ComputedValues {
    return this.#runtime.computed;
  }
  load(): Promise<void> {
    return this.#runtime.load();
  }
  markEvicted(): void {
    this.#runtime.markEvicted();
  }
  isClosed(): boolean {
    return this.#runtime.isClosed();
  }
  join(): Promise<boolean> {
    return joinOpenBoard(this);
  }
  /** Sends `write`, once the reader has joined where it is their first write on an open board. */
  writeJoined<T>(write: () => Promise<T>): Promise<T> {
    return this.#runtime.writeJoined(write);
  }
  park(): void {
    this.#runtime.park();
  }
  resume(): Promise<void> {
    return this.#runtime.resume();
  }
  /** Reads the board, its views and its cards again, keeping what is being written. */
  refresh(): Promise<void> {
    return this.#runtime.refresh();
  }
  close(): void {
    this.#runtime.close();
  }

  view(viewId: string | undefined): BoardView | undefined {
    return this.views.find((view) => view.id === viewId);
  }
  card(cardId: string | undefined): CardSummary | undefined {
    return this.cards.find((card) => card.id === cardId);
  }
  filteredCardsOf(view: BoardView): Card[] {
    return filteredCardsOfBoardView(this, view);
  }
  narrowCards(filtered: readonly Card[], searchText: string): Card[] {
    return narrowBoardCards(this, filtered, searchText);
  }
  cardsOf(view: BoardView, searchText = ''): Card[] {
    return cardsOfBoardView(this, view, searchText);
  }
  groupingOf(view: BoardView): PropertyTemplate | undefined {
    return groupingPropertyOf(this.board?.cardProperties ?? [], view);
  }
  groupsOf(view: BoardView, cards: readonly Card[], noValueLabel: NoValueLabel): BoardGroups {
    return groupsOfView(this.board?.cardProperties ?? [], view, cards, noValueLabel);
  }

  deleting(blockId: string, cardId?: string): void {
    this.#runtime.deleting(blockId, cardId);
  }
  receiveCard(card: CardSummary): void {
    this.#runtime.receiveCard(card);
  }
  /** Takes in the cards of one answer, the board's cards changed once for all of them. */
  receiveCards(cards: readonly CardSummary[]): void {
    this.#runtime.receiveCards(cards);
  }
  inOneStep<T>(gesture: (groupId: string) => Promise<T>, placedAtOnce = false): Promise<T> {
    return this.workspace.undo.group(gesture, placedAtOnce);
  }

  changeCard(
    cardId: string,
    change: (card: CardSummary) => Card,
    description = 'changeCard',
    groupId?: string,
  ): Promise<void> {
    return changeBoardCard(this, this.#runtime.cardWrites, cardId, change, description, groupId);
  }

  /**
   * A write of `patch` on a card begins without its own writer (a change of several
   * cards, an undo): its place among the card's writes (`BlockWrites.begin`).
   */
  beginCardWrite(cardId: string, patch: CardPropertiesPatch): number {
    return this.#runtime.cardWrites.begin(cardId, patch);
  }

  /** That write stored `patch`: what it names is no longer kept from before it. */
  cardStored(cardId: string, patch: CardPropertiesPatch, order: number): void {
    this.#runtime.cardWrites.stored(cardId, patch, order);
  }

  /**
   * That write was refused with `error`: true where the card keeps it, the server
   * having not read it, to send it again by itself (`BlockWrites.refused`).
   */
  cardRefused(
    cardId: string,
    patch: CardPropertiesPatch,
    order: number,
    error: unknown,
    quiet: boolean,
  ): boolean {
    return this.#runtime.cardWrites.refused(cardId, patch, order, error, quiet);
  }

  /** Resolves once no write of one of `cardIds` alone is under way: what is read then is what it stored. */
  async settled(cardIds: Iterable<string>): Promise<void> {
    await Promise.all([...cardIds].map((cardId) => this.#runtime.cardWrites.settled(cardId)));
  }

  async setCardProperty(
    cardId: string,
    propertyId: string,
    value: PropertyValue | undefined,
    groupId?: string,
  ): Promise<void> {
    await this.changeCard(
      cardId,
      (card) => withCardProperty(card, propertyId, value),
      'changeProperty',
      groupId,
    );
  }

  async setCardTitle(cardId: string, title: string): Promise<void> {
    await this.changeCard(cardId, (card) => ({ ...card, title }), 'changeTitle');
  }

  async setCardIcon(cardId: string, icon: string): Promise<void> {
    await this.changeCard(
      cardId,
      (card) => ({ ...card, fields: { ...card.fields, icon } }),
      'changeIcon',
    );
  }

  createCard(draft: CardDraft, groupId?: string): Promise<CardSummary | undefined> {
    return createBoardCard(this, draft, groupId);
  }
  duplicateCard(cardId: string, asTemplate?: boolean): Promise<CardSummary | undefined> {
    return duplicateBoardCard(this, cardId, asTemplate);
  }
  deleteCards(cardIds: readonly string[]): Promise<void> {
    return deleteBoardCards(this, cardIds);
  }
  /** Drops cards; whether the server did it (`dropCardsOn`). */
  dropCards(drop: CardDrop): Promise<boolean> {
    return dropCardsOn(this, drop);
  }
  /** Whether the cards are shown where `drop`, not answered yet, puts them (`showsDrop`). */
  showsDrop(drop: CardDrop): boolean {
    return showsDrop(this, drop);
  }

  changeView(
    viewId: string,
    change: (view: BoardView) => BoardView,
    description = 'changeView',
    groupId?: string,
  ): Promise<void> {
    return changeBoardView(this, this.#runtime.viewWrites, viewId, change, description, groupId);
  }

  async setViewFields(
    viewId: string,
    fields: Partial<BoardView['fields']>,
    description = 'changeView',
    groupId?: string,
  ): Promise<void> {
    await this.changeView(
      viewId,
      (view) => ({ ...view, fields: { ...view.fields, ...fields } }),
      description,
      groupId,
    );
  }

  writeView(viewId: string, forward: BlockPatch, backward: BlockPatch): Promise<void> {
    return this.#runtime.viewWrites.write(viewId, forward, backward);
  }
  rereadViews(waitForId?: string): Promise<void> {
    return rereadBoardViews(this, this.#runtime.viewWrites, this.#runtime.isInactive, waitForId);
  }
  createView(draft: ViewDraft): Promise<BoardView | undefined> {
    return createBoardView(this, draft);
  }
  deleteView(viewId: string): Promise<void> {
    return deleteBoardView(this, viewId);
  }

  changeBoard(
    change: (board: Container) => Container,
    description = 'changeBoard',
    groupId?: string,
    onError?: (error: unknown) => void,
  ): Promise<void> {
    return changeBoardContainer(
      this,
      this.#runtime.boardWrites,
      change,
      description,
      groupId,
      onError,
    );
  }

  moveProperty(propertyId: string, step: -1 | 1, among?: readonly string[]): Promise<void> {
    return this.#runtime.moveProperty(propertyId, step, among);
  }
  async setOpen(open: boolean): Promise<void> {
    await this.changeBoard((board) => withVisibility(board, open), 'changeVisibility');
  }
  async setMinimumRole(role: ContainerRole): Promise<void> {
    await this.changeBoard((board) => ({ ...board, minimumRole: role }), 'changeMinimumRole');
  }
  addMember(userId: string, role: ContainerRole): Promise<void> {
    return this.#runtime.people.add(userId, role);
  }
  setMemberRole(userId: string, role: ContainerRole): Promise<void> {
    return this.#runtime.people.setRole(userId, role);
  }
  removeMember(userId: string): Promise<void> {
    return this.#runtime.people.remove(userId);
  }

  showCard(cardId: string): Promise<CardStore> {
    return this.#runtime.showCard(cardId);
  }
  closeCard(): void {
    this.#runtime.closeCard();
  }
}
