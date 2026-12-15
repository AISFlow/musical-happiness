/**
 * The reader's workspace: who they are, the people around them, the boards
 * they can see, their sidebar, the single `activeContainer` slot, and their
 * settings. One per app.
 */
import { setDisplaySettings } from '../display.svelte.ts';
import { DEFAULT_ACCOUNT_SETTINGS } from '../logic/account-settings.ts';
import { resolveRegional, type Regional } from '../logic/regional.ts';
import { UndoManager } from '../logic/undo.ts';
import type { Container } from '../logic/wire.ts';
import { setRegionalSettings } from '../regional.ts';

import type {
  AccountSettings,
  AccountSettingsPatch,
  Backend,
  BoardDraft,
  Category,
  Change,
  CopiedContainerOutput,
  CopyToWorkspaceInput,
  DownloadedFile,
  ImportFormat,
  ImportSummary,
  NoteGrouping,
  User,
  WorkspaceInfo,
} from './backend.ts';
import type { BoardStore } from './board.svelte.ts';
import type { CourseStore } from './course.svelte.ts';
import type { DiaryStore } from './diary.svelte.ts';
import { reactiveBrowserTimeZone } from './device-time-zone.svelte.ts';
import type { EmbeddedBoards } from './embedded-board.svelte.ts';
import { KeptSaves } from './kept-saves.svelte.ts';
import { noteMembership, readerOf } from './memberships.svelte.ts';
import { hiddenContainersOf, sidebarOf, type SidebarCategory } from './order.ts';
import { SidebarWrites } from './sidebar-writes.ts';
import { Transfers, type RunWatch } from './transfers.svelte.ts';
import { UserNames, type Learning } from './user-names.ts';
import type { WikiStore } from './wiki.svelte.ts';
import type { CacheLimits } from './workspace-caches.ts';
import { WorkspaceCategories } from './workspace-categories.ts';
import * as entry from './workspace-entry.ts';
import { WorkspaceSession } from './workspace-session.ts';
import {
  applyWorkspaceChange,
  buildChangeTarget,
  deleteWorkspaceContainer,
  exportContainerArchive,
  exportWorkspaceArchive,
  importWorkspaceArchive,
  runUndoAction,
  SettingsWrites,
  type WorkspaceChangeTarget,
} from './workspace-sync.ts';
import type {
  ActiveJournal,
  ActiveTrip,
  LoadStatus,
  Problem,
  ProblemAction,
} from './workspace-types.ts';
import { openOrResumeBoard } from './workspace-visit.ts';

/** The board store's class, once the first board fetched it (`Workspace.openBoard`). */
let boardStore: typeof BoardStore | undefined;

export type { ActiveJournal, ActiveTrip, LoadStatus, Problem, ProblemAction };
export type ActiveContainer =
  BoardStore | WikiStore | CourseStore | DiaryStore | ActiveTrip | ActiveJournal;
interface WorkspaceOptions {
  backend: Backend;
  locale: () => string;
  lastWorkspace?: (userId: string) => string | undefined;
  goneUserName?: () => string;
  cacheLimits?: CacheLimits;
}

export class Workspace {
  readonly backend: Backend;
  readonly #locale: () => string;
  readonly #lastWorkspace: ((userId: string) => string | undefined) | undefined;

  status = $state<LoadStatus>('idle');
  me = $state.raw<User | undefined>(undefined);
  workspaces = $state.raw<WorkspaceInfo[]>([]);
  info = $state.raw<WorkspaceInfo | undefined>(undefined);
  closed = $state.raw<WorkspaceInfo | undefined>(undefined);
  entered = $state<entry.EnterStatus>('none');
  asked = $state<string | undefined>(undefined);
  showing = false;
  users = $state.raw<User[]>([]);
  workspaceUsers = $state.raw<User[]>([]);
  containers = $state.raw<Container[]>([]);
  categories = $state.raw<Category[]>([]);
  /** True once `categories` reflects a server/WS read for the current visit (false on cached snapshot or rollback). */
  categoriesServerConfirmed = $state(false);
  /** In-flight optimistic `deleteCategory` requests for the current visit. */
  pendingCategoryDeletes = $state(0);
  settings = $state.raw<AccountSettings>(DEFAULT_ACCOUNT_SETTINGS);
  /** Server-configured default retention (from `/api/v1/client-config`), used when plans are off. */
  defaultTrashRetentionDays = $state(30);
  problems = $state.raw<Problem[]>([]);

