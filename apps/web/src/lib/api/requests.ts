/**
 * The workspace-scoped HTTP requests of the server backend: boards, wikis,
 * diaries, courses, the list of trips, files, trash, references, versions, and
 * notifications.
 * Pure account/auth calls live in `account-requests.ts`, and `ServerBackend`
 * (`backend.ts`) adds live changes and the remaining board writes.
 */
import type { FileDetails } from '../editor/files.ts';
import { isFileId } from '../editor/schema.ts';
import type { Container } from '../logic/wire.ts';
import {
  BackendError,
  type DeletedItem,
  type Paging,
  type TrashReads,
  type User,
  type WorkspaceEntry,
} from '../state/backend.ts';
import type { AccountingData } from '../state/accounting-types.ts';
import type { ApiTokens } from '../state/api-tokens.ts';
import type { PageAppearancesApi } from '../state/appearance-types.ts';
import type { CalendarFeed } from '../state/calendar-feed.ts';
import type { DavTokens } from '../state/dav-tokens.ts';
import type { CardActivity } from '../state/activity-types.ts';
import type { BodyVersions } from '../state/body-versions.ts';
import type { EmailChange } from '../state/email-change.ts';
import type { FileVersions } from '../state/file-versions.ts';
import type { CatalogsApi } from '../state/catalog-types.ts';
import type { FsrsApi } from '../state/fsrs-types.ts';
import type { InlineCommentsApi } from '../state/inline-comments-types.ts';
import type { RoutinesApi } from '../state/routine-types.ts';
import type { MigrationHubApi } from '../state/migration-types.ts';
import type { LibraryApi } from '../state/library-types.ts';
import type { GoalsApi } from '../state/goal-types.ts';
import type { ReaderApi } from '../state/reader-types.ts';
import type { People } from '../state/people-types.ts';
import type { References } from '../state/references.ts';
import type { Security } from '../state/security.ts';
import type { Trips } from '../state/trip-types.ts';
import type { BoardAutomations } from '../state/board-automation-types.ts';
import type { Bookings } from '../state/booking-types.ts';
import type { Computed } from '../state/computed-types.ts';
import type { BoardForms } from '../state/board-form-types.ts';
import type { StarterTemplates, WikiRevisions } from '../state/wiki-revisions-types.ts';

import { AccountRequests } from './account-requests.ts';
import { ServerApiTokens } from './api-tokens.ts';
import { ServerBodyVersions } from './body-versions.ts';
import { ServerCalendarFeed } from './calendar-feed.ts';
import { ServerCardActivity } from './card-activity.ts';
import { categoryOf, containerOf, userOf, type Schemas } from './convert.ts';
import { ServerCourses } from './courses.ts';
import { ServerDiaries } from './diaries.ts';
import { downloadWithProgress } from './download.ts';
import { lazyClient } from './lazy-client.ts';
import { ServerEmailChange } from './email-change.ts';
import { ServerFavorites } from './favorites.ts';
import { ServerGraph } from './graph.ts';
import { ServerKnowledge } from './knowledge.ts';
import { ServerFileVersions } from './file-versions.ts';
import type { ApiPath, Http, RequestOptions } from './http.ts';
import { ServerMarkdowns } from './markdowns.ts';
import { ServerNotifications } from './notifications.ts';
import { ServerPeople } from './people.ts';
import { ServerReferences } from './references.ts';
import { ServerSpreadsheetImports } from './spreadsheet-import.ts';
import { ServerTime } from './time.ts';
import { UserLookups } from './user-lookups.ts';
import { ServerAssistant } from './ai.ts';
import { ServerReactions } from './reactions.ts';
import { ServerWatches } from './watches.ts';
import { ServerWikis } from './wikis.ts';

/** A path under a workspace, as the contract writes it after `/api/v1/w/{workspaceId}`. */
export type WorkspacePath = ApiPath extends infer P
  ? P extends `/api/v1/w/{workspaceId}${infer Rest}`
    ? Rest
    : never
  : never;

/**
 * The API path of `path` under a workspace: every address under
 * `/api/v1/w/{workspaceId}` is made from this.
 */
export function underWorkspace<P extends WorkspacePath>(path: P): `/api/v1/w/{workspaceId}${P}` {
  return `/api/v1/w/{workspaceId}${path}`;
}

/** The trash as the contract lists it: a board's `kind` where it says one. */
function deletedItemsOf(items: readonly Schemas['DeletedItem'][]): DeletedItem[] {
  return items.map(({ kind, ...item }) => (kind ? { ...item, kind } : item));
}

