/**
 * In-memory backend matching the server contract for tests and standalone mode.
 * Lists are scrambled (`scramble`) so screens cannot rely on backend order.
 * Helpers for tests: `as`, `failNext`, `latency`.
 */
import type { FileDetails } from '../../editor/files.ts';
import type { AccountPatch } from '../../logic/person-names.ts';
import type { BoardView, Container, ContainerMember, ContainerPatch } from '../../logic/wire.ts';
import type { Assistant } from '../assistant.ts';
import type { InlineCommentsApi } from '../inline-comments-types.ts';
import type { WorkspaceGraphs } from '../graph-types.ts';
import type { PublicSite } from '../public-site.ts';
import type {
  AccountSettings,
  AccountSettingsPatch,
  AccountToday,
  Backend,
  BoardDraft,
  BodyDoc,
  BodyDocHears,
  Category,
  CategoryDraft,
  CategoryPatch,
  ChangeListener,
  ContainerPermissions,
  ContainerRole,
  CopiedContainerOutput,
  CopyToWorkspaceInput,
  DavTrashScope,
  DeletedDavItem,
  DeletedItem,
  DownloadedFile,
  DownloadOptions,
  EmptyTrashResult,
  FeedbackSubmissionRequest,
  FeedbackSubmitted,
  ImportOptions,
  ImportSummary,
  Journals,
  Paging,
  PublicLink,
  PublicLinkChange,
  UploadedFile,
  UploadOptions,
  User,
  UserOrganization,
  ViewDraft,
  WorkspaceInfo,
  WorkspaceToday,
} from '../backend.ts';

import { changeName, keepSettings, settingsOf } from './account.ts';
import { MemoryAssistant } from './assistant.ts';
import { MemoryBoardBackend, type MemoryMethodName } from './backend-board.ts';
import * as boardAuth from './board-authority.ts';
import { openMemoryRoom } from './bodies.ts';
import { MemoryBodyVersions } from './body-versions.ts';
import { MemoryCardActivity } from './card-activity.ts';
import { MemoryCategories } from './categories.ts';
import { memberFileUrl, memoryPermissionsOf } from './container-access.ts';
import * as containerOps from './container-ops.ts';
import { MemoryContentSearch } from './content-search.ts';
import { MemoryCourses } from './courses.ts';
import { MemoryDiaries } from './diaries.ts';
import { MemoryFavorites } from './favorites.ts';
import { MemoryFileVersions } from './file-versions.ts';
import { fileDetailsOf, readableBlob, storeUpload } from './files.ts';
import { MemoryMarkdowns } from './markdowns.ts';
import { MemoryNotifications } from './notifications.ts';
import { MemoryPresence } from './presence.ts';
import { MemoryPrivacy } from './privacy.ts';
import { memoryPublicSite, setMemoryPublicSite } from './public-sites.ts';
import { MemoryReactions } from './reactions.ts';
import { MemoryReferences } from './references.ts';
import { fail } from './refuse.ts';
import { storeScreenState } from './screen-state.ts';
import { searchBoardsOf } from './search.ts';
import { visibleTemplates } from './seed-templates.ts';
import { copy, LIMITS, memberOf } from './shapes.ts';
import * as spaces from './spaces.ts';
import { MemoryTime } from './time.ts';
import {
  deletedContainersOf,
  deletedDavNodesOf,
  emptyWorkspaceTrashInWorld,
  purgeDeletedContainerInWorld,
  removeDeletedDavNodeInWorld,
} from './trash.ts';
import { MemoryWatches } from './unit-watch.ts';
import { usersAmong, usersMatching, usersNamed } from './users.ts';
import { MemorySpreadsheetImports } from './spreadsheet-import.ts';
import { MemoryWikis } from './wikis.ts';
import type { World } from './world.ts';
import { MemoryKnowledge } from './knowledge.ts';
import type { Trips } from '../trip-types.ts';
import type { StarterTemplates, WikiRevisions } from '../wiki-revisions-types.ts';
import type { FsrsApi } from '../fsrs-types.ts';
import type { PageAppearancesApi } from '../appearance-types.ts';
import type { RoutinesApi } from '../routine-types.ts';
import type { MigrationHubApi } from '../migration-types.ts';
import type { SyncedBlocks } from '../synced-block-types.ts';

