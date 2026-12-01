/**
 * The address and the workspace shown, kept together: the root address goes
 * to the workspace the reader starts in (`Workspace.firstChoice`), another
 * workspace in the address (a link, back or forward) is entered, and the one
 * entered is the one to come back to on this browser. Called while the app's
 * component is made: the effects are that component's.
 */
import { isOpen, type Workspace } from '$lib/state/index.ts';

import { rememberWorkspace } from './last-workspace.ts';
import { workspaceIdOf, type Router } from './router.svelte.ts';

function isNonSpaceRoute(kind: Router['route']['kind']): boolean {
  return kind === 'meTime' || kind === 'todayHub';
}

function restorableWorkspace(router: Router, workspace: Workspace): string | undefined {
  const remembered = router.historyWorkspaceId;
  if (!remembered) return undefined;
  const stateUser = router.historyWorkspaceUserId;
  if (stateUser && stateUser !== workspace.me?.id) return undefined;
  const listed = workspace.workspaces.find((one) => one.id === remembered);
  return listed && isOpen(listed) ? remembered : undefined;
}

export function followAddress(routerOf: () => Router, shown: () => Workspace | undefined): void {
  // Keep the router aware of the signed-in user so non-workspace entries carry account ownership.
  $effect(() => {
    const [router, workspace] = [routerOf(), shown()];
    router.setActiveUser(workspace?.status === 'ready' ? workspace.me?.id : undefined);
  });

  // The root address: to the workspace the reader starts in, in its place.
  // Non-workspace routes (`/today`, `/me/time`): restore the open workspace recorded in history state.
  $effect(() => {
    const [router, workspace] = [routerOf(), shown()];
    const route = router.route;
    if (workspace?.status !== 'ready') return;
    if (isNonSpaceRoute(route.kind)) {
      const target = restorableWorkspace(router, workspace);
      if (target) {
        if (workspace.asked !== target || workspace.entered === 'missing') {
          void workspace.enter(target, workspace.entered === 'missing');
        }
        return;
      }
      if (!workspace.asked) {
        const chosen = workspace.firstChoice();
        if (chosen) void workspace.enter(chosen);
      }
      return;
    }
    if (route.kind !== 'home') return;
    const chosen = workspace.firstChoice();
    if (chosen) router.go({ workspaceId: chosen }, { replace: true });
  });

  // Stamp the active open workspace onto `/today` and `/me/time` entries (replaceState only, never pushes).
  $effect(() => {
    const [router, workspace] = [routerOf(), shown()];
    if (!isNonSpaceRoute(router.route.kind)) return;
    if (workspace?.status !== 'ready' || workspace.entered !== 'ready' || !workspace.info) return;
    const infoId = workspace.info.id;
    const listed = workspace.workspaces.find((one) => one.id === infoId);
    if (!listed || !isOpen(listed)) return;
    const target = restorableWorkspace(router, workspace);
    if (target) {
      if (target === infoId && workspace.me && !router.historyWorkspaceUserId) {
        router.rememberHistoryWorkspace(infoId, workspace.me.id);
      }
      return;
    }
    if (
      !router.historyWorkspaceId ||
      (router.historyWorkspaceUserId !== undefined &&
        router.historyWorkspaceUserId !== workspace.me?.id)
    ) {
      router.rememberHistoryWorkspace(infoId, workspace.me?.id);
    }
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
