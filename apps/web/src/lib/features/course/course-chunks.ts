/**
 * Shared `LazyChunk` singletons for secondary course tabs and dialogs
 * (`CourseScheduleTab`, `CourseMeetingsTab`, `CourseExamsTab`,
 * `CourseMeetingDialog`, `CourseExamDialog`, `CourseScheduleDialog`,
 * `BulkLectureDialog`, `CourseSettingsDialog`), loaded on demand so
 * `CoursePage` opens straight into Units without bundling them.
 */
import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

export const courseScheduleTabChunk = new LazyChunk(() => import('./CourseScheduleTab.svelte'));
export const courseMeetingsTabChunk = new LazyChunk(() => import('./CourseMeetingsTab.svelte'));
export const courseExamsTabChunk = new LazyChunk(() => import('./CourseExamsTab.svelte'));
export const courseMeetingDialogChunk = new LazyChunk(() => import('./CourseMeetingDialog.svelte'));
export const courseExamDialogChunk = new LazyChunk(() => import('./CourseExamDialog.svelte'));
export const courseScheduleDialogChunk = new LazyChunk(
  () => import('./CourseScheduleDialog.svelte'),
);
export const bulkLectureDialogChunk = new LazyChunk(() => import('./BulkLectureDialog.svelte'));
export const courseSettingsDialogChunk = new LazyChunk(
  () => import('./CourseSettingsDialog.svelte'),
);
