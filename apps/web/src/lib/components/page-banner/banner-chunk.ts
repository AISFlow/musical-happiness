/**
 * Shared lazy chunk for `PageBannerHeader.svelte` so pre-auth, shell, board,
 * and wiki entry bundles carry zero bytes of cover-banner UI until mounted.
 */
import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

export const pageBannerChunk = new LazyChunk(() => import('./PageBannerHeader.svelte'));
