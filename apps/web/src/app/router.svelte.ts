/**
 * The address bar: which workspace, board, view and card are shown.
 *
 * Pure route parsing and formatting live in `route-path.ts`; this module holds
 * the reactive `Router` synced with `history` and `popstate`.
 */
import { takeFragmentToken, takeInviteToken } from '$lib/fragment-token.ts';
import {
  afterOwnSteps,
  overlayDepth,
  releaseOverlayEntries,
  stepBack,
  stepBackThen,
} from '$lib/layout/back.svelte.ts';
import { buildUrl, type ContainerPlace } from '$lib/logic/urls.ts';

import {
  ANY_VIEW,
  cardIdOf,
  isSharedRoute,
  NOWHERE,
  parseRoute,
  placeRoute,
  readBasePath,
  routePath,
  sameRoute,
  settled,
  shownContainerId,
  workspaceIdOf,
  type CourseTab,
  type Route,
  type RouteFields,
  type RouteTarget,
} from './route-path.ts';

export {
  ANY_VIEW,
  cardIdOf,
  isSharedRoute,
  parseRoute,
  placeRoute,
  readBasePath,
  routePath,
  sameRoute,
  shownContainerId,
  workspaceIdOf,
  type CourseTab,
  type Route,
  type RouteFields,
  type RouteTarget,
};

const WORKSPACE_STATE = 'fvociWorkspaceId';
const WORKSPACE_USER_STATE = 'fvociWorkspaceUserId';
const CARD_DEPTH_STATE = 'fvociCardDepth';
const CARD_FROM_BOARD_STATE = 'fvociCardFromBoard';
const BOARD_SEARCH_STATE = 'fvociBoardSearch';
const DIARY_REACH_STATE = 'fvociDiaryReach';

function fragmentScopeOf(route: Route): string | undefined {
  if (route.kind === 'passwordReset') return 'reset-password';
  if (route.kind === 'emailVerify') return 'verify-email';
  if (route.kind === 'emailConfirm') return 'confirm-email';
  if (route.kind === 'emailRevert') return 'revert-email';
  return undefined;
}

const stateObject = (state: unknown): Record<string, unknown> | undefined =>
  typeof state === 'object' && state !== null ? (state as Record<string, unknown>) : undefined;

const readStringField = (state: unknown, key: string): string | undefined => {
  const value = stateObject(state)?.[key];
  return typeof value === 'string' && value !== '' ? value : undefined;
};

const readIntField = (state: unknown, key: string, min: number): number | undefined => {
  const value = stateObject(state)?.[key];
  return typeof value === 'number' && Number.isInteger(value) && value >= min ? value : undefined;
};

function sameBoardView(a: Route, b: Route): boolean {
  if (a.kind === 'board' && b.kind === 'board') {
    return a.workspaceId === b.workspaceId && a.boardId === b.boardId && a.viewId === b.viewId;
  }
  return (
    a.kind === 'shared' &&
    b.kind === 'shared' &&
    a.boardId === b.boardId &&
    a.readToken === b.readToken &&
    a.viewId === b.viewId
  );
}

const sameDiaryDay = (a: Route, b: Route): boolean =>
  a.kind === 'diary' &&
  b.kind === 'diary' &&
  a.workspaceId === b.workspaceId &&
  a.diaryId === b.diaryId &&
  a.monthDay === b.monthDay;

interface GoOptions {
  replace?: boolean;
  cardStack?: { readonly depth: number; readonly fromBoard: boolean };
  diaryReach?: number;
}

