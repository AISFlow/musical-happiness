/**
 * Shared `LazyChunk` singletons for rarely opened wiki/course dialogs
 * (`MovePageDialog`, `WikiSettingsDialog`), loaded on first open so `WikiPage`,
 * `CoursePage`, and `JournalPage` keep their initial chunks lean.
 *
 * A page shown as slides is a feature of its own (`wiki-slides`), which this
 * one may not import: the app gives its chunk to a wiki's screen
 * (`provideSlidesChunk`), and `PageView` offers it to the page's menu.
 */
import { createContext, type Component } from 'svelte';

import { LazyChunk } from '$lib/chunk-reload.svelte.ts';
import type { PageStore } from '$lib/state/page.svelte.ts';
import type { WikiPage } from '$lib/state/wiki-types.ts';

export const movePageDialogChunk = new LazyChunk(() => import('./MovePageDialog.svelte'));
export const wikiSettingsDialogChunk = new LazyChunk(() => import('./WikiSettingsDialog.svelte'));
export const importDocumentDialogChunk = new LazyChunk(
  () => import('./ImportDocumentDialog.svelte'),
);

/** What shows a page as slides (`WikiSlidesModal.svelte`). */
export type SlidesChunk = LazyChunk<
  Component<{ open: boolean; store: PageStore; page: WikiPage }, object, 'open'>
>;

/** Showing the page as slides, as its head and its menu ask for it. */
export interface PageSlides {
  /** Whether the page may be shown so: a wiki's page alone, never a diary's. */
  readonly offered: boolean;
  present(): void;
}

const [getSlidesChunk, setSlidesChunk, hasSlidesChunk] = createContext<SlidesChunk>();
const [getPageSlides, setPageSlides, hasPageSlides] = createContext<PageSlides>();

export const provideSlidesChunk = setSlidesChunk;
export const providePageSlides = setPageSlides;

/** What the app gave to show slides with; none where a page is drawn on its own. */
export const slidesChunk = (): SlidesChunk | undefined =>
  hasSlidesChunk() ? getSlidesChunk() : undefined;

/** The slides of the page a menu is in; none outside a page. */
export const pageSlides = (): PageSlides | undefined =>
  hasPageSlides() ? getPageSlides() : undefined;