  board = $state.raw<BoardStore | undefined>(undefined);
  /** The boards the board views of the bodies show, once one is (`embeddedBoards`). */
  embeddedBoards: EmbeddedBoards | undefined;
  activeContainer = $state.raw<ActiveContainer | undefined>(undefined);

  readonly undo = new UndoManager();
  /** The saves the server did not read, kept and sent again until stored, as the reader. */
  readonly keptSaves = new KeptSaves(
    (error) => {
      this.report('save', error);
    },
    { account: () => this.me?.id },
  );
  canUndo = $state(false);
  canRedo = $state(false);
  undoBusy = $state(false);

  readonly sidebar = $derived<SidebarCategory[]>(
    sidebarOf(this.categories, this.containers, this.locale, readerOf(this)),
  );
  /** True only when `categories` came from a confirmed server/WS read with no category delete in flight. */
  readonly categoriesConfirmed = $derived(
    this.categoriesServerConfirmed && this.pendingCategoryDeletes === 0,
  );
  readonly hiddenContainers = $derived<Container[]>(
    hiddenContainersOf(this.categories, this.containers, this.sidebar, this.locale),
  );
  readonly regional = $derived<Regional>(
    resolveRegional(this.settings, this.locale, reactiveBrowserTimeZone()),
  );
  /** Active organization's resolved trash retention in days (`null` = indefinite). */
  readonly trashRetentionDays = $derived<number | null>(
    this.info?.trashRetentionDays !== undefined
      ? this.info.trashRetentionDays
      : this.defaultTrashRetentionDays,
  );
  /**
   * Whether the organization has the secret accounting data module on (`WorkspaceInfo`),
   * as the workspaces were last listed: the operator's switch shows once they are again.
   */
  readonly secretAccountingEnabled = $derived.by(() => {
    const id = this.info?.id;
    const listed = id === undefined ? undefined : this.workspaces.find((one) => one.id === id);
    return (listed ?? this.info)?.secretAccountingEnabled === true;
  });
  readonly #usersById = $derived<Record<string, User | undefined>>(
    Object.fromEntries(this.users.map((user) => [user.id, user])),
  );

  readonly #userNames: UserNames;
  readonly transfers = new Transfers(this);
  readonly #sidebarWrites: SidebarWrites;
  readonly #settingsWrites: SettingsWrites;
  readonly #categoryOps: WorkspaceCategories;
  readonly #session: WorkspaceSession;
  readonly #changeTarget: WorkspaceChangeTarget<BoardStore>;

  constructor(options: WorkspaceOptions) {
    this.backend = options.backend;
    this.#locale = options.locale;
    this.#lastWorkspace = options.lastWorkspace;
    this.#userNames = new UserNames(this, options.goneUserName);
    this.#sidebarWrites = new SidebarWrites(() => void this.#refresh());
    this.#settingsWrites = new SettingsWrites(
      this.backend,
      () => this.settings,
      this.#applySettings.bind(this),
      this.report.bind(this),
    );
    this.#categoryOps = new WorkspaceCategories(
      this,
      this.#sidebarWrites,
      () => void this.#refresh(),
    );
    this.#session = new WorkspaceSession(
      this,
      options.cacheLimits,
      this.#sidebarWrites,
      this.#takeSettings.bind(this),
      this.#apply.bind(this),
    );
    this.#session.onClose(() => {
      this.#settingsWrites.reset();
    });
    this.#changeTarget = buildChangeTarget(
      this,
      this.#session.caches,
      this.#sidebarWrites,
      this.#userNames,
      this.#takeSettings.bind(this),
      this.#session.clearCacheable,
      () => void this.#refresh(),
    );
    this.undo.onStateDidChange = () => {
      [this.canUndo, this.canRedo, this.undoBusy] = [
        this.undo.canUndo,
        this.undo.canRedo,
        this.undo.busy,
      ];
    };
  }

  get locale(): string {
    return this.#locale();
  }
  user(userId: string): User | undefined {
    return this.#usersById[userId];
  }
  userName(userId: string): string | undefined {
    const u = this.#usersById[userId] ?? (userId === this.me?.id ? this.me : undefined);
    return u && this.#userNames.nameOf(u);
  }
  onClose(dispose: () => void): () => void {
    return this.#session.onClose(dispose);
  }
  activateContainer(
    store: WikiStore | CourseStore | DiaryStore | ActiveTrip | ActiveJournal,
  ): () => void {
    this.closeBoard();
    this.activeContainer = store;
    return () => {
      if (this.activeContainer === store) this.activeContainer = undefined;
    };
  }

  load(
    workspaceId?: string,
    leaves?: (settings: AccountSettings) => boolean,
    preferred?: () => string | undefined,
  ): Promise<void> {
    this.#settingsWrites.reset();
    return this.#session.load(workspaceId, leaves, preferred);
  }
  firstChoice(): string | undefined {
    return entry.firstChoiceOf(this.workspaces, this.me && this.#lastWorkspace?.(this.me.id));
  }
  enter(workspaceId: string, again = false): Promise<void> {
    return this.#session.enter(workspaceId, again);
  }
  reloadWorkspaces(): Promise<void> {
    return this.#session.reloadWorkspaces();
  }
  /** Reads the containers again, failing with why they could not be read. */
  refreshContainers(): Promise<void> {
    return this.#session.refreshOrFail();
  }
  close(): void {
    this.#session.close();
  }

  #applySettings(settings: AccountSettings): void {
    this.settings = settings;
    setRegionalSettings(settings);
    setDisplaySettings(settings);
  }
  #takeSettings(settings: AccountSettings): void {
    this.#settingsWrites.takeServer(settings);
  }
  #apply(change: Change): void {
    applyWorkspaceChange(this.#changeTarget, change);
  }
  #refresh(): Promise<void> {
    return this.#session.refresh();
  }

  report(action: ProblemAction, error: unknown): void {
    this.#session.report(action, error);
  }
  ends(error: unknown, reading = false): boolean {
    return this.#session.ends(error, reading);
  }
  dismissProblem(id: number): void {
    this.problems = this.problems.filter((problem) => problem.id !== id);
  }
  async learnUsers(userIds: readonly string[], learning: Learning = {}): Promise<void> {
    await this.#userNames.learn(userIds, learning);
  }
  searchUsers(query: string): Promise<User[]> {
    return this.#userNames.search(query);
  }
  changeSettings(patch: AccountSettingsPatch): Promise<void> {
    return this.#settingsWrites.change(patch);
  }
  /**
   * The board, opened, or the one kept resumed. Its store's class is imported, not named
   * here: the pages before sign-in load this module, and so would load the class (the
   * shell has it already, through `here.ts`). A board asked for before the class is here
   * opens only if nothing was asked of the boards since (another board, the board closed,
   * another container shown, the workspace left or closed): undefined if something was.
   */
  async openBoard(boardId: string): Promise<BoardStore | undefined> {
    const turn = this.#session.askBoard();
    const Board = (boardStore ??= (await import('./board.svelte.ts')).BoardStore);
    if (!this.#session.stillAsked(turn)) return undefined;
    return openOrResumeBoard(this, this.#session.caches, boardId, () => new Board(this, boardId));
  }
  closeBoard(): void {
    this.#session.closeBoard();
  }

  evictWorkspace(workspaceId: string): void {
    this.#session.evictWorkspace(workspaceId);
  }
  evictOrg(orgId: string): void {
    this.#session.evictOrg(orgId);
  }
  evictContainer(containerId: string): void {
    this.#session.evictContainer(containerId);
  }
  pruneWorkspaces(): void {
    this.#session.pruneWorkspaces();
  }
  rememberedWikiPage(wikiId: string): string | undefined {
    return this.#session.rememberedWikiPage(wikiId);
  }
  rememberWikiPage(wikiId: string, pageId: string): void {
    this.#session.rememberWikiPage(wikiId, pageId);
  }
  forgetWikiPage(wikiId: string, pageId?: string): void {
    this.#session.forgetWikiPage(wikiId, pageId);
  }

  createBoard(d: BoardDraft, viewTitle = '', status = 'Status'): Promise<Container | undefined> {
    return entry.createBoardOf(this, d, viewTitle, status);
  }
  searchBoards(query: string): Promise<Container[]> {
    return entry.searchBoardsOf(this, query);
  }
  templates(): Promise<Container[]> {
    return entry.templatesOf(this);
  }
  receiveContainer(container: Container): void {
    this.#apply({ kind: 'container', container });
  }
  duplicateContainer(containerId: string): Promise<Container | undefined> {
    return entry.duplicateContainerOf(this, containerId, false);
  }
  createTemplateFromBoard(boardId: string): Promise<Container | undefined> {
    return entry.duplicateContainerOf(this, boardId, true);
  }
  copyContainerToWorkspace(id: string, req: CopyToWorkspaceInput): Promise<CopiedContainerOutput> {
    return entry.copyContainerToWorkspaceOf(this, id, req);
  }
  onboard(): Promise<string | undefined> {
    return entry.onboardOf(this);
  }
  exportContainer(containerId: string): Promise<DownloadedFile | undefined> {
    return exportContainerArchive(this.transfers, this.backend, this.containers, containerId);
  }
  exportWorkspace(): Promise<DownloadedFile | undefined> {
    return exportWorkspaceArchive(this.transfers, this.backend, this.info);
  }
  importArchive(
    file: File,
    format: ImportFormat = 'fvoci',
    into: { boardId?: string; grouping?: NoteGrouping } = {},
    watch: RunWatch<ImportSummary> = {},
  ): Promise<ImportSummary | undefined> {
    return importWorkspaceArchive(
      this.transfers,
      this.backend,
      this.#session.caches,
      () => this.info,
      () => this.#refresh(),
      file,
      format,
      into,
      watch,
    );
  }
  /** Imports a Day One export into a diary as a transfer, followed as `watch` says. */
  importDiaryDayOne(
    diaryId: string,
    file: File,
    watch: RunWatch<ImportSummary> = {},
  ): Promise<ImportSummary | undefined> {
    const workspace = this.info;
    if (!workspace || !this.backend.importDiaryDayOne) return Promise.resolve(undefined);
    return this.transfers.run(
      'import',
      `dayone ${diaryId} ${file.name} ${file.size} ${file.lastModified}`,
      file.name,
      (options) => {
        if (!this.backend.importDiaryDayOne) throw new Error('missing diary importer');
        return this.backend.importDiaryDayOne(workspace.id, diaryId, file, options);
      },
      watch,
    );
  }
  deleteContainer(containerId: string): Promise<void> {
    return deleteWorkspaceContainer(
      this.undo,
      this.backend,
      this.#apply.bind(this),
      this.restoreContainer.bind(this),
      this.report.bind(this),
      containerId,
    );
  }
  /**
   * Ends the reader's own membership of a board or wiki, and reads the sidebar again: a
   * private one goes from it, an open one waits there to be joined. What refused it is
   * thrown, for the screen that asked to say.
   */
  async leaveContainer(containerId: string): Promise<void> {
    await this.backend.leaveContainer(containerId);
    noteMembership(this, containerId, []);
    this.evictContainer(containerId);
    await this.#refresh();
  }
  async restoreContainer(containerId: string): Promise<void> {
    const container = await this.backend.restoreContainer(containerId);
    await this.#refresh();
    this.#apply({ kind: 'container', container });
  }
  createCategory(name: string): Promise<void> {
    return this.#categoryOps.create(name);
  }
  renameCategory(id: string, name: string): Promise<void> {
    return this.#categoryOps.rename(id, name);
  }
  deleteCategory(id: string): Promise<void> {
    return this.#categoryOps.remove(id);
  }
  reorderCategories(ids: readonly string[]): Promise<void> {
    return this.#categoryOps.reorder(ids);
  }
  moveContainer(containerId: string, categoryId: string, index: number): Promise<void> {
    return this.#categoryOps.moveContainer(containerId, categoryId, index);
  }
  hideContainer(containerId: string): Promise<void> {
    return this.#categoryOps.hideContainer(containerId);
  }
  unhideContainer(containerId: string): Promise<void> {
    return this.#categoryOps.unhideContainer(containerId);
  }
  undoLast(): Promise<void> {
    return runUndoAction(() => this.undo.undo(), this.report.bind(this));
  }
  redoLast(): Promise<void> {
    return runUndoAction(() => this.undo.redo(), this.report.bind(this));
  }
}
