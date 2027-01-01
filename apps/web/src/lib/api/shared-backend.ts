/**
 * Read-only public-link backend (`/api/v1/shared/{containerId}` with `credentials: 'omit'`).
 * All writes are refused before a request is made; presence counts the visit anonymously.
 */
import { SharedPresence } from './shared-presence.ts';
import type { BoardView } from '../logic/wire.ts';
import { DEFAULT_ACCOUNT_SETTINGS } from '../logic/account-settings.ts';
import {
  BackendError,
  READ_ONLY_PERMISSIONS,
  type AccountSettings,
  type Attachment,
  type Backend,
  type CardDetail,
  type CardSummary,
  type Comment,
  type ContainerRead,
  type User,
  type WorkspaceInfo,
} from '../state/backend.ts';
import type { CardPreview } from '../editor/card-preview.ts';
import type { FileDetails } from '../editor/files.ts';
import { isFileId } from '../editor/schema.ts';
import { pagesTogether, type ReadBounds } from '../state/page-reads.ts';
import { summaryOfBody } from '../state/body-summary.ts';
import type { Courses } from '../state/course-types.ts';
import type { LinkedBlock } from '../state/references.ts';
import type { SharedJournalApi } from '../state/journal-types.ts';
import type { SharedTripSnapshot } from '../state/trip-types.ts';
import type { Wikis } from '../state/wiki-types.ts';

import {
  attachmentOf,
  containerOf,
  bodyOf,
  cardOf,
  cardOfBlock,
  commentOf,
  previewEntriesOf,
  viewOf,
  type Schemas,
} from './convert.ts';
import { ClientConfig, mapBasemapOf } from './content-search.ts';
import { pagesInTurn } from './pages-in-turn.ts';
import { SharedLink } from './shared-link.ts';
import { done, nothing, READER, refused, UNVERSIONED, unwatched } from './shared-nothing.ts';
import { sharedCourse, sharedWiki } from './shared-trees.ts';
import { Http } from './http.ts';

/** The most comments or attachments below a card a page of the link holds. */
export const SHARED_CHILDREN_PER_PAGE = 100;

/** The place the shared board is shown in: no workspace of anybody's. */
export const SHARED_PLACE = 'shared';

