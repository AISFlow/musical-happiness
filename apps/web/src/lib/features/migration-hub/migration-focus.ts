/**
 * The academic format a quick-import link opened the Migration Hub for (a course's
 * `.imscc`, the library's EndNote export, the flashcards' Anki deck). The link sets it
 * just before it navigates and the hub takes it once as it opens, so a later visit
 * starts plain; a link opened in a new tab carries none, as the route holds no more
 * than the workspace.
 */
import type { MigrationFormat } from '$lib/state/migration-types.ts';

export type AcademicFormat = Extract<MigrationFormat, 'anki' | 'bibliography' | 'common_cartridge'>;

export const ACADEMIC_FORMATS: readonly AcademicFormat[] = [
  'anki',
  'bibliography',
  'common_cartridge',
];

let pending: AcademicFormat | undefined;

/** Has the next hub that opens show `format` first. */
export function focusNextMigration(format: AcademicFormat): void {
  pending = format;
}

/** The format a link asked the hub to show, once. */
export function takeMigrationFocus(): AcademicFormat | undefined {
  const format = pending;
  pending = undefined;
  return format;
}

/** `format` if it is one of the academic formats. */
export function academicFormatOf(format: MigrationFormat | undefined): AcademicFormat | undefined {
  return ACADEMIC_FORMATS.find((academic) => academic === format);
}