export { LIMITS, memberOf };

export class MemoryBackend extends MemoryBoardBackend implements Backend {
  readonly presence: MemoryPresence;
  readonly wiki = new MemoryWikis(this);
  readonly diary = new MemoryDiaries(this);
  readonly course = new MemoryCourses(this);
  readonly bodyVersions: MemoryBodyVersions;
  readonly cardActivity = new MemoryCardActivity(this, () => this.gate('cardActivity'));
  readonly search: MemoryContentSearch;
  readonly references = new MemoryReferences(this, () => this.gate('references'));
  readonly fileVersions = new MemoryFileVersions(this, () => this.gate('fileVersions'));
  readonly notifications = new MemoryNotifications(this, () => this.gate('notifications'));
  readonly watches = new MemoryWatches(this, () => this.gate('watches'));
  readonly favorites = new MemoryFavorites(this, () => this.gate('favorites'));
  #trips: Promise<Trips> | undefined;
  /** Built on demand (`trips.ts`), with the screen of a trip. */
  readonly trips = (): Promise<Trips> =>
    (this.#trips ??= import('./trips.ts').then(
      ({ MemoryTrips }) => new MemoryTrips(this.world, this.userId, () => this.gate('trips')),
    ));
  #wikiRevisions: Promise<WikiRevisions> | undefined;
  readonly wikiRevisions = (): Promise<WikiRevisions> =>
    (this.#wikiRevisions ??= import('./wiki-revisions.ts').then(
      ({ MemoryWikiRevisions }) => new MemoryWikiRevisions(this.world, this.userId),
    ));
  #journals: Promise<Journals> | undefined;
  readonly journals = (): Promise<Journals> =>
    (this.#journals ??= import('./journals.ts').then(
      ({ MemoryJournals }) =>
        new MemoryJournals(this.world, this.userId, () => this.gate('journals')),
    ));
  readonly journalRevisions = (): Promise<WikiRevisions> => this.wikiRevisions();
  #starterTemplates: Promise<StarterTemplates> | undefined;
  readonly starterTemplates = (): Promise<StarterTemplates> =>
    (this.#starterTemplates ??= import('./wiki-revisions.ts').then(
      ({ MemoryStarterTemplates }) => new MemoryStarterTemplates(this.world, this.userId),
    ));
  #inlineComments: Promise<InlineCommentsApi> | undefined;
  /** Built on demand (`inline-comments.ts`), with the inline review rail. */
  readonly inlineComments = (): Promise<InlineCommentsApi> =>
    (this.#inlineComments ??= import('./inline-comments.ts').then(
      ({ MemoryInlineComments }) => new MemoryInlineComments(this.world, this.userId),
    ));
  #fsrs: Promise<FsrsApi> | undefined;
  /** Built on demand (`fsrs.ts`), with the personal FSRS flashcards UI. */
  readonly fsrs = (): Promise<FsrsApi> =>
    (this.#fsrs ??= import('./fsrs.ts').then(
      ({ MemoryFsrs }) => new MemoryFsrs(this.world, this.userId, () => this.gate('fsrs')),
    ));
  #pageAppearances: Promise<PageAppearancesApi> | undefined;
  /** Built on demand (`appearances.ts`), with page banners and `/북마크` preview cards. */
  readonly pageAppearances = (): Promise<PageAppearancesApi> =>
    (this.#pageAppearances ??= import('./appearances.ts').then(
      ({ MemoryPageAppearances }) =>
        new MemoryPageAppearances(this.world, this.userId, () => this.gate('pageAppearances')),
    ));
  #routines: Promise<RoutinesApi> | undefined;
  /** Built on demand (`routines.ts`), with the routines page or Today's strip. */
  readonly routines = (): Promise<RoutinesApi> =>
    (this.#routines ??= import('./routines.ts').then(
      ({ MemoryRoutines }) =>
        new MemoryRoutines(this.world, this.userId, () => this.gate('routines')),
    ));
  #migrations: Promise<MigrationHubApi> | undefined;
  /** Built on demand (`migrations.ts`), when `/w/{workspaceId}/migrate` is opened. */
  readonly migrations = (): Promise<MigrationHubApi> =>
    (this.#migrations ??= import('./migrations.ts').then(
      ({ MemoryMigrations }) =>
        new MemoryMigrations(this.world, this.userId, (wsId) => this.users(wsId)),
    ));
  #syncedBlocks: Promise<SyncedBlocks> | undefined;
  /** Built on demand (`synced-blocks.ts`), with bi-directional synced blocks. */
  readonly syncedBlocks = (): Promise<SyncedBlocks> =>
    (this.#syncedBlocks ??= import('./synced-blocks.ts').then(
      ({ MemorySyncedBlocks }) =>
        new MemorySyncedBlocks(this.world, this.userId, () => this.gate('syncedBlocks')),
    ));
  /** Built on demand (`graph.ts`): the screen of a graph is seldom opened. */
  readonly graph: WorkspaceGraphs = {
    read: async (workspaceId, query) => {
      await this.gate('graph');
      const { memoryGraph } = await import('./graph.ts');
      return memoryGraph(this.world, this.userId, workspaceId, query);
    },
  };
  readonly markdown = new MemoryMarkdowns(this, (signal) => this.gate('markdown', signal));
  /** What pages say of each other (`knowledge.ts`); no ZIP of a vault is written here. */
  readonly knowledge = new MemoryKnowledge({
    world: this.world,
    userId: this.userId,
    wiki: this.wiki,
    createCard: (boardId, draft) => this.createCard(boardId, draft),
    gate: () => this.gate('knowledge'),
  });
  readonly reactions = new MemoryReactions(this, () => this.gate('reactions'));
  readonly time = new MemoryTime(this, () => this.gate('time'));
  readonly spreadsheets = new MemorySpreadsheetImports(this, () => this.gate('spreadsheets'));
  readonly privacy: MemoryPrivacy;
  readonly #assistant: MemoryAssistant;
  readonly #categories = new MemoryCategories(this, (method, workspaceId) =>
    this.gateWorkspace(method, workspaceId),
  );

  constructor(world: World, userId: string) {
    super(world, userId);
    this.presence = new MemoryPresence(world, userId);
    this.bodyVersions = new MemoryBodyVersions(world, userId, () => this.gate('bodyVersions'));
    this.search = new MemoryContentSearch(world, userId, () => this.gate('search'));
    this.privacy = new MemoryPrivacy(world, userId, () => this.gate('privacy'));
    this.#assistant = new MemoryAssistant(world, userId);
  }

  /** Absent in memory by default (`world.aiEnabled === false`): nothing is sent anywhere. */
  get assistant(): Assistant | undefined {
    return this.world.aiEnabled ? this.#assistant : undefined;
  }

  as(userId: string): MemoryBackend {
    if (!this.world.users.has(userId)) throw new Error(`no user ${userId}`);
    return new MemoryBackend(this.world, userId);
  }

  async me(): Promise<User> {
    await this.gate('me');
    return copy(this.world.users.get(this.userId) ?? fail(401, 'no session'));
  }
  async patchMe(patch: AccountPatch): Promise<User> {
    await this.gate('patchMe');
    return copy(changeName(this.world, this.userId, patch));
  }
  async confirmPassword(password: string): Promise<void> {
    await this.gate('confirmPassword');
    spaces.confirmPassword(this.world, this.userId, password);
  }
  async workspaces(): Promise<WorkspaceInfo[]> {
    await this.gate('workspaces');
    this.#checkNotSuspended();
    return spaces.workspacesOf(this.world, this.userId);
  }
  async organizations(): Promise<UserOrganization[]> {
    await this.gate('organizations');
    return spaces.organizationsOf(this.world, this.userId);
  }
  async users(workspaceId: string): Promise<User[]> {
    await this.gateWorkspace('users', workspaceId);
    return usersAmong(this.world, spaces.workersOf(this.world, workspaceId));
  }
  async usersById(workspaceId: string, userIds: string[]): Promise<User[]> {
    await this.gateWorkspace('usersById', workspaceId);
    return usersNamed(this.world, this.userId, workspaceId, userIds);
  }
  async searchUsers(workspaceId: string, query: string): Promise<User[]> {
    await this.gate('searchUsers');
    return usersMatching(await this.users(workspaceId), query);
  }
  async settings(): Promise<AccountSettings> {
    await this.gate('settings');
    this.#checkNotSuspended();
    return copy(settingsOf(this.world, this.userId));
  }
  #checkNotSuspended(): void {
    const user = this.world.users.get(this.userId);
    if (user?.processingSuspendedAt !== undefined) {
      fail(403, 'processing is suspended for this account', { reason: 'processing_suspended' });
    }
  }
  async patchSettings(patch: AccountSettingsPatch): Promise<AccountSettings> {
    await this.gate('patchSettings');
    return copy(keepSettings(this.world, this.userId, patch));
  }
  async screenState(): Promise<Record<string, string>> {
    await this.gate('screenState');
    return { ...this.world.screenState.get(this.userId) };
  }
  async patchScreenState(updated: Record<string, string>, deleted: string[] = []): Promise<void> {
    await this.gate('patchScreenState');
    storeScreenState(this.world, this.userId, updated, deleted);
  }
  async boards(workspaceId: string): Promise<Container[]> {
    return this.#listed('boards', workspaceId);
  }
  /** The trips the reader reads, with the boards: none of the code of a trip (`trips.ts`) for it. */
  async tripList(workspaceId: string): Promise<Container[]> {
    return this.#listed('tripList', workspaceId, 'trip');
  }
  async journalList(workspaceId: string): Promise<Container[]> {
    return this.#listed('journalList', workspaceId, 'journal');
  }
  /** The containers of `kind` (boards unless said) of the workspace the reader reads. */
  async #listed(method: MemoryMethodName, workspaceId: string, kind?: 'trip' | 'journal') {
    await this.gate(method);
    this.#checkNotSuspended();
    spaces.checkWorkspace(this.world, this.userId, workspaceId);
    return containerOps.boardsOfMemoryWorkspace(this, workspaceId, kind);
  }
  async trashRetentionDays(): Promise<number> {
    await this.gate('trashRetentionDays');
    return 30;
  }
  async myPermissions(id: string): Promise<ContainerPermissions> {
    await this.gate('myPermissions');
    return memoryPermissionsOf(this.world, this.userId, id);
  }
  async copyContainerToWorkspace(
    id: string,
    req: CopyToWorkspaceInput,
  ): Promise<CopiedContainerOutput> {
    await this.gate('copyContainerToWorkspace');
    return containerOps.copyMemoryContainerToWorkspace(this, id, req);
  }
  async accountToday(): Promise<AccountToday> {
    await this.gate('accountToday');
    return boardAuth.memoryAccountToday(this);
  }
  async workspaceToday(workspaceId: string): Promise<WorkspaceToday> {
    await this.gateWorkspace('workspaceToday', workspaceId);
    return boardAuth.memoryWorkspaceToday(this, workspaceId);
  }
  async container(id: string): Promise<Container> {
    await this.gate('container');
    return copy(containerOps.containerInWorld(this.world, id));
  }
  async createBoard(
    w: string,
    d: BoardDraft,
    v: ViewDraft,
  ): Promise<{ board: Container; view: BoardView }> {
    await this.gateWorkspace('createBoard', w);
    return containerOps.createMemoryBoard(this, w, d, v);
  }
  async patchContainer(id: string, patch: ContainerPatch): Promise<Container> {
    await this.gate('patchContainer');
    return containerOps.patchMemoryContainer(this, id, patch);
  }
  async reorderCardProperties(boardId: string, propertyIds: string[]): Promise<string[]> {
    await this.gate('reorderCardProperties');
    return containerOps.reorderMemoryCardProperties(this, boardId, propertyIds);
  }
  async deleteContainer(id: string): Promise<void> {
    await this.gate('deleteContainer');
    containerOps.deleteMemoryContainer(this, id);
  }
  async restoreContainer(id: string): Promise<Container> {
    await this.gate('restoreContainer');
    return containerOps.restoreMemoryContainer(this, id);
  }
  async deletedContainers(workspaceId: string, paging?: Paging): Promise<DeletedItem[]> {
    await this.gateWorkspace('deletedContainers', workspaceId);
    return deletedContainersOf(this.world, this.userId, workspaceId, paging);
  }
  async purgeDeletedContainer(workspaceId: string, containerId: string): Promise<void> {
    await this.gateWorkspace('purgeDeletedContainer', workspaceId);
    purgeDeletedContainerInWorld(this.world, this.userId, workspaceId, containerId);
  }
  async emptyWorkspaceTrash(workspaceId: string): Promise<EmptyTrashResult> {
    await this.gateWorkspace('emptyWorkspaceTrash', workspaceId);
    return emptyWorkspaceTrashInWorld(this.world, this.userId, workspaceId);
  }
  async deletedDavNodes(
    workspaceId: string,
    scope: DavTrashScope,
    paging?: Paging,
  ): Promise<DeletedDavItem[]> {
    await this.gateWorkspace('deletedDavNodes', workspaceId);
    return deletedDavNodesOf(this.world, this.userId, workspaceId, scope, paging);
  }
  async restoreDeletedDavNode(
    workspaceId: string,
    nodeId: string,
    scope: DavTrashScope,
  ): Promise<void> {
    await this.gateWorkspace('restoreDeletedDavNode', workspaceId);
    removeDeletedDavNodeInWorld(this.world, this.userId, workspaceId, scope, nodeId);
  }
  async purgeDeletedDavNode(
    workspaceId: string,
    nodeId: string,
    scope: DavTrashScope,
  ): Promise<void> {
    await this.gateWorkspace('purgeDeletedDavNode', workspaceId);
    removeDeletedDavNodeInWorld(this.world, this.userId, workspaceId, scope, nodeId);
  }
  async submitFeedback(request: FeedbackSubmissionRequest): Promise<FeedbackSubmitted> {
    await this.gate('submitFeedback');
    const createdAt = this.world.now();
    const id = this.world.newId();
    this.world.feedbackSubmissions.push({
      id,
      userId: this.userId,
      category: request.category,
      summary: request.summary.trim(),
      message: request.message.trim(),
      contactEmail: request.contactEmail?.trim() ?? '',
      createdAt,
    });
    return { id, createdAt };
  }
  async searchBoards(workspaceId: string, query: string): Promise<Container[]> {
    await this.gateWorkspace('searchBoards', workspaceId);
    return searchBoardsOf(this.world, this.userId, workspaceId, query);
  }
  async templates(workspaceId: string): Promise<Container[]> {
    await this.gateWorkspace('templates', workspaceId);
    return visibleTemplates(this.world, this.userId, workspaceId).map(copy);
  }
  async duplicateContainer(id: string, asTemplate: boolean, to: string): Promise<Container> {
    await this.gateWorkspace('duplicateContainer', to);
    return containerOps.duplicateMemoryContainer(this, id, asTemplate, to);
  }
  async onboard(workspaceId: string): Promise<string> {
    await this.gateWorkspace('onboard', workspaceId);
    return containerOps.onboardMemoryWorkspace(this, workspaceId);
  }

  async exportContainer(id: string, options?: DownloadOptions): Promise<DownloadedFile> {
    await this.gate('exportContainer', options?.signal);
    return containerOps.exportMemoryContainer(this, id, options);
  }
  async exportWorkspace(workspaceId: string, options?: DownloadOptions): Promise<DownloadedFile> {
    await this.gate('exportWorkspace', options?.signal);
    return containerOps.exportMemoryWorkspace(this, workspaceId, options);
  }
  async importArchive(w: string, file: File, options?: ImportOptions): Promise<ImportSummary> {
    await this.gate('importArchive', options?.signal);
    return containerOps.importMemoryArchive(this, w, file, options);
  }

  async joinContainer(id: string): Promise<ContainerMember> {
    await this.gate('joinContainer');
    return containerOps.joinMemoryContainer(this, id);
  }
  async members(id: string): Promise<ContainerMember[]> {
    await this.gate('members');
    return containerOps.memoryMembers(this, id);
  }
  async addMember(id: string, userId: string, role: ContainerRole): Promise<ContainerMember> {
    await this.gate('addMember');
    return containerOps.addMemoryMember(this, id, userId, role);
  }
  async setMemberRole(id: string, userId: string, role: ContainerRole): Promise<ContainerMember> {
    await this.gate('setMemberRole');
    return containerOps.setMemoryMemberRole(this, id, userId, role);
  }
  async removeMember(id: string, userId: string): Promise<void> {
    await this.gate('removeMember');
    containerOps.removeMemoryMember(this, id, userId);
  }
  async publicLink(id: string): Promise<PublicLink> {
    await this.gate('publicLink');
    return containerOps.memoryPublicLink(this, id);
  }
  async setPublicLink(id: string, change: PublicLinkChange): Promise<PublicLink> {
    await this.gate('setPublicLink');
    return containerOps.setMemoryPublicLink(this, id, change);
  }
  async publicSite(id: string): Promise<PublicSite> {
    await this.gate('publicSite');
    return memoryPublicSite(this, id);
  }
  async setPublicSite(id: string, site: PublicSite): Promise<PublicSite> {
    await this.gate('setPublicSite');
    return setMemoryPublicSite(this, id, site);
  }

  categories(workspaceId: string): Promise<Category[]> {
    return this.#categories.categories(workspaceId);
  }
  createCategory(workspaceId: string, draft: CategoryDraft): Promise<Category> {
    return this.#categories.createCategory(workspaceId, draft);
  }
  patchCategory(workspaceId: string, categoryId: string, patch: CategoryPatch): Promise<Category> {
    return this.#categories.patchCategory(workspaceId, categoryId, patch);
  }
  deleteCategory(workspaceId: string, categoryId: string): Promise<void> {
    return this.#categories.deleteCategory(workspaceId, categoryId);
  }
  reorderCategories(workspaceId: string, categoryIds: string[]): Promise<void> {
    return this.#categories.reorderCategories(workspaceId, categoryIds);
  }
  moveContainerToCategory(w: string, id: string, c: string, index: number): Promise<void> {
    return this.#categories.moveContainerToCategory(w, id, c, index);
  }
  setContainerHidden(w: string, c: string, id: string, hidden: boolean): Promise<void> {
    return this.#categories.setContainerHidden(w, c, id, hidden);
  }

  async upload(id: string, file: File, options: UploadOptions = {}): Promise<UploadedFile> {
    await this.gate('upload', options.signal);
    containerOps.containerInWorld(this.world, id);
    return storeUpload(this, id, file, options, (signal) => this.gate('upload', signal));
  }
  async fileBytes(id: string, fileId: string): Promise<Blob> {
    await this.gate('fileBytes');
    return readableBlob(this.world, this.userId, id, fileId);
  }
  async fileDetails(id: string, fileId: string): Promise<FileDetails> {
    await this.gate('fileDetails');
    return fileDetailsOf(this.world, this.userId, id, fileId);
  }
  fileUrl(id: string, fileId: string): string | undefined {
    return memberFileUrl(this.world, this.userId, id, fileId);
  }
  watchContainer(containerId: string, listener: ChangeListener): () => void {
    return this.world.watch({ containerId, userId: this.userId, listener });
  }
  watchSelf(listener: ChangeListener): () => void {
    return this.world.watch({ containerId: undefined, userId: this.userId, listener });
  }
  openDoc(_workspaceId: string, containerId: string, cardId: string, hears: BodyDocHears): BodyDoc {
    return openMemoryRoom(this.world, this, containerId, cardId, hears);
  }
}
