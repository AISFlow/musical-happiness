/**
 * Shared `LazyChunk` singleton for `BodyVersions.svelte`, keeping body version
 * browsing and document diffing out of `CardDialog`, `CoursePage`, and
 * `DiaryPage` until the reader opens Version History.
 */
import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

export const bodyVersionsChunk = new LazyChunk(() => import('./BodyVersions.svelte'));
