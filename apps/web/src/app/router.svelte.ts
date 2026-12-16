/**
 * The address bar: which workspace, board, view and card are shown.
 *
 * Pure route parsing and formatting live in `route-path.ts`, and pure
 * `history.state` encoding lives in `route-history-state.ts`; this module holds
 * the reactive `Router` synced with `history` and `popstate`.
 */
import { reloadOnce, updated } from '$lib/chunk-reload.svelte.ts';
import { takeFragmentToken, takeInviteToken } from '$lib/fragment-token.ts';
import * as back from '$lib/layout/back.svelte.ts';
import { buildUrl, type ContainerPlace } from '$lib/logic/urls.ts';

import * as routeHistory from './route-history-state.ts';
import type {
  PendingSearchStamp,
  RouteHistorySnapshot,
  RouteTransitionOptions,
} from './route-history-state.ts';
import * as paths from './route-path.ts';
import type { CourseTab, Route, RouteTarget } from './route-path.ts';

export * from './route-path.ts';

export interface RouterOptions {
  readonly initialRoute?: Route;
  readonly memory?: boolean;
}

export class Router {
  readonly basePath: string;
  route = $state.raw<Route>(paths.NOWHERE);
  /** Invitation token captured and stripped from `/invite/<token>` once on route settlement. */
  invitation = $state('');
  /** One-time `#token` captured on auth screens; fresh object per opening remounts `{#key}`. */
  fragment = $state.raw<{ readonly token: string }>({ token: '' });
  /** Workspace ID recorded on the current non-workspace route entry (`/today`, `/me/time`). */
  historyWorkspaceId = $state<string | undefined>(undefined);
  /** Account ID that recorded `historyWorkspaceId`, to prevent cross-account restoration. */
  historyWorkspaceUserId = $state<string | undefined>(undefined);
  /** View search query preserved on the current board history entry. */
  boardSearch = $state('');
  /** Account ID that recorded `boardSearch` (`undefined` on public shared links). */
  boardSearchUser = $state<string | undefined>(undefined);
  /** Earliest expanded year preserved on the current diary history entry. */
  diaryReach = $state<number | undefined>(undefined);
  /** Inline diary year restored on `popstate` (Back/Forward), never on initial load or reload. */
  diaryOpenYear = $state<string | undefined>(undefined);
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- callback list, not rendered
  readonly #fragmentListeners = new Set<(opened: { readonly token: string }) => void>();
  /** Signed-in account ID, stamped alongside workspace and board-search history state. */
  #activeUserId: string | undefined;
  /** Number of stacked card entries pushed in this card visit. */
  #cardDepth = 0;
  /**
   * Whether the entry beneath the card stack is the same board view without a card.
   * Board-origin closes step back directly onto that entry (preserving its `history.state`
   * such as `fvociBoardSearch` without an extra `replaceState`), whereas deep-link card
   * stacks replace the base card entry with the board view so Back leaves cleanly.
   */
  #cardFromBoard = false;
  /** Addresses that `go` has yet to write to the history, and the last of them. */
  #writes = 0;
  #heading: string | undefined;
  #currentEntryKey: string | undefined;
  #searchStampTimer: ReturnType<typeof setTimeout> | undefined;
  #searchStampPending: PendingSearchStamp | undefined;
  readonly #deferredSearch = new routeHistory.DeferredBoardSearch();
  readonly #memory: boolean;

