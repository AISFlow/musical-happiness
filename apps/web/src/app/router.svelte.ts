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

/** The address the history is on. */
const written = (): string => `${location.pathname}${location.search}`;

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
  #heading = '';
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
      this.#applySnapshot(routeHistory.readRouteHistoryState(this.route, history.state));
      this.#currentEntryKey = routeHistory.stampInitialHistoryEntry(this.route);
    }
  }

  /** Records the active signed-in user ID for history-state ownership checks. */
  setActiveUser(userId: string | undefined): void {
    this.#activeUserId = userId;
    // `/today?ws=` asks for its workspace as a stamped entry does (`restorableWorkspace`).
    const asked = this.route.kind === 'todayHub' ? this.route.workspaceId : undefined;
    if (asked && userId) this.rememberHistoryWorkspace(asked, userId);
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

  /** The address shown: the one the history is on, or on its way to. */
  #address(): string {
    return this.#writes > 0 ? this.#heading : written();
  }

  #patchCurrentState(patch: Record<string, unknown>, path = this.#address()): void {
    back.afterOwnSteps(() => {
      if (written() === path) routeHistory.safePatchCurrentHistoryState(patch);
    });
  }

  /** Patches the entry with what it does not hold yet: a browser limits how often it is written. */
  #keepOnEntry(patch: Record<string, unknown>): void {
    if (this.#memory) return;
    const held = routeHistory.stateObject(history.state) ?? {};
    const isHeld = Object.entries(patch).every(([key, value]) => held[key] === value);
    if (this.#writes > 0 || !isHeld) this.#patchCurrentState(patch);
  }

  /** Writes the history at `path`, after the steps asked for before; `step` says when it did. */
  #write(path: string, step: (wrote: () => void) => void): void {
    this.#writes += 1;
    this.#heading = path;
    back.afterOwnSteps(() => {
      step(() => {
        this.#writes -= 1;
      });
    });
  }

  #cancelBoardSearchStamp(): void {
    clearTimeout(this.#searchStampTimer);
    this.#searchStampTimer = undefined;
    this.#searchStampPending = undefined;
  }

  /** Immediately writes any pending coalesced board search query onto the current history entry. */
  flushBoardSearch(immediate = false): void {
    const pending = this.#searchStampPending;
    this.#cancelBoardSearchStamp();
    if (!pending) return;
    this.#deferredSearch.delete(pending.entryKey);
    const patch = routeHistory.boardSearchPatch(pending.search, pending.userId);
    if (!immediate) this.#patchCurrentState(patch, pending.path);
    else if (written() === pending.path) routeHistory.safePatchCurrentHistoryState(patch);
  }

  /** Stamps the active workspace onto the current `/today` or `/me/time` history entry without pushing. */
  rememberHistoryWorkspace(workspaceId: string, userId?: string): void {
    if (this.route.kind !== 'todayHub' && this.route.kind !== 'meTime') return;
    this.historyWorkspaceId = workspaceId;
    this.historyWorkspaceUserId = userId;
    this.#keepOnEntry({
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
    const path = this.#address();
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
    this.diaryReach = routeHistory.normalizeDiaryReach(year);
    this.#keepOnEntry({ [routeHistory.DIARY_REACH_STATE]: this.diaryReach });
  }

  /** Records an inline opened diary year on `history.state` (restored on `popstate` only). */
  setDiaryOpenYear(year: string | undefined): void {
    if (this.route.kind !== 'diary') return;
    this.diaryOpenYear = routeHistory.normalizeDiaryYear(year);
    this.#keepOnEntry({ [routeHistory.DIARY_OPEN_YEAR_STATE]: this.diaryOpenYear });
  }

  /** Starts following the back, forward, pagehide, and same-document fragment navigations. */
  listen(): () => void {
    if (this.#memory) return () => undefined;
    const onPopState = (): void => {
      if (this.#writes > 0) return;
      if (this.#searchStampPending) this.#deferredSearch.save(this.#searchStampPending);
      this.#cancelBoardSearchStamp();
      const next = this.#captureTokens(
        paths.parseRoute(location.pathname, this.basePath, location.search),
      );
      const landedKey = routeHistory.readStringField(history.state, routeHistory.ENTRY_KEY_STATE);
      this.#currentEntryKey = landedKey;
      const snapshot = routeHistory.readRouteHistoryState(next, history.state, {
        restoreDiaryOpenYear: true,
      });
      this.#deferredSearch.restoreFor(next, landedKey, written(), snapshot);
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
    const listening = new AbortController();
    const { signal } = listening;
    window.addEventListener('popstate', onPopState, { signal });
    window.addEventListener('hashchange', onHashChange, { signal });
    window.addEventListener('pagehide', onPageHide, { signal });
    return () => {
      this.#cancelBoardSearchStamp();
      offBeforeOverlayPush();
      listening.abort();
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
      this.#applySnapshot(routeHistory.readRouteHistoryState(paths.NOWHERE, null));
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
    if (next.kind === 'todayHub' && next.workspaceId) {
      this.historyWorkspaceId = next.workspaceId;
      this.historyWorkspaceUserId = this.#activeUserId;
    }
    if (this.#memory) {
      this.route = next;
      return;
    }
    const shown = this.#address();
    if (path !== shown) {
      const replace = options.replace === true;
      const kept = replace ? this.#currentEntryKey : undefined;
      const entryKey = (this.#currentEntryKey = kept ?? routeHistory.nextEntryKey());
      const nextState = routeHistory.buildRouteHistoryState(next, this.#snapshot(), entryKey);
      this.#write(path, (wrote) => {
        const released = back.releaseOverlayEntries();
        const stepsToDrop = replace ? released : released - 1;
        const write = (): void => {
          wrote();
          if (replace || released > 0) history.replaceState(nextState, '', path);
          else history.pushState(nextState, '', path);
        };
        if (stepsToDrop > 0) back.stepBackThen(stepsToDrop, write);
        else write();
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
    this.go({ ...this.route, pageId }, options);
  }

  openJournalEntry(entryId: string | undefined, options: { replace?: boolean } = {}): void {
    if (this.route.kind !== 'journal') return;
    this.go({ ...this.route, entryId }, options);
  }

  openDay(
    monthDay: string,
    options: { year?: string; reach?: number; replace?: boolean } = {},
  ): void {
    if (this.route.kind !== 'diary') return;
    const { year, reach, replace } = options;
    this.go(
      { ...this.route, monthDay, year },
      {
        ...(replace !== undefined ? { replace } : {}),
        ...(reach !== undefined ? { diaryReach: reach } : {}),
      },
    );
  }

  openUnit(unitId: string | undefined, options: { replace?: boolean } = {}): void {
    if (this.route.kind !== 'course') return;
    this.go({ ...this.route, unitId, courseTab: undefined }, options);
  }

  /** Switches the active tab of the course shown (`units` clears `?tab=`). */
  openCourseTab(tab: CourseTab, options: { meetingId?: string; replace?: boolean } = {}): void {
    if (this.route.kind !== 'course') return;
    const courseTab = tab === 'units' ? undefined : tab;
    this.go({ ...this.route, courseTab, meetingId: options.meetingId }, options);
  }

  openView(viewId: string): void {
    if (this.route.kind !== 'board' && this.route.kind !== 'shared') return;
    this.go({ ...this.route, viewId, cardId: undefined });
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
    const entryKey = (this.#currentEntryKey ??= routeHistory.nextEntryKey());
    const nextState = routeHistory.buildRouteHistoryState(withoutCard, this.#snapshot(), entryKey);
    this.route = withoutCard;
    this.#write(path, (wrote) => {
      const steps =
        depth + Math.max(back.releaseOverlayEntries(), back.overlayDepth(history.state));
      if (fromBoard) {
        wrote();
        back.stepBack(steps);
        return;
      }
      back.stepBackThen(steps, () => {
        wrote();
        history.replaceState(nextState, '', path);
      });
    });
  }
}
