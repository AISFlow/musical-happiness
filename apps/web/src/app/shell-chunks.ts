/**
 * Deferred UI chunks loaded by `WorkspaceShellHost` only when their surfaces
 * (account settings, password notices, board forms, org deletion/reconsent banners) open.
 */
import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

export const shellChunks = {
  passwordNotice: new LazyChunk(() => import('./PasswordNoticeHost.svelte')),
  boardForms: new LazyChunk(() => import('$lib/features/forms/BoardFormsSection.svelte')),
  orgDeletionBanner: new LazyChunk(
    () => import('$lib/features/organization/OrgDeletionBanner.svelte'),
  ),
  reconsentBanner: new LazyChunk(() => import('$lib/features/account/ReconsentBanner.svelte')),
};