export class SharedBackend implements Backend {
  readonly presence: Backend['presence'];
  readonly bodyVersions: Backend['bodyVersions'] = UNVERSIONED;
  // Public links omit member-only surfaces (notifications, activity, graph, markdown, knowledge,
  // reactions, personal time tracking, assistant) and workspace search.
  readonly notifications = undefined;
  readonly cardActivity = undefined;
  readonly watches = undefined;
  readonly favorites = undefined;
  readonly graph = undefined;
  readonly markdown = undefined;
  readonly knowledge = undefined;
  readonly reactions = undefined;
  readonly time = undefined;
  readonly assistant = undefined;
  readonly search: Backend['search'] = {
    enabled: () => Promise.resolve(false),
    find: nothing,
  };
  /**
   * What a body names is told of the board that was received and of nothing
   * else: the server gave the link's reader no identifier of anything else
   * (it empties them), and takes no question about references from them.
   */
  readonly references: Backend['references'] = {
    resolve: async (_workspaceId, ids) => {
      const cards = await this.cards(this.#link.containerId);
      return cards.filter((card) => ids.includes(card.id)).map((card) => this.#linked(card));
    },
    to: nothing,
    search: nothing,
    numbered: () => Promise.resolve(undefined),
  };
  readonly wiki: Wikis;
  readonly course: Courses;
  readonly #basePath: string;
  readonly #http: Http;
  /** The server's settings for clients, which it gives to anybody (`getClientConfig`). */
  readonly #config: ClientConfig;
  readonly #link: SharedLink;
  readonly #settings: AccountSettings;
  #containerPromise: Promise<ContainerRead> | undefined;
  #cardsPromise: Promise<CardSummary[]> | undefined;

  /**
   * `basePath` as `ServerBackend` takes it; the board or wiki and the token are the
   * link's. `settings` are the device's (its theme and density), which the
   * reader keeps: nobody's account has any here.
   */
  constructor(
    basePath: string,
    containerId: string,
    readToken: string,
    settings: AccountSettings = DEFAULT_ACCOUNT_SETTINGS,
  ) {
    this.#basePath = basePath;
    this.#http = new Http(basePath, 'omit');
    this.#config = new ClientConfig(this.#http);
    this.presence = new SharedPresence(basePath, containerId, readToken);
    this.#link = new SharedLink(this.#http, containerId, readToken);
    this.wiki = sharedWiki(this.#link);
    this.course = sharedCourse(this.#link);
    this.#settings = settings;
  }

  readonly sharedTrip = (signal?: AbortSignal): Promise<SharedTripSnapshot> =>
    import('./shared-trip.ts').then(({ sharedTripOf }) =>
      sharedTripOf(this.#http, this.#link.containerId, this.#link.readToken, signal),
    );
  readonly sharedJournal = (): Promise<SharedJournalApi> =>
    import('./shared-journal.ts').then(({ sharedJournalOf }) =>
      sharedJournalOf(this.#http, this.#link.containerId, this.#link.readToken),
    );

  /** Whether Hangul documents are opened (`allowHwpViewer`), for a reader by the link too. */
  async allowsHwpViewer(): Promise<boolean> {
    return (await this.#config.read()).allowHwpViewer;
  }

  /** Self-hosted same-origin vector basemap routing metadata, carrying this link's read token. */
  async mapBasemap() {
    return mapBasemapOf(this.#basePath, await this.#config.read(), {
      containerId: this.#link.containerId,
      readToken: this.#link.readToken,
    });
  }

  #linked(card: CardSummary): LinkedBlock {
    const { id, title, containerId } = card;
    return {
      id,
      kind: 'card',
      title,
      icon: card.fields.icon ?? '',
      containerId,
      containerKind: 'board',
      ...(card.number === undefined ? {} : { number: card.number }),
    };
  }

  me(): Promise<User> {
    return Promise.resolve(READER);
  }

  workspaces(): Promise<WorkspaceInfo[]> {
    return Promise.resolve([{ id: SHARED_PLACE, title: '' }]);
  }

  settings(): Promise<AccountSettings> {
    return Promise.resolve({ ...this.#settings });
  }

  screenState(): Promise<Record<string, string>> {
    return Promise.resolve({});
  }

  async container(containerId: string): Promise<ContainerRead> {
    this.#link.only(containerId);
    this.#containerPromise ??= this.#link
      .read<Schemas['Container']>('')
      .then((raw) => ({
        ...containerOf(raw),
        workspaceId: SHARED_PLACE,
        permissions: { ...READ_ONLY_PERMISSIONS },
      }))
      .catch((error: unknown) => {
        this.#containerPromise = undefined;
        throw error;
      });
    return { ...(await this.#containerPromise) };
  }

  async views(boardId: string): Promise<BoardView[]> {
    this.#link.only(boardId);
    const blocks = await this.#link.read<Schemas['Block'][]>('/blocks', {}, { type: 'view' });
    return blocks.map(viewOf);
  }

  /** Every card is read once, for all who ask: one who gives up takes it from no other. */
  async cards(boardId: string, { limit, signal }: ReadBounds = {}): Promise<CardSummary[]> {
    this.#link.only(boardId);
    this.#cardsPromise ??= pagesTogether((paging) =>
      this.#link.read<Schemas['Card'][]>('/cards', {}, { ...paging }),
    )
      .then((raw) => raw.map(cardOf))
      .catch((error: unknown) => {
        this.#cardsPromise = undefined;
        throw error;
      });
    const cards = await this.#cardsPromise;
    signal?.throwIfAborted();
    return cards.slice(0, limit);
  }

  async cardPreviews(boardId: string): Promise<Map<string, CardPreview>> {
    this.#link.only(boardId);
    return previewEntriesOf(await this.#link.read<Schemas['CardPreviewEntry'][]>('/card-previews'));
  }

  /** A card with its body: its block, which carries the body a list of cards does not. */
  async card(boardId: string, cardId: string): Promise<CardDetail> {
    this.#link.only(boardId);
    const [block] = await this.#link.read<Schemas['Block'][]>(
      '/blocks',
      {},
      { blockId: cardId, type: 'card' },
    );
    // A block of another kind in the place of a card is no card.
    if (block?.type !== 'card') throw new BackendError(404, { detail: 'card not found' });
    const body = bodyOf(block.body);
    return { ...cardOfBlock(block, summaryOfBody(body)), body };
  }

  async comments(boardId: string, cardId: string): Promise<Comment[]> {
    return (await this.#children(boardId, cardId, 'comment')).map(commentOf);
  }

  async attachments(boardId: string, cardId: string): Promise<Attachment[]> {
    return (await this.#children(boardId, cardId, 'attachment')).map(attachmentOf);
  }

  /** The comments or the attachments below a card, which the link gives in pages of 100. */
  #children(
    boardId: string,
    parentId: string,
    type: 'comment' | 'attachment',
  ): Promise<Schemas['Block'][]> {
    this.#link.only(boardId);
    return pagesInTurn(
      (paging) => this.#link.read<Schemas['Block'][]>('/blocks', {}, { parentId, type, ...paging }),
      SHARED_CHILDREN_PER_PAGE,
    );
  }

  fileBytes(containerId: string, fileId: string, signal?: AbortSignal): Promise<Blob> {
    this.#link.only(containerId);
    return this.#http.bytes(
      '/api/v1/shared/{containerId}/files/{fileId}',
      { containerId, fileId },
      { readToken: this.#link.readToken },
      signal,
    );
  }

  async fileDetails(containerId: string, fileId: string): Promise<FileDetails> {
    this.#link.only(containerId);
    const info = await this.#link.read<Schemas['FileRecord']>('/files/{fileId}/info', { fileId });
    return { name: info.name, size: info.size };
  }

  fileUrl(containerId: string, fileId: string): string | undefined {
    if (containerId !== this.#link.containerId || !isFileId(fileId)) return undefined;
    return this.#http.url(
      '/api/v1/shared/{containerId}/files/{fileId}',
      { containerId, fileId },
      { readToken: this.#link.readToken },
    );
  }

  // Nobody is named to the reader, and the place has no sidebar.
  organizations: Backend['organizations'] = nothing;
  users: Backend['users'] = nothing;
  usersById: Backend['usersById'] = nothing;
  members: Backend['members'] = nothing;
  boards: Backend['boards'] = nothing;
  templates: Backend['templates'] = nothing;
  searchBoards: Backend['searchBoards'] = nothing;
  searchUsers: Backend['searchUsers'] = nothing;
  commentVersions: Backend['commentVersions'] = nothing;
  deletedContainers: Backend['deletedContainers'] = nothing;
  deletedCards: Backend['deletedCards'] = nothing;
  trashRetentionDays: Backend['trashRetentionDays'] = () => Promise.resolve(30);
  myPermissions: Backend['myPermissions'] = () => Promise.resolve({ ...READ_ONLY_PERMISSIONS });
  accountToday: Backend['accountToday'] = () =>
    Promise.resolve({
      today: '1970-01-01',
      lockedWorkspaceCount: 0,
      cards: [],
      hasMoreCards: false,
      units: [],
      hasMoreUnits: false,
      reviews: [],
      hasMoreReviews: false,
      meetings: [],
      hasMoreMeetings: false,
      trips: [],
      hasMoreTrips: false,
      dueGoalCheckins: [],
      hasMoreDueGoalCheckins: false,
    });
  workspaceToday: Backend['workspaceToday'] = refused;

  // What is on the screen alone: kept for the visit.
  patchScreenState: Backend['patchScreenState'] = done;

  // Nothing changes while the board is read.
  watchContainer: Backend['watchContainer'] = unwatched;
  watchSelf: Backend['watchSelf'] = unwatched;

  // Every change is refused before it is sent.
  patchMe: Backend['patchMe'] = refused;
  confirmPassword: Backend['confirmPassword'] = refused;
  patchSettings: Backend['patchSettings'] = refused;
  createBoard: Backend['createBoard'] = refused;
  patchContainer: Backend['patchContainer'] = refused;
  reorderCardProperties: Backend['reorderCardProperties'] = refused;
  duplicateContainer: Backend['duplicateContainer'] = refused;
  onboard: Backend['onboard'] = refused;
  deleteContainer: Backend['deleteContainer'] = refused;
  restoreContainer: Backend['restoreContainer'] = refused;
  addMember: Backend['addMember'] = refused;
  setMemberRole: Backend['setMemberRole'] = refused;
  removeMember: Backend['removeMember'] = refused;
  publicLink: Backend['publicLink'] = refused;
  setPublicLink: Backend['setPublicLink'] = refused;
  publicSite: Backend['publicSite'] = refused;
  setPublicSite: Backend['setPublicSite'] = refused;
  joinContainer: Backend['joinContainer'] = refused;
  leaveContainer: Backend['leaveContainer'] = refused;
  deletePublicSite: Backend['deletePublicSite'] = refused;
  createCategory: Backend['createCategory'] = refused;
  patchCategory: Backend['patchCategory'] = refused;
  deleteCategory: Backend['deleteCategory'] = refused;
  reorderCategories: Backend['reorderCategories'] = refused;
  reorderCategoryContainers: Backend['reorderCategoryContainers'] = refused;
  moveContainerToCategory: Backend['moveContainerToCategory'] = refused;
  setContainerHidden: Backend['setContainerHidden'] = refused;
  createView: Backend['createView'] = refused;
  writeView: Backend['writeView'] = refused;
  moveView: Backend['moveView'] = refused;
  duplicateView: Backend['duplicateView'] = refused;
  patchView: Backend['patchView'] = refused;
  deleteView: Backend['deleteView'] = refused;
  restoreView: Backend['restoreView'] = refused;
  createCard: Backend['createCard'] = refused;
  duplicateCard: Backend['duplicateCard'] = refused;
  moveViewCards: Backend['moveViewCards'] = refused;
  batchPatchCards: Backend['batchPatchCards'] = refused;
  revertCards: Backend['revertCards'] = refused;
  batchDeleteCards: Backend['batchDeleteCards'] = refused;
  batchRestoreCards: Backend['batchRestoreCards'] = refused;
  patchCard: Backend['patchCard'] = refused;
  createComment: Backend['createComment'] = refused;
  patchComment: Backend['patchComment'] = refused;
  deleteComment: Backend['deleteComment'] = refused;
  restoreComment: Backend['restoreComment'] = refused;
  createAttachment: Backend['createAttachment'] = refused;
  deleteAttachment: Backend['deleteAttachment'] = refused;
  restoreAttachment: Backend['restoreAttachment'] = refused;
  copyContainerToWorkspace: Backend['copyContainerToWorkspace'] = refused;
  upload: Backend['upload'] = refused;
  exportContainer: Backend['exportContainer'] = refused;
  exportWorkspace: Backend['exportWorkspace'] = refused;
  importArchive: Backend['importArchive'] = refused;
}
