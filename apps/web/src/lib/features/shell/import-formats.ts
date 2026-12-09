/**
 * What the workspace import says of each format it takes: the files its picker offers,
 * whether a folder may be chosen, its name in the format list, and the hint under it.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { WorkspaceImportFormat } from '$lib/state/import-types.ts';

/** The `accept` of the file picker for each format. */
export const ACCEPT_BY_FORMAT: Record<WorkspaceImportFormat, string> = {
  fvoci: '.fvoci,.zip,application/zip',
  trello: '.json,application/json',
  notion: '.zip,application/zip',
  obsidian: '.zip,application/zip',
  ics: '.ics,.ical,text/calendar',
  todoist: '.csv,.json,text/csv,application/json',
  ticktick: '.csv,.json,text/csv,application/json',
  mstodo: '.csv,.json,text/csv,application/json',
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
};

/** What an import of `format` makes in the workspace named `workspace`. */
export function importHint(format: WorkspaceImportFormat, workspace: string): string {
  switch (format) {
    case 'trello':
      return m.shell_import_hint_trello({ workspace });
    case 'notion':
      return m.shell_import_hint_notion({ workspace });
    case 'obsidian':
      return m.shell_import_hint_obsidian({ workspace });
    case 'ics':
      return m.shell_import_hint_ics({ workspace });
    case 'todoist':
      return m.shell_import_hint_todoist({ workspace });
    case 'ticktick':
      return m.shell_import_hint_ticktick({ workspace });
    case 'mstodo':
      return m.shell_import_hint_mstodo({ workspace });
    case 'fvoci':
      return m.shell_import_hint({ workspace });
  }
}