export class Router {
  readonly basePath: string;
  route = $state.raw<Route>(NOWHERE);
  /** Invitation token captured and stripped from `/invite/<token>` once on route settlement. */
  invitation = $state('');
  /**
   * One-time `#token` captured and stripped on auth screens (`passwordReset`,
   * `emailVerify`, `emailConfirm`, `emailRevert`). Wrapped in a fresh object
   * per link opening so `{#key router.fragment}` remounts even when the same
   * link is opened a second time in the same tab.
   */
  fragment = $state.raw<{ readonly token: string }>({ token: '' });
  /** Workspace ID recorded on the current non-workspace route entry (`/today`, `/me/time`). */
  historyWorkspaceId = $state<string | undefined>(undefined);
  /** Account ID that recorded `historyWorkspaceId`, to prevent cross-account restoration. */
  historyWorkspaceUserId = $state<string | undefined>(undefined);
  /** View search query preserved on the current board history entry. */
  boardSearch = $state('');
  /** Earliest expanded year preserved on the current diary history entry. */
  diaryReach = $state<number | undefined>(undefined);
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- callback list, not rendered
  readonly #fragmentListeners = new Set<(opened: { readonly token: string }) => void>();
  /** Signed-in account ID, stored on non-workspace route entries alongside `fvociWorkspaceId`. */
  #activeUserId: string | undefined;
  /** Number of stacked card entries pushed in this card visit. */
  #cardDepth = 0;
  /** Whether the entry immediately beneath the card stack is the same board view without a card. */
  #cardFromBoard = false;
  /** Addresses that `go` has yet to write to the history, and the last of them. */
  #writes = 0;
  #heading: string | undefined;

