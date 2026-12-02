/**
 * The versions of a file open in the studio, for its list (FileVersions.svelte)
 * and its saves: the same as a card's attachment has (features/card), with no
 * card. The reader may write them where they edit the container
 * (`myPermissions`).
 *
 * A file that went up to become a version and did not (somebody else wrote one
 * meanwhile) stays a file of the container, where the studio's list of
 * documents finds it: there is no card to attach it to, so `attachApart` has
 * nothing more to do.
 */
import type { VersionsSource } from '$lib/file-viewer/versions.svelte.ts';
import { versionRefusal } from '$lib/state/file-refusal.ts';
import { FILE_BEING_EDITED } from '$lib/state/file-versions.ts';
import { isBackendError, type Workspace } from '$lib/state/index.ts';

export interface StudioFile {
  readonly containerId: string;
  readonly fileId: string;
}

/** The versions of `file`; undefined where the backend keeps none. */
export function studioVersions(
  workspace: Workspace,
  file: StudioFile,
  canWrite: () => boolean,
): VersionsSource | undefined {
  const { backend } = workspace;
  const versions = backend.fileVersions;
  if (!versions) return undefined;
  const { containerId, fileId } = file;
  return {
    get canWrite() {
      return canWrite();
    },
    list: () => versions.list(containerId, fileId),
    bytes: (version, signal) => versions.bytes(containerId, fileId, version, signal),
    diff: (fromVersion, toVersion, signal) =>
      versions.diff(containerId, fileId, fromVersion, toVersion, signal),
    // Shown where every upload is, which says why one failed; one given up there says nothing.
    async upload(upload) {
      let given: AbortSignal | undefined;
      const uploaded = await workspace.transfers.upload({
        file: upload,
        send: (options) => {
          given = options.signal;
          return backend.upload(containerId, upload, options);
        },
      }).done;
      return uploaded ?? (given?.aborted ? 'stopped' : undefined);
    },
    add: (baseVersion, upload) => versions.add(containerId, fileId, baseVersion, upload),
    restore: (version, baseVersion) => versions.restore(containerId, fileId, version, baseVersion),
    attachApart: () => Promise.resolve(),
    refusalOf: versionRefusal,
    userName: (userId) => workspace.userName(userId),
    learnUsers: (userIds) => workspace.learnUsers(userIds),
    get me() {
      return workspace.me?.id;
    },
    lease: () => versions.lease(containerId, fileId),
    async holdLease(leaseId) {
      try {
        return await versions.holdLease(containerId, fileId, leaseId);
      } catch (error) {
        if (isBackendError(error) && error.reason === FILE_BEING_EDITED) return 'editing';
        throw error;
      }
    },
    releaseLease: (leaseId, keepalive) =>
      versions.releaseLease(containerId, fileId, leaseId, { keepalive }),
  };
}
