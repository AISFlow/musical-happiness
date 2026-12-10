/**
 * What the workspace import says of each format it takes: the files its picker offers,
 * whether a folder may be chosen, its name in the format list, and the hint under it.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { WorkspaceImportFormat } from '$lib/state/import-types.ts';

const ZIP = '.zip,application/zip';
const JSON_FILE = '.json,application/json';
const CSV_OR_JSON = `.csv,text/csv,${JSON_FILE}`;
const TASKS = '.csv,.json,text/csv,application/json';

/** The `accept` of the file picker for each format. */
export const ACCEPT_BY_FORMAT: Record<WorkspaceImportFormat, string> = {
  fvoci: `.fvoci,${ZIP}`,
  trello: JSON_FILE,
  notion: ZIP,
  obsidian: ZIP,
  ics: '.ics,.ical,text/calendar',
  todoist: TASKS,
  ticktick: TASKS,
  mstodo: TASKS,
  confluence: ZIP,
  jira: CSV_OR_JSON,
  linear: CSV_OR_JSON,
  github: JSON_FILE,
  asana: CSV_OR_JSON,
};

/** The formats whose export is a folder, which can be chosen as one and packed here. */
export const FOLDER_FORMATS: readonly WorkspaceImportFormat[] = ['notion', 'obsidian'];

/** The name of each format in the list. */
export const FORMAT_LABELS: Record<WorkspaceImportFormat, () => string> = {
  fvoci: m.shell_import_format_fvoci,
  trello: m.shell_import_format_trello,
  notion: m.shell_import_format_notion,
  obsidian: m.shell_import_format_obsidian,
  ics: m.shell_import_format_ics,
  todoist: m.shell_import_format_todoist,
  ticktick: m.shell_import_format_ticktick,
  mstodo: m.shell_import_format_mstodo,
  confluence: m.shell_import_format_confluence,
  jira: m.shell_import_format_jira,
  linear: m.shell_import_format_linear,
  github: m.shell_import_format_github,
  asana: m.shell_import_format_asana,
};

const HINTS: Record<WorkspaceImportFormat, (inputs: { workspace: string }) => string> = {
  fvoci: m.shell_import_hint,
  trello: m.shell_import_hint_trello,
  notion: m.shell_import_hint_notion,
  obsidian: m.shell_import_hint_obsidian,
  ics: m.shell_import_hint_ics,
  todoist: m.shell_import_hint_todoist,
  ticktick: m.shell_import_hint_ticktick,
  mstodo: m.shell_import_hint_mstodo,
  confluence: m.shell_import_hint_confluence,
  jira: m.shell_import_hint_jira,
  linear: m.shell_import_hint_linear,
  github: m.shell_import_hint_github,
  asana: m.shell_import_hint_asana,
};

/** What an import of `format` makes in the workspace named `workspace`. */
export function importHint(format: WorkspaceImportFormat, workspace: string): string {
  return HINTS[format]({ workspace });
}