  constructor(basePath: string, options?: RouterOptions) {
    this.basePath = basePath;
    this.#memory = options?.memory === true;
    const initial =
      options?.initialRoute ?? paths.parseRoute(location.pathname, basePath, location.search);
    this.route = this.#captureTokens(initial, true);
    if (!this.#memory) {
      this.#applySnapshot(
        routeHistory.readRouteHistoryState(this.route, history.state, {
          restoreDiaryOpenYear: false,
        }),
      );
      this.#currentEntryKey = routeHistory.stampInitialHistoryEntry(this.route);
    }
  }

  /** Records the active signed-in user ID for history-state ownership checks. */
  setActiveUser(userId: string | undefined): void {
    this.#activeUserId = userId;
  }

  /** Subscribes to new `#token` arrivals on the active auth screen (`popstate` / `hashchange`). */
  onFragment(listener: (opened: { readonly token: string }) => void): () => void {
    this.#fragmentListeners.add(listener);
    return () => {
      this.#fragmentListeners.delete(listener);
    };
  }

  #takeRouteFragment(scope: string): void {
    const opened = { token: takeFragmentToken(scope) };
    this.fragment = opened;
    for (const listener of this.#fragmentListeners) listener(opened);
  }

  /**
   * Moves one-time URL tokens (`#token` on auth screens, `/invite/<token>`) out
   * of the address bar immediately when a route settles, before any lazy chunk
   * renders (`S10`), so components only read reactive state without `$derived` side effects.
   */
  #captureTokens(route: Route, initial = false): Route {
    if (route.kind === 'invite') {
      this.invitation = this.#memory
        ? (route.invitation ?? '')
        : takeInviteToken(route.invitation, paths.routePath({ kind: 'invite' }, this.basePath));
      return { kind: 'invite' };
    }
    if (this.#memory) return route;
    const scope = routeHistory.fragmentScopeOf(route);
    if (scope !== undefined && (initial || location.hash.length > 1)) {
      this.#takeRouteFragment(scope);
    }
    return route;
  }

  #snapshot(): RouteHistorySnapshot {
    return {
      workspaceId: this.historyWorkspaceId,
      workspaceUserId: this.historyWorkspaceUserId,
      cardDepth: this.#cardDepth,
      cardFromBoard: this.#cardFromBoard,
      boardSearch: this.boardSearch,
      boardSearchUser: this.boardSearchUser,
      diaryReach: this.diaryReach,
      diaryOpenYear: this.diaryOpenYear,
    };
  }

  #applySnapshot(snapshot: RouteHistorySnapshot): void {
    this.historyWorkspaceId = snapshot.workspaceId;
    this.historyWorkspaceUserId = snapshot.workspaceUserId;
    this.#cardDepth = snapshot.cardDepth;
    this.#cardFromBoard = snapshot.cardFromBoard;
    this.boardSearch = snapshot.boardSearch;
    this.boardSearchUser = snapshot.boardSearchUser;
    this.diaryReach = snapshot.diaryReach;
    this.diaryOpenYear = snapshot.diaryOpenYear;
  }

  #patchCurrentState(patch: Record<string, unknown>, expectedPath?: string): void {
    if (this.#memory) return;
    const targetPath =
      expectedPath ?? (this.#writes > 0 ? this.#heading : `${location.pathname}${location.search}`);
    back.afterOwnSteps(() => {
      if (targetPath !== undefined && `${location.pathname}${location.search}` !== targetPath) {
        return;
      }
      routeHistory.safePatchCurrentHistoryState(patch);
    });
  }

  #cancelBoardSearchStamp(): void {
    clearTimeout(this.#searchStampTimer);
    this.#searchStampTimer = undefined;
    this.#searchStampPending = undefined;
  }

  /** Immediately writes any pending coalesced board search query onto the current history entry. */
  flushBoardSearch(immediate = false): void {
    clearTimeout(this.#searchStampTimer);
    this.#searchStampTimer = undefined;
    const pending = this.#searchStampPending;
    this.#searchStampPending = undefined;
    if (!pending || this.#memory) return;
    this.#deferredSearch.delete(pending.entryKey);
    const patch = routeHistory.boardSearchPatch(pending.search, pending.userId);
    if (immediate) {
      if (`${location.pathname}${location.search}` === pending.path) {
        routeHistory.safePatchCurrentHistoryState(patch);
      }
      return;
    }
    this.#patchCurrentState(patch, pending.path);
  }

  /** Stamps the active workspace onto the current `/today` or `/me/time` history entry without pushing. */
  rememberHistoryWorkspace(workspaceId: string, userId?: string): void {
    if (this.route.kind !== 'todayHub' && this.route.kind !== 'meTime') return;
    if (this.#memory) {
      this.historyWorkspaceId = workspaceId;
      this.historyWorkspaceUserId = userId;
      return;
    }
    if (
      this.#writes === 0 &&
      this.historyWorkspaceId === workspaceId &&
      this.historyWorkspaceUserId === userId &&
      routeHistory.readStringField(history.state, routeHistory.WORKSPACE_STATE) === workspaceId &&
      routeHistory.readStringField(history.state, routeHistory.WORKSPACE_USER_STATE) === userId
    ) {
      return;
    }
    this.historyWorkspaceId = workspaceId;
    this.historyWorkspaceUserId = userId;
    this.#patchCurrentState({
      [routeHistory.WORKSPACE_STATE]: workspaceId,
      [routeHistory.WORKSPACE_USER_STATE]: userId,
    });
  }

  /** Updates the board view search query and coalesces its `history.replaceState` stamp. */
  setBoardSearch(search: string, userId?: string): void {
    if (this.route.kind !== 'board' && this.route.kind !== 'shared') return;
    const owner = paths.isSharedRoute(this.route) ? undefined : (userId ?? this.#activeUserId);
    const nextUser = search ? owner : undefined;
    if (this.boardSearch === search && this.boardSearchUser === nextUser) return;
    this.boardSearch = search;
    this.boardSearchUser = nextUser;
    if (this.#memory) return;
    const path =
      (this.#writes > 0 ? this.#heading : undefined) ?? `${location.pathname}${location.search}`;
    const entryKey = this.#currentEntryKey ?? `path:${path}`;
    this.#searchStampPending = { entryKey, path, search, userId: nextUser };
    clearTimeout(this.#searchStampTimer);
    this.#searchStampTimer = setTimeout(() => {
      this.flushBoardSearch();
    }, routeHistory.SEARCH_STAMP_DELAY);
  }

  /** Records the earliest expanded year on the current diary history entry without pushing. */
  setDiaryReach(year: number | undefined): void {
    if (this.route.kind !== 'diary') return;
    const next = routeHistory.normalizeDiaryReach(year);
    if (this.diaryReach === next) return;
    this.diaryReach = next;
    this.#patchCurrentState({ [routeHistory.DIARY_REACH_STATE]: next });
  }

  /** Records an inline opened diary year on `history.state` (restored on `popstate` only). */
  setDiaryOpenYear(year: string | undefined): void {
    if (this.route.kind !== 'diary') return;
    const next = routeHistory.normalizeDiaryYear(year);
    if (this.#memory) {
      this.diaryOpenYear = next;
      return;
    }
    if (
      this.#writes === 0 &&
      this.diaryOpenYear === next &&
      routeHistory.readYearField(history.state, routeHistory.DIARY_OPEN_YEAR_STATE) === next
    ) {
      return;
    }
    this.diaryOpenYear = next;
    this.#patchCurrentState({ [routeHistory.DIARY_OPEN_YEAR_STATE]: next });
  }

  /** Starts following the back, forward, pagehide, and same-document fragment navigations. */
  listen(): () => void {
    if (this.#memory) return () => undefined;
    const onPopState = (): void => {
      if (this.#writes > 0) return;
      if (this.#searchStampPending) this.#deferredSearch.save(this.#searchStampPending);
      this.#cancelBoardSearchStamp();
      const parsed = paths.parseRoute(location.pathname, this.basePath, location.search);
      const next = this.#captureTokens(parsed);
      const landedKey = routeHistory.readStringField(history.state, routeHistory.ENTRY_KEY_STATE);
      this.#currentEntryKey = landedKey;
      const snapshot = routeHistory.readRouteHistoryState(next, history.state, {
        restoreDiaryOpenYear: true,
      });
      this.#deferredSearch.restoreFor(
        next,
        landedKey,
        `${location.pathname}${location.search}`,
        snapshot,
      );
      this.#applySnapshot(snapshot);
      if (paths.sameRoute(next, this.route)) return;
      this.route = next;
    };
    const onHashChange = (): void => {
      const scope = routeHistory.fragmentScopeOf(this.route);
      if (scope !== undefined && location.hash.length > 1) {
        this.#takeRouteFragment(scope);
      }
    };
    const onPageHide = (): void => {
      this.flushBoardSearch();
    };
    const offBeforeOverlayPush = back.onBeforeOverlayPush(() => {
      this.flushBoardSearch(true);
    });
    window.addEventListener('popstate', onPopState);
    window.addEventListener('hashchange', onHashChange);
    window.addEventListener('pagehide', onPageHide);
    return () => {
      this.#cancelBoardSearchStamp();
      offBeforeOverlayPush();
      window.removeEventListener('popstate', onPopState);
      window.removeEventListener('hashchange', onHashChange);
      window.removeEventListener('pagehide', onPageHide);
    };
  }

  href(route: RouteTarget): string {
    return paths.routePath(route, this.basePath);
  }

  /** The address of the page of an invitation, by its token. */
  inviteHref(token: string): string {
    return buildUrl(`/invite/${encodeURIComponent(token)}`, this.basePath);
  }

  /** Loads the page anew at a route (signing out, another account signing in). */
  restart(route: RouteTarget, options: { replace?: boolean; query?: string } = {}): void {
    this.#cancelBoardSearchStamp();
    this.#deferredSearch.clear();
    if (this.#memory) {
      this.#applySnapshot({
        workspaceId: undefined,
        workspaceUserId: undefined,
        cardDepth: 0,
        cardFromBoard: false,
        boardSearch: '',
        boardSearchUser: undefined,
        diaryReach: undefined,
        diaryOpenYear: undefined,
      });
      this.route = this.#captureTokens(paths.settled(route));
      return;
    }
    back.loadAnew(this.href(route) + (options.query ? `?${options.query}` : ''), options.replace);
  }

  /** Goes to a route. `replace` puts it in place of the current entry instead of after it. */
  go(route: RouteTarget, options: RouteTransitionOptions = {}): void {
    this.flushBoardSearch();
    const previous = this.route;
    const next = this.#captureTokens(paths.settled(route));
    const path = paths.routePath(next, this.basePath);
    if (!this.#memory && paths.isSharedRoute(next) !== paths.isSharedRoute(previous)) {
      window.location.assign(path);
      return;
    }
    const before = this.#snapshot();
    this.#applySnapshot(
      routeHistory.transitionRouteHistoryState(previous, next, before, this.#activeUserId, options),
    );
    if (this.#memory) {
      this.route = next;
      return;
    }
    const shown = this.#writes > 0 ? this.#heading : `${location.pathname}${location.search}`;
    if (path !== shown) {
      const replace = options.replace === true;
      const entryKey = replace
        ? (this.#currentEntryKey ?? routeHistory.nextEntryKey())
        : routeHistory.nextEntryKey();
      this.#currentEntryKey = entryKey;
      const nextState = routeHistory.buildRouteHistoryState(next, this.#snapshot(), entryKey);
      this.#writes += 1;
      this.#heading = path;
      back.afterOwnSteps(() => {
        const released = back.releaseOverlayEntries();
        const stepsToDrop = replace ? released : released - 1;
        if (stepsToDrop > 0) {
          back.stepBackThen(stepsToDrop, () => {
            this.#writes -= 1;
            history.replaceState(nextState, '', path);
          });
          return;
        }
        this.#writes -= 1;
        if (replace || released > 0) history.replaceState(nextState, '', path);
        else history.pushState(nextState, '', path);
      });
    } else {
      const diaryPatch = routeHistory.samePathDiaryPatch(next, before, this.#snapshot(), options);
      if (diaryPatch) this.#patchCurrentState(diaryPatch);
    }
    this.route = next;
    // A newer build is there: the step is written as any other, then the page is loaded
    // anew on the entry the history is on, where one in this page would go on asking for
    // chunks that are gone. Its history state comes back with it.
    if (path !== shown && !options.replace && updated.current) void reloadOnce(back.afterOwnSteps);
  }

  openContainer(container: ContainerPlace): void {
    this.go(paths.placeRoute(container));
  }

  openPage(pageId: string | undefined, options: { replace?: boolean } = {}): void {
    if (this.route.kind !== 'wiki') return;
    this.go({ workspaceId: this.route.workspaceId, wikiId: this.route.wikiId, pageId }, options);
  }

  openJournalEntry(entryId: string | undefined, options: { replace?: boolean } = {}): void {
    if (this.route.kind !== 'journal') return;
    this.go(
      { workspaceId: this.route.workspaceId, journalId: this.route.journalId, entryId },
      options,
    );
  }

  openDay(
    monthDay: string,
    options: { year?: string; reach?: number; replace?: boolean } = {},
  ): void {
    if (this.route.kind !== 'diary') return;
    this.go(
      {
        workspaceId: this.route.workspaceId,
        diaryId: this.route.diaryId,
        monthDay,
        ...(options.year ? { year: options.year } : {}),
      },
      {
        ...(options.replace !== undefined ? { replace: options.replace } : {}),
        ...(options.reach !== undefined ? { diaryReach: options.reach } : {}),
      },
    );
  }

  openUnit(unitId: string | undefined, options: { replace?: boolean } = {}): void {
    if (this.route.kind !== 'course') return;
    this.go(
      { workspaceId: this.route.workspaceId, courseId: this.route.courseId, unitId },
      options,
    );
  }

  /** Switches the active tab of the course shown (`units` clears `?tab=`). */
  openCourseTab(tab: CourseTab, options: { meetingId?: string; replace?: boolean } = {}): void {
    if (this.route.kind !== 'course') return;
    this.go(
      {
        workspaceId: this.route.workspaceId,
        courseId: this.route.courseId,
        unitId: this.route.unitId,
        ...(tab === 'units' ? {} : { courseTab: tab }),
        ...(tab === 'meetings' && options.meetingId ? { meetingId: options.meetingId } : {}),
      },
      options,
    );
  }

  openView(viewId: string): void {
    if (this.route.kind === 'shared') {
      this.go({ boardId: this.route.boardId, viewId, readToken: this.route.readToken });
    } else if (this.route.kind === 'board') {
      this.go({ workspaceId: this.route.workspaceId, boardId: this.route.boardId, viewId });
    }
  }

  openCard(cardId: string, options: { replace?: boolean } = {}): void {
    if (this.route.kind !== 'board' && this.route.kind !== 'shared') return;
    if (this.route.viewId === undefined || this.route.cardId === cardId) return;
    const hadCard = this.route.cardId !== undefined;
    const replace = options.replace === true;
    const fromBoard = hadCard ? this.#cardFromBoard : !replace;
    const depth = replace ? this.#cardDepth : hadCard ? this.#cardDepth + 1 : 1;
    this.go({ ...this.route, cardId }, { replace, cardStack: { depth, fromBoard } });
  }

  closeCard(): void {
    if (this.route.kind !== 'board' && this.route.kind !== 'shared') return;
    if (this.route.cardId === undefined) return;
    this.flushBoardSearch();
    const withoutCard = paths.settled({ ...this.route, cardId: undefined });
    const [depth, fromBoard] = [this.#cardDepth, this.#cardFromBoard];
    this.#cardDepth = 0;
    this.#cardFromBoard = false;
    if (this.#memory || depth <= 0) {
      this.go(withoutCard, { replace: true });
      return;
    }
    const path = paths.routePath(withoutCard, this.basePath);
    const entryKey = this.#currentEntryKey ?? routeHistory.nextEntryKey();
    if (!fromBoard) this.#currentEntryKey = entryKey;
    const nextState = fromBoard
      ? null
      : routeHistory.buildRouteHistoryState(withoutCard, this.#snapshot(), entryKey);
    this.route = withoutCard;
    this.#writes += 1;
    this.#heading = path;
    back.afterOwnSteps(() => {
      const steps =
        depth + Math.max(back.releaseOverlayEntries(), back.overlayDepth(history.state));
      if (fromBoard) {
        this.#writes -= 1;
        back.stepBack(steps);
      } else {
        back.stepBackThen(steps, () => {
          this.#writes -= 1;
          history.replaceState(nextState, '', path);
        });
      }
    });
  }
}
