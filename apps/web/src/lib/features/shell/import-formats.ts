/**
 * What the import picker says of each format: the files its chooser accepts, whether a
 * folder can be chosen for it, its label, and the hint under it.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { ImportFormat } from '$lib/state/import-types.ts';

const ZIP = '.zip,application/zip';
const JSON_FILE = '.json,application/json';
const CSV_OR_JSON = `.csv,text/csv,${JSON_FILE}`;

/** The files the chooser offers for each format. */
export const ACCEPT_BY_FORMAT: Record<ImportFormat, string> = {
  fvoci: `.fvoci,${ZIP}`,
  trello: JSON_FILE,
  notion: ZIP,
  obsidian: ZIP,
  confluence: ZIP,
  jira: CSV_OR_JSON,
  linear: CSV_OR_JSON,
  github: JSON_FILE,
  asana: CSV_OR_JSON,
};

/** The formats whose export is a folder, which can be chosen as one and packed here. */
export const FOLDER_FORMATS: readonly ImportFormat[] = ['notion', 'obsidian'];

/** The label of each format in the picker. */
export const FORMAT_LABELS: Record<ImportFormat, () => string> = {
  fvoci: m.shell_import_format_fvoci,
  trello: m.shell_import_format_trello,
  notion: m.shell_import_format_notion,
  obsidian: m.shell_import_format_obsidian,
  confluence: m.shell_import_format_confluence,
  jira: m.shell_import_format_jira,
  linear: m.shell_import_format_linear,
  github: m.shell_import_format_github,
  asana: m.shell_import_format_asana,
};

const HINTS: Record<ImportFormat, (inputs: { workspace: string }) => string> = {
  fvoci: m.shell_import_hint,
  trello: m.shell_import_hint_trello,
  notion: m.shell_import_hint_notion,
  obsidian: m.shell_import_hint_obsidian,
  confluence: m.shell_import_hint_confluence,
  jira: m.shell_import_hint_jira,
  linear: m.shell_import_hint_linear,
  github: m.shell_import_hint_github,
  asana: m.shell_import_hint_asana,
};

/** What importing `format` into the workspace named `workspace` does. */
export function importHint(format: ImportFormat, workspace: string): string {
  return HINTS[format]({ workspace });
}
