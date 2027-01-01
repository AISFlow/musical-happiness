/**
 * The clients of pages a reader opens now and then: each is fetched as a chunk of its own
 * on first use, and asks of this one nothing but the connection (and what is kept on this
 * browser). Those that read the workspace a container is in are with it (`requests.ts`).
 */
import type { BoardForms } from '../state/board-form-types.ts';
import type { BoardAutomations } from '../state/board-automation-types.ts';
import type { Computed } from '../state/computed-types.ts';
import type { Bookings } from '../state/booking-types.ts';
import type { DavTokens } from '../state/dav-tokens.ts';
import type { InlineCommentsApi } from '../state/inline-comments-types.ts';
import type { FsrsApi } from '../state/fsrs-types.ts';
import type { RoutinesApi } from '../state/routine-types.ts';
import type { GoalsApi } from '../state/goal-types.ts';
import type { CatalogsApi } from '../state/catalog-types.ts';
import type { PageAppearancesApi } from '../state/appearance-types.ts';
import type { Security } from '../state/security.ts';
import type { ReaderApi } from '../state/reader-types.ts';
import type { LibraryApi } from '../state/library-types.ts';

import { AccountRequests } from './account-requests.ts';
import type { Http } from './http.ts';
import { lazyClient } from './lazy-client.ts';

export class OpenedRequests extends AccountRequests {
  readonly #http: Http;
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
  /** Inline comment threads, fetched as their own chunk on first use (`inline-comments.ts`). */
  readonly inlineComments = lazyClient<InlineCommentsApi>(() =>
    import('./inline-comments.ts').then(
      ({ ServerInlineComments }) => new ServerInlineComments(this.#http),
    ),
  );
  /** Personal FSRS flashcards, fetched as their own chunk on first use (`fsrs.ts`). */
  readonly fsrs = lazyClient<FsrsApi>(() =>
    import('./fsrs.ts').then(({ ServerFsrs }) => new ServerFsrs(this.#http, this.offline)),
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
    import('./reader.ts').then(({ ServerReader }) => new ServerReader(this.#http, this.offline)),
  );
  /** Paper RAG library & citations, fetched as their own chunk on first use (`library.ts`). */
  readonly library = lazyClient<LibraryApi>(() =>
    import('./library.ts').then(({ ServerLibrary }) => new ServerLibrary(this.#http)),
  );

  constructor(http: Http) {
    super(http);
    this.#http = http;
  }
}