  constructor(basePath: string) {
    this.basePath = basePath;
    const initial = parseRoute(location.pathname, basePath, location.search);
    this.route = this.#captureTokens(initial, true);
    this.#syncFromHistoryState(this.route, history.state);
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
      this.invitation = takeInviteToken(
        route.invitation,
        routePath({ kind: 'invite' }, this.basePath),
      );
      return { kind: 'invite' };
    }
    const scope = fragmentScopeOf(route);
    if (scope !== undefined && (initial || location.hash.length > 1)) {
      this.#takeRouteFragment(scope);
    }
    return route;
  }

  #syncFromHistoryState(route: Route, state: unknown): void {
    const nonSpace = route.kind === 'todayHub' || route.kind === 'meTime';
    this.historyWorkspaceId = nonSpace ? readStringField(state, WORKSPACE_STATE) : undefined;
    this.historyWorkspaceUserId = nonSpace
      ? readStringField(state, WORKSPACE_USER_STATE)
      : undefined;
    const onCard = cardIdOf(route) !== undefined;
    this.#cardDepth = onCard ? (readIntField(state, CARD_DEPTH_STATE, 0) ?? 0) : 0;
    this.#cardFromBoard = onCard && stateObject(state)?.[CARD_FROM_BOARD_STATE] === true;
    this.boardSearch =
      route.kind === 'board' || route.kind === 'shared'
        ? (readStringField(state, BOARD_SEARCH_STATE) ?? '')
        : '';
    this.diaryReach =
      route.kind === 'diary' ? readIntField(state, DIARY_REACH_STATE, 1) : undefined;
  }

  #buildRouteState(route: Route): Record<string, unknown> | null {
    const state: Record<string, unknown> = {};
    if (route.kind === 'todayHub' || route.kind === 'meTime') {
      if (this.historyWorkspaceId) state[WORKSPACE_STATE] = this.historyWorkspaceId;
      if (this.historyWorkspaceUserId) state[WORKSPACE_USER_STATE] = this.historyWorkspaceUserId;
    }
    if (cardIdOf(route) !== undefined) {
      if (this.#cardDepth > 0) state[CARD_DEPTH_STATE] = this.#cardDepth;
      if (this.#cardFromBoard) state[CARD_FROM_BOARD_STATE] = true;
    }
    if ((route.kind === 'board' || route.kind === 'shared') && this.boardSearch !== '') {
      state[BOARD_SEARCH_STATE] = this.boardSearch;
    }
    if (route.kind === 'diary' && this.diaryReach !== undefined) {
      state[DIARY_REACH_STATE] = this.diaryReach;
    }
    return Object.keys(state).length > 0 ? state : null;
  }

  #patchCurrentState(patch: Record<string, unknown>): void {
    const targetPath = this.#writes > 0 ? this.#heading : `${location.pathname}${location.search}`;
    afterOwnSteps(() => {
      if (targetPath !== undefined && `${location.pathname}${location.search}` !== targetPath) {
        return;
      }
      const merged = { ...stateObject(history.state), ...patch };
      const next = Object.fromEntries(
        Object.entries(merged).filter(([, value]) => value !== undefined),
      );
      const cleaned = Object.keys(next).length > 0 ? next : null;
      history.replaceState(cleaned, '', `${location.pathname}${location.search}${location.hash}`);
    });
  }

  /** Stamps the active workspace onto the current `/today` or `/me/time` history entry without pushing. */
  rememberHistoryWorkspace(workspaceId: string, userId?: string): void {
    if (this.route.kind !== 'todayHub' && this.route.kind !== 'meTime') return;
    if (
      this.#writes === 0 &&
      this.historyWorkspaceId === workspaceId &&
      this.historyWorkspaceUserId === userId &&
      readStringField(history.state, WORKSPACE_STATE) === workspaceId &&
      readStringField(history.state, WORKSPACE_USER_STATE) === userId
    ) {
      return;
    }
    this.historyWorkspaceId = workspaceId;
    this.historyWorkspaceUserId = userId;
    this.#patchCurrentState({
      [WORKSPACE_STATE]: workspaceId,
      [WORKSPACE_USER_STATE]: userId,
    });
  }

  /** Updates the board view search query and records it on the current history entry. */
  setBoardSearch(search: string): void {
    if (this.route.kind !== 'board' && this.route.kind !== 'shared') return;
    if (this.boardSearch === search) return;
    this.boardSearch = search;
    this.#patchCurrentState({ [BOARD_SEARCH_STATE]: search || undefined });
  }

  /** Records the earliest expanded year on the current diary history entry without pushing. */
  setDiaryReach(year: number | undefined): void {
    if (this.route.kind !== 'diary') return;
    const next = year !== undefined && Number.isInteger(year) && year > 0 ? year : undefined;
    if (this.diaryReach === next) return;
    this.diaryReach = next;
    this.#patchCurrentState({ [DIARY_REACH_STATE]: next });
  }

  /** Starts following the back, forward, and same-document fragment navigations. */
  listen(): () => void {
    const onPopState = (): void => {
      if (this.#writes > 0) return;
      const parsed = parseRoute(location.pathname, this.basePath, location.search);
      const next = this.#captureTokens(parsed);
      this.#syncFromHistoryState(next, history.state);
      const now = this.route;
      if (sameRoute(next, now)) return;
      this.route = next;
    };
    const onHashChange = (): void => {
      const scope = fragmentScopeOf(this.route);
      if (scope !== undefined && location.hash.length > 1) {
        this.#takeRouteFragment(scope);
      }
    };
    window.addEventListener('popstate', onPopState);
    window.addEventListener('hashchange', onHashChange);
    return () => {
      window.removeEventListener('popstate', onPopState);
      window.removeEventListener('hashchange', onHashChange);
    };
  }

  href(route: RouteTarget): string {
    return routePath(route, this.basePath);
  }

  /** The address of the page of an invitation, by its token. */
  inviteHref(token: string): string {
    return buildUrl(`/invite/${encodeURIComponent(token)}`, this.basePath);
  }

  /** Loads the page anew at a route (signing out, another account signing in). */
  restart(route: RouteTarget, options: { replace?: boolean; query?: string } = {}): void {
    const released = releaseOverlayEntries();
    const address = this.href(route) + (options.query ? `?${options.query}` : '');
    if (released > 1) {
      stepBack(released - 1);
      afterOwnSteps(() => {
        window.location.replace(address);
      });
      return;
    }
    if (released > 0 || options.replace) window.location.replace(address);
    else window.location.assign(address);
  }

  #transitionContext(previous: Route, next: Route, options: GoOptions): void {
    if (next.kind === 'todayHub' || next.kind === 'meTime') {
      const inherited = workspaceIdOf(previous) ?? this.historyWorkspaceId;
      this.historyWorkspaceId = inherited;
      this.historyWorkspaceUserId = inherited
        ? (this.#activeUserId ?? this.historyWorkspaceUserId)
        : undefined;
    } else {
      this.historyWorkspaceId = undefined;
      this.historyWorkspaceUserId = undefined;
    }

    if (!sameBoardView(next, previous)) this.boardSearch = '';

    if (next.kind === 'diary' && options.diaryReach !== undefined) {
      this.diaryReach =
        Number.isInteger(options.diaryReach) && options.diaryReach > 0
          ? options.diaryReach
          : undefined;
    } else if (!(options.replace === true && sameDiaryDay(next, previous))) {
      this.diaryReach = undefined;
    }

    if (cardIdOf(next) === undefined) {
      this.#cardDepth = 0;
      this.#cardFromBoard = false;
    } else if (options.cardStack) {
      this.#cardDepth = options.cardStack.depth;
      this.#cardFromBoard = options.cardStack.fromBoard;
    } else if (!(
      options.replace === true &&
      cardIdOf(previous) !== undefined &&
      shownContainerId(next) === shownContainerId(previous)
    )) {
      this.#cardDepth = 0;
      this.#cardFromBoard = false;
    }
  }

  /** Goes to a route. `replace` puts it in place of the current entry instead of after it. */
  go(route: RouteTarget, options: GoOptions = {}): void {
    const previous = this.route;
    const next = this.#captureTokens(settled(route));
    const path = routePath(next, this.basePath);
    if (isSharedRoute(next) !== isSharedRoute(previous)) {
      window.location.assign(path);
      return;
    }
    this.#transitionContext(previous, next, options);
    const nextState = this.#buildRouteState(next);
    const here = `${location.pathname}${location.search}`;
    const shown = this.#writes > 0 ? this.#heading : here;
    if (path !== shown) {
      this.#writes += 1;
      this.#heading = path;
      const replace = options.replace === true;
      afterOwnSteps(() => {
        const released = releaseOverlayEntries();
        const stepsToDrop = replace ? released : released - 1;
        if (stepsToDrop > 0) {
          stepBackThen(stepsToDrop, () => {
            this.#writes -= 1;
            history.replaceState(nextState, '', path);
          });
          return;
        }
        this.#writes -= 1;
        if (replace || released > 0) history.replaceState(nextState, '', path);
        else history.pushState(nextState, '', path);
      });
    } else if (next.kind === 'diary' && options.diaryReach !== undefined) {
      this.#patchCurrentState({ [DIARY_REACH_STATE]: this.diaryReach });
    }
    this.route = next;
  }

  openContainer(container: ContainerPlace): void {
    this.go(placeRoute(container));
  }

  openPage(pageId: string | undefined, options: { replace?: boolean } = {}): void {
    if (this.route.kind !== 'wiki') return;
    this.go({ workspaceId: this.route.workspaceId, wikiId: this.route.wikiId, pageId }, options);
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
    const withoutCard = settled({ ...this.route, cardId: undefined });
    const [depth, fromBoard] = [this.#cardDepth, this.#cardFromBoard];
    this.#cardDepth = 0;
    this.#cardFromBoard = false;
    if (depth <= 0) {
      this.go(withoutCard, { replace: true });
      return;
    }
    const path = routePath(withoutCard, this.basePath);
    const nextState = fromBoard ? null : this.#buildRouteState(withoutCard);
    this.route = withoutCard;
    this.#writes += 1;
    this.#heading = path;
    afterOwnSteps(() => {
      const steps = depth + Math.max(releaseOverlayEntries(), overlayDepth(history.state));
      if (fromBoard) {
        this.#writes -= 1;
        stepBack(steps);
      } else {
        stepBackThen(steps, () => {
          this.#writes -= 1;
          history.replaceState(nextState, '', path);
        });
      }
    });
  }
}