export class ServerRequests extends AccountRequests implements TrashReads {
  readonly #http: Http;
  /** The people asked for by their identifiers, a few requests at a time. */
  readonly #lookups: UserLookups;
  /** Who is in a workspace, and the links that let others in. */
  readonly people: People;
  /** The wikis and their pages, under the workspace of each wiki (`workspaceOf`). */
  readonly wiki: ServerWikis;
  /** The diaries of the own space and their entries, under the workspace of each diary. */
  readonly diary: ServerDiaries;
  /** The courses and their chapters and units, under the workspace of each course. */
  readonly course: ServerCourses;
  /** Spreadsheets read as the cards of a new board or of one there is. */
  readonly spreadsheets: ServerSpreadsheetImports;
  /** The versions kept of the bodies of cards. */
  readonly bodyVersions: BodyVersions;
  readonly cardActivity: CardActivity;
  readonly fileVersions: FileVersions;
  /** What bodies name, as the reader may see it. */
  readonly references: References;
  readonly emailChange: EmailChange;
  readonly apiTokens: ApiTokens;
  readonly calendarFeed: CalendarFeed;
  /** What the reader was told, of every workspace. */
  readonly notifications: ServerNotifications;
  /** What the reader watches, the cards, pages and units they are told of. */
  readonly watches: ServerWatches;
  /** The reader's stars, at the head of the sidebar and of the search. */
  readonly favorites: ServerFavorites;
  /** The knowledge graph of a workspace: what the reader reads of it, and what links it. */
  readonly graph: ServerGraph;
  /** Bodies in Markdown, and containers as ZIPs of Markdown files. */
  readonly markdown: ServerMarkdowns;
  /** What pages say of themselves and of each other: front matter, links by title, mentions, questions, canvases. */
  readonly knowledge: ServerKnowledge;
  /** The emoji the reader answers comments, cards, pages and units with. */
  readonly reactions: ServerReactions;
  /** Personal time tracking entries and active timer of the signed-in reader. */
  readonly time: ServerTime;
  /** The AI assistant of the organizations the reader works in. */
  readonly assistant: ServerAssistant;
  /** The trips' calls, fetched as their own chunk the first time a trip is opened (`trips.ts`). */
  readonly trips = (): Promise<Trips> =>
    (this.#trips ??= import('./trips.ts').then(
      ({ ServerTrips }) =>
        new ServerTrips(this.#http, (made) => {
          this.learnPlaces(made);
        }),
      (error: unknown) => {
        // Not kept: the next trip opened asks for the chunk again.
        this.#trips = undefined;
        throw error;
      },
    ));
  #trips: Promise<Trips> | undefined;
  /** The accounting data module's calls, fetched as their own chunk when its page opens. */
  readonly accountingData = lazyClient<AccountingData>(() =>
    import('./accounting-data.ts').then(
      ({ ServerAccountingData }) =>
        new ServerAccountingData((path, params, options, workspaceId) =>
          this.inWorkspace(path, params, options, workspaceId),
        ),
    ),
  );
  /** The intake forms of boards, fetched as their own chunk the first time (`board-forms.ts`). */
  readonly boardForms = lazyClient<BoardForms>(() =>
    import('./board-forms.ts').then(({ ServerBoardForms }) => new ServerBoardForms(this.#http)),
  );
  /** The automations of boards, fetched as their own chunk the first time (`board-automations.ts`). */
  readonly boardAutomations = lazyClient<BoardAutomations>(() =>
    import('./board-automations.ts').then(
      ({ ServerBoardAutomations }) => new ServerBoardAutomations(this.#http),
    ),
  );
  /** What boards compute, fetched as its own chunk the first time one is open (`computed.ts`). */
  readonly computed = lazyClient<Computed>(() =>
    import('./computed.ts').then(({ ServerComputed }) => new ServerComputed(this.#http)),
  );
  /** Booking pages of office hours, fetched as their own chunk the first time they are shown (`booking-pages.ts`). */
  readonly bookings = lazyClient<Bookings>(() =>
    import('./booking-pages.ts').then(({ ServerBookings }) => new ServerBookings(this.#http)),
  );
  /** WebDAV device tokens, fetched as their own chunk when account settings open (`dav-tokens.ts`). */
  readonly davTokens = lazyClient<DavTokens>(() =>
    import('./dav-tokens.ts').then(({ ServerDavTokens }) => new ServerDavTokens(this.#http)),
  );
  /** Wiki revision line diffing & ELN sealing, fetched on demand (`wiki-revisions.ts`). */
  readonly wikiRevisions = lazyClient<WikiRevisions>(() =>
    import('./wiki-revisions.ts').then(
      ({ ServerWikiRevisions }) =>
        new ServerWikiRevisions(
          (path, params, options) => this.inWorkspace(path, params, options),
          (path, params, signal) => this.inWorkspaceBytes(path, params, signal),
        ),
    ),
  );
  /** 1-click atomic starter templates (`EDU`/`IRB`/`TEAM`), fetched on demand (`starter-templates.ts`). */
  readonly starterTemplates = lazyClient<StarterTemplates>(() =>
    import('./starter-templates.ts').then(
      ({ ServerStarterTemplates }) =>
        new ServerStarterTemplates(this.#http, (made) => {
          this.learnPlaces(made);
        }),
    ),
  );
  /** Inline comment threads, fetched as their own chunk on first use (`inline-comments.ts`). */
  readonly inlineComments = lazyClient<InlineCommentsApi>(() =>
    import('./inline-comments.ts').then(
      ({ ServerInlineComments }) => new ServerInlineComments(this.#http),
    ),
  );
  /** Personal FSRS flashcards, fetched as their own chunk on first use (`fsrs.ts`). */
  readonly fsrs = lazyClient<FsrsApi>(() =>
    import('./fsrs.ts').then(({ ServerFsrs }) => new ServerFsrs(this.#http)),
  );
  /** Soft-landing migration wizard hub, fetched on demand (`migrations.ts`). */
  readonly migrations = lazyClient<MigrationHubApi>(() =>
    import('./migrations.ts').then(
      ({ ServerMigrations }) =>
        new ServerMigrations(this.#http, (made) => {
          this.learnPlaces(made);
        }),
    ),
  );
  /** The routines of a workspace, fetched as their own chunk on first use (`routines.ts`). */
  readonly routines = lazyClient<RoutinesApi>(() =>
    import('./routines.ts').then(({ ServerRoutines }) => new ServerRoutines(this.#http)),
  );
  /** The goals of a workspace, fetched as their own chunk on first use (`goals.ts`). */
  readonly goals = lazyClient<GoalsApi>(() =>
    import('./goals.ts').then(({ ServerGoals }) => new ServerGoals(this.#http)),
  );
  /** The taste and place catalogs, fetched as their own chunk on first use (`catalogs.ts`). */
  readonly catalogs = lazyClient<CatalogsApi>(() =>
    import('./catalogs.ts').then(({ ServerCatalogs }) => new ServerCatalogs(this.#http)),
  );
  /** Page icons, cover banners and bookmark unfurls, fetched as their own chunk (`appearances.ts`). */
  readonly pageAppearances = lazyClient<PageAppearancesApi>(() =>
    import('./appearances.ts').then((api) => new api.ServerPageAppearances(this.#http)),
  );
  /** Passkeys, the step-up and organizations' deletion, fetched as their own chunk (`security.ts`). */
  readonly security = lazyClient<Security>(() =>
    import('./security.ts').then(({ ServerSecurity }) => new ServerSecurity(this.#http)),
  );
  /** The reader of a shared workspace, fetched as its own chunk on first use (`reader.ts`). */
  readonly reader = lazyClient<ReaderApi>(() =>
    import('./reader.ts').then(({ ServerReader }) => new ServerReader(this.#http)),
  );
  /** Paper RAG library & citations, fetched as their own chunk on first use (`library.ts`). */
  readonly library = lazyClient<LibraryApi>(() =>
    import('./library.ts').then(({ ServerLibrary }) => new ServerLibrary(this.#http)),
  );
  /** The workspace the reader is in (`enter`): the paths of its boards are under it. */
  #workspaceId: string | undefined;
  /**
   * The workspace of each board read (`learnPlaces`): a board's paths are
   * under its own, also when the reader has entered another since a request
   * on it began (an upload waiting for its turn, a write after a reading).
   */
  readonly #places = new Map<string, string>();

  constructor(http: Http) {
    super(http);
    this.#http = http;
    this.#lookups = new UserLookups((workspaceId, json, signal) =>
      http.request<Schemas['User'][]>(
        underWorkspace('/users'),
        { workspaceId },
        { method: 'POST', json, signal, reads: true },
      ),
    );
    this.people = new ServerPeople(http);
    this.emailChange = new ServerEmailChange(http);
    this.apiTokens = new ServerApiTokens(http);
    this.calendarFeed = new ServerCalendarFeed(http);
    this.notifications = new ServerNotifications(http);
    this.time = new ServerTime(http);
    this.assistant = new ServerAssistant(http);
    this.bodyVersions = new ServerBodyVersions((path, params, options) =>
      this.inWorkspace(path, params, options),
    );
    this.cardActivity = new ServerCardActivity((path, params, options) =>
      this.inWorkspace(path, params, options),
    );
    this.fileVersions = new ServerFileVersions(
      (path, params, options) => this.inWorkspace(path, params, options),
      (path, params, signal) => this.inWorkspaceBytes(path, params, signal),
    );
    const inWorkspace = this.inWorkspace.bind(this);
    this.references = new ServerReferences(inWorkspace);
    this.watches = new ServerWatches(inWorkspace);
    this.favorites = new ServerFavorites(inWorkspace);
    this.graph = new ServerGraph(inWorkspace);
    this.markdown = new ServerMarkdowns(
      (path, params, options) => this.inWorkspace(path, params, options),
      (containerId, options) =>
        downloadWithProgress(
          http,
          underWorkspace('/containers/{containerId}/markdown/export'),
          this.workspaceOf({ containerId }),
          'markdown.zip',
          options,
        ),
    );
    this.knowledge = new ServerKnowledge(inWorkspace, (path, params, fallbackName, options) =>
      downloadWithProgress(
        http,
        underWorkspace(path),
        this.workspaceOf(params),
        fallbackName,
        options,
      ),
    );
    this.reactions = new ServerReactions(inWorkspace);
    const request = this.#inContainer.bind(this);
    const learn = (containers: readonly Schemas['Container'][]): void => {
      this.learnPlaces(containers);
    };
    this.wiki = new ServerWikis(request, learn);
    this.diary = new ServerDiaries(request, learn);
    this.course = new ServerCourses(request, learn);
    this.spreadsheets = new ServerSpreadsheetImports(inWorkspace, learn);
  }

  /** A request under the workspace of the container `wikiId`, `diaryId`, or `courseId` names. */
  #inContainer<T>(
    path: WorkspacePath,
    params: Record<string, string>,
    options: RequestOptions = {},
    workspaceId?: string,
  ): Promise<T> {
    return this.inWorkspace<T>(
      path,
      { ...params, containerId: params.wikiId ?? params.diaryId ?? params.courseId ?? '' },
      options,
      workspaceId,
    );
  }

  /** The requests that name no workspace go to this one from now on. */
  enter(workspaceId: string): void {
    this.#workspaceId = workspaceId;
  }

  /**
   * Keeps the workspace of each board, for the paths of the board
   * (`workspaceOf`). A built-in template is every workspace's: its paths are
   * under the one the reader is in.
   */
  protected learnPlaces(
    boards: readonly { id: string; workspaceId: string; isBuiltin?: boolean }[],
  ): void {
    for (const board of boards) {
      if (!board.isBuiltin) this.#places.set(board.id, board.workspaceId);
    }
  }

  /**
   * The parameters of a path under `/w/{workspaceId}` with the workspace
   * filled in: the container's own when `containerId` or `boardId` names
   * one read before, else the one the reader is in, unless `workspaceId` names another.
   */
  protected workspaceOf<P extends Record<string, string>>(
    params: P,
    workspaceId = this.#placeOf(params.containerId || params.boardId) || this.#workspaceId,
  ): P & { workspaceId: string } {
    if (workspaceId === undefined) {
      throw new BackendError(500, { detail: 'no workspace was entered' });
    }
    return { ...params, workspaceId };
  }

  /** The workspace of the container `id`, if it was read before. */
  #placeOf(id: string | undefined): string | undefined {
    return id ? this.#places.get(id) : undefined;
  }

  /** A request to `path` under the workspace (`workspaceOf`). */
  protected inWorkspace<T>(
    path: WorkspacePath,
    params: Record<string, string> = {},
    options: RequestOptions = {},
    workspaceId?: string,
  ): Promise<T> {
    return this.#http.request<T>(
      underWorkspace(path),
      this.workspaceOf(params, workspaceId),
      options,
    );
  }

  /** Sends a request under the workspace and gives back its answer as it comes. */
  protected inWorkspaceResponse(
    path: WorkspacePath,
    params: Record<string, string>,
    options: RequestOptions,
  ): Promise<Response> {
    return this.#http.respond(underWorkspace(path), this.workspaceOf(params), options);
  }

  /** The bytes at `path` under the workspace (a file). */
  protected inWorkspaceBytes(
    path: WorkspacePath,
    params: Record<string, string>,
    signal?: AbortSignal,
  ): Promise<Blob> {
    return this.#http.bytes(underWorkspace(path), this.workspaceOf(params), {}, signal);
  }

  /** The address of `path` under the workspace. */
  protected inWorkspaceUrl(path: WorkspacePath, params: Record<string, string>): string {
    return this.#http.url(underWorkspace(path), this.workspaceOf(params));
  }

  async boards(workspaceId: string): Promise<Container[]> {
    const boards = await this.#http.request<Schemas['Container'][]>(underWorkspace('/boards'), {
      workspaceId,
    });
    this.learnPlaces(boards);
    return boards.map(containerOf);
  }

  /**
   * The people, the sidebar and the containers of the lists of a workspace in
   * one request, read in one snapshot (`getWorkspaceEntry`).
   */
  async workspaceEntry(workspaceId: string): Promise<WorkspaceEntry> {
    const entry = await this.#http.request<Schemas['WorkspaceEntry']>(underWorkspace('/entry'), {
      workspaceId,
    });
    this.learnPlaces(entry.containers);
    return {
      users: entry.users.map(userOf),
      categories: entry.categories.map(categoryOf),
      containers: entry.containers.map(containerOf),
    };
  }

  /** The trips of the workspace (`listTrips`), without the code of a trip (`trips.ts`). */
  async tripList(workspaceId: string): Promise<Container[]> {
    const trips = await this.#http.request<Schemas['Container'][]>(underWorkspace('/trips'), {
      workspaceId,
    });
    this.learnPlaces(trips);
    return trips.map(containerOf);
  }

  async container(containerId: string): Promise<Container> {
    const board = containerOf(
      await this.inWorkspace<Schemas['Container']>('/containers/{containerId}', {
        containerId,
      }),
    );
    this.learnPlaces([board]);
    return board;
  }

  /** The people of a workspace by their identifiers, as [`UserLookups`] asks for them. */
  usersById(workspaceId: string, userIds: string[]): Promise<User[]> {
    return this.#lookups.usersById(workspaceId, userIds);
  }

  /** Leaves `ids` unasked in `workspaceId` for the rest of this task ([`UserLookups`]). */
  leaveUnasked(workspaceId: string, ids: ReadonlySet<string>): void {
    this.#lookups.leaveUnasked(workspaceId, ids);
  }

  /** The bytes of a file (`getFile`), until `signal` gives the reading up. */
  fileBytes(containerId: string, fileId: string, signal?: AbortSignal): Promise<Blob> {
    const params = { containerId, fileId };
    return this.inWorkspaceBytes('/containers/{containerId}/files/{fileId}', params, signal);
  }

  /** The name and size of a file (`getFileRecord`). */
  async fileDetails(containerId: string, fileId: string): Promise<FileDetails> {
    const params = { containerId, fileId };
    const info = await this.inWorkspace<Schemas['FileRecord']>(
      '/containers/{containerId}/files/{fileId}/info',
      params,
    );
    return { name: info.name, size: info.size };
  }

  /** The file's bytes, from the page's own origin: the session's cookie goes along. */
  fileUrl(containerId: string, fileId: string): string | undefined {
    if (!isFileId(fileId)) return undefined;
    const workspaceId = this.#placeOf(containerId) || this.#workspaceId;
    if (!workspaceId) return undefined;
    return this.#http.url(underWorkspace('/containers/{containerId}/files/{fileId}'), {
      workspaceId,
      containerId,
      fileId,
    });
  }

  async deletedCards(boardId: string, paging?: Paging): Promise<DeletedItem[]> {
    return deletedItemsOf(
      await this.inWorkspace<Schemas['DeletedItem'][]>(
        '/boards/{boardId}/trash/cards',
        { boardId },
        { query: { ...paging } },
      ),
    );
  }

  async deletedContainers(workspaceId: string, paging?: Paging): Promise<DeletedItem[]> {
    const items = await this.#http.request<Schemas['DeletedItem'][]>(
      underWorkspace('/trash/containers'),
      { workspaceId },
      { query: { ...paging } },
    );
    return deletedItemsOf(items);
  }
}
