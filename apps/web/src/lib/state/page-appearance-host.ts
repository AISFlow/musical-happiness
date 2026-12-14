/**
 * Connects `PageBannerHeader.svelte` and `CardBody.svelte` to the lazy
 * `Backend.pageAppearances` API while keeping personal spaces and diaries at 0%
 * outbound bookmark egress on the client as well as the server.
 */
import type {
  AppearanceTargetKind,
  PageBannerHost,
  UnfurledBookmark,
} from '../logic/appearance.ts';

import { reasonLine } from './problem-line.ts';
import { isOwnSpace } from './workspace-types.ts';
import type { Workspace } from './workspace.svelte.ts';

const resolvedApis = new WeakMap<
  NonNullable<Workspace['backend']['pageAppearances']>,
  Awaited<ReturnType<NonNullable<Workspace['backend']['pageAppearances']>>>
>();

/** Where writes go once the reader has joined: an open board's (`BoardStore.writeJoined`). */
interface JoiningContainer {
  writeJoined<T>(write: () => Promise<T>): Promise<T>;
}

/**
 * The host of a board's, card's or page's banner. A write on an open board the reader
 * has not joined joins it first (`container`), as their other first writes there do: an
 * appearance is written by the board's members alone.
 */
export function pageAppearanceHost(
  workspace: Pick<Workspace, 'backend'>,
  workspaceId: string | undefined,
  targetKind: AppearanceTargetKind,
  targetId: string,
  container?: JoiningContainer,
): PageBannerHost | undefined {
  const loader = workspace.backend.pageAppearances;
  if (!loader || !workspaceId) return undefined;
  const joined = <T>(write: () => Promise<T>): Promise<T> =>
    container ? container.writeJoined(write) : write();
  return {
    load: async (signal) => {
      const api = await loader();
      resolvedApis.set(loader, api);
      return api.get(workspaceId, targetKind, targetId, signal);
    },
    save: async (input) => {
      const api = await loader();
      resolvedApis.set(loader, api);
      return joined(() => api.put(workspaceId, targetKind, targetId, input));
    },
    clear: async () => {
      const api = await loader();
      resolvedApis.set(loader, api);
      await joined(() => api.remove(workspaceId, targetKind, targetId));
    },
    uploadCover: async (file) => {
      const api = await loader();
      resolvedApis.set(loader, api);
      return joined(() => api.uploadCover(workspaceId, targetKind, targetId, file));
    },
    coverUrl: (appearance) => {
      if (appearance.coverKind !== 'blob') return undefined;
      return resolvedApis
        .get(loader)
        ?.coverUrl(workspaceId, targetKind, targetId, appearance.updatedAt);
    },
    reasonOf: reasonLine,
  };
}

/**
 * Returns a bookmark unfurl callback when outbound unfurling is permitted
 * (`of !== 'entry'` and not a personal space), or `undefined` so diaries and
 * personal spaces fall back directly to local URL parsing with zero network egress.
 */
export function bookmarkUnfurlerOf(
  workspace: Pick<Workspace, 'backend' | 'info'>,
  of: 'card' | 'page' | 'entry' | 'unit',
  containerId?: string,
): ((url: string) => Promise<UnfurledBookmark>) | undefined {
  const loader = workspace.backend.pageAppearances;
  const info = workspace.info;
  const workspaceId = info?.id;
  if (!loader || !workspaceId || of === 'entry' || isOwnSpace(info)) {
    return undefined;
  }
  return async (url: string) => {
    const api = await loader();
    return api.unfurlBookmark(workspaceId, url, containerId);
  };
}
