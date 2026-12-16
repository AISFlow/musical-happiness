/**
 * Shared `LazyChunk` singleton for `ManagedContainer.svelte`, keeping missing
 * or joinable-only container screens out of `BoardPage`, `CoursePage`,
 * `WikiPage`, and `JournalPage` initial chunks.
 */
import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

export const managedContainerChunk = new LazyChunk(() => import('./ManagedContainer.svelte'));
