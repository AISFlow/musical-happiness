/**
 * The address and the workspace shown, kept together: the root address goes
 * to the workspace the reader starts in (`Workspace.firstChoice`), another
 * workspace in the address (a link, back or forward) is entered, and the one
 * entered is the one to come back to on this browser. Called while the app's
 * component is made: the effects are that component's.
 */
import { firstChoiceOf, isOpen } from '$lib/state/workspace-entry.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { rememberWorkspace } from './last-workspace.ts';
import { workspaceIdOf, type Router } from './router.svelte.ts';

function isNonSpaceRoute(kind: Router['route']['kind']): boolean {
  return kind === 'meTime' || kind === 'todayHub';
}

/**
 * The workspace an entry without one in its path is shown in: the one `/today?ws=` names, or the
 * one the entry was left in by this account. Neither where it is not listed for the reader or
 * closed to the session.
 */
export function restorableWorkspace(
  router: Pick<Router, 'route' | 'historyWorkspaceId' | 'historyWorkspaceUserId'>,
  workspace: Pick<Workspace, 'workspaces' | 'me'>,
): string | undefined {
  const { route } = router;
  if (!isNonSpaceRoute(route.kind)) return undefined;
  const isOpenTo = (id: string | undefined): boolean =>
    workspace.workspaces.some((one) => one.id === id && isOpen(one));
  if (route.kind === 'todayHub' && isOpenTo(route.workspaceId)) return route.workspaceId;
  const stateUser = router.historyWorkspaceUserId;
  if (!stateUser || stateUser !== workspace.me?.id) return undefined;
  return isOpenTo(router.historyWorkspaceId) ? router.historyWorkspaceId : undefined;
}

function followNonSpaceRoutes(routerOf: () => Router, shown: () => Workspace | undefined): void {
  // Non-workspace routes (`/today`, `/me/time`): restore the open workspace recorded in history state.
  let restoreRetriedFor: Workspace['workspaces'] | undefined;
  let restoreTarget: string | undefined;
  $effect(() => {
    const [router, workspace] = [routerOf(), shown()];
    const route = router.route;
    if (workspace?.status !== 'ready') return;
    if (!isNonSpaceRoute(route.kind)) {
      restoreTarget = undefined;
      restoreRetriedFor = undefined;
      return;
    }
    const target = restorableWorkspace(router, workspace);
    if (target !== restoreTarget) {
      restoreTarget = target;
      restoreRetriedFor = undefined;
    }
    if (target) {
      if (workspace.asked !== target) {
        // Retry already spent for this server list revision; stay on the fallback workspace.
        if (restoreRetriedFor === workspace.workspaces) return;
        void workspace.enter(target);
        return;
      }
      if (workspace.entered === 'ready') {
        restoreRetriedFor = undefined;
        return;
      }
      if (workspace.entered === 'missing') {
        if (restoreRetriedFor !== workspace.workspaces) {
          restoreRetriedFor = workspace.workspaces;
          void workspace.enter(target, true);
          return;
        }
        const fallback = workspace.workspaces.find((one) => one.id !== target && isOpen(one))?.id;
        if (fallback) void workspace.enter(fallback);
      }
      return;
    }
    // The one the address names closed as it was entered: in one that is open, where there is one.
    const isNamed = route.kind === 'todayHub' && route.workspaceId === workspace.asked;
    if (isNamed && (workspace.entered === 'sso' || workspace.entered === 'password')) {
      const open = firstChoiceOf(workspace.workspaces.filter(isOpen), workspace.firstChoice());
      if (open) void workspace.enter(open);
      return;
    }
    const chosen = workspace.firstChoice();
    if (
      chosen &&
      (!workspace.asked || (workspace.entered === 'missing' && chosen !== workspace.asked))
    ) {
      void workspace.enter(chosen);
    }
  });

  // Stamp the active open workspace onto `/today` and `/me/time` entries (replaceState only, never pushes).
  $effect(() => {
    const [router, workspace] = [routerOf(), shown()];
    if (!isNonSpaceRoute(router.route.kind)) return;
    if (workspace?.status !== 'ready' || workspace.entered !== 'ready' || !workspace.info) return;
    const infoId = workspace.info.id;
    const listed = workspace.workspaces.find((one) => one.id === infoId);
    if (!listed || !isOpen(listed)) return;
    const isOwn =
      router.historyWorkspaceUserId !== undefined &&
      router.historyWorkspaceUserId === workspace.me?.id;
    const stamped = isOwn ? router.historyWorkspaceId : undefined;
    // Ready, it is the one the entry is shown in: one to restore is on its way by now (above), and
    // the stamp of one that closed, or is another's than the address names, is no longer true.
    if (stamped !== infoId) router.rememberHistoryWorkspace(infoId, workspace.me?.id);
  });
}

export function followAddress(routerOf: () => Router, shown: () => Workspace | undefined): void {
  // Keep the router aware of the signed-in user so non-workspace entries carry account ownership.
  $effect(() => {
    const [router, workspace] = [routerOf(), shown()];
    router.setActiveUser(workspace?.status === 'ready' ? workspace.me?.id : undefined);
  });

  followNonSpaceRoutes(routerOf, shown);

  // The root address: to the workspace the reader starts in, in its place.
  $effect(() => {
    const [router, workspace] = [routerOf(), shown()];
    if (workspace?.status !== 'ready' || router.route.kind !== 'home') return;
    const chosen = workspace.firstChoice();
    if (chosen) router.go({ workspaceId: chosen }, { replace: true });
  });

  // Another workspace in the address (or returning via Back after /org changes): entered.
  let checkedWorkspaces: Workspace['workspaces'] | undefined;
  $effect(() => {
    const workspace = shown();
    const asked = workspaceIdOf(routerOf().route);
    if (workspace?.status !== 'ready' || !asked) return;
    const workspacesChanged = workspace.workspaces !== checkedWorkspaces;
    checkedWorkspaces = workspace.workspaces;
    const listed = workspace.workspaces.find((one) => one.id === asked);
    const stale =
      workspacesChanged &&
      (listed
        ? (isOpen(listed) && workspace.entered === 'missing') ||
          (!isOpen(listed) && workspace.entered === 'ready')
        : workspace.entered === 'ready');
    if (asked !== workspace.asked || stale) {
      void workspace.enter(asked, stale);
    }
  });

  // The workspace entered is the one to come back to on this browser.
  $effect(() => {
    const workspace = shown();
    if (workspace?.entered === 'ready' && workspace.me && workspace.info) {
      rememberWorkspace(workspace.me.id, workspace.info.id);
    }
  });
}
