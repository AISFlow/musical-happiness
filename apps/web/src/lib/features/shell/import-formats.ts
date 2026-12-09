/**
 * The formats an archive import offers (`ArchiveImportSection.svelte`): the files each
 * one's picker takes, its name, and what importing it makes.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { ImportFormat } from '$lib/state/import-types.ts';

/** The files the picker of each format offers, as `<input accept>` reads them. */
export const ACCEPT_BY_FORMAT: Record<ImportFormat, string> = {
  fvoci: '.fvoci,.zip,application/zip',
  trello: '.json,application/json',
  notion: '.zip,application/zip',
  obsidian: '.zip,application/zip',
  evernote: '.enex,application/enex+xml,application/xml,text/xml',
  keep: '.zip,application/zip',
  bear: '.bear2bk,.textpack,.textbundle,.zip,application/zip',
  applenotes: '.zip,application/zip',
  logseq: '.zip,application/zip',
  roam: '.json,.zip,application/json,application/zip',
};

/** The formats whose export is a folder, which can be chosen as one and packed here. */
export const FOLDER_FORMATS: readonly ImportFormat[] = ['notion', 'obsidian'];

/** The name of each format where the import is chosen. */
export const FORMAT_LABELS: Record<ImportFormat, () => string> = {
  fvoci: m.shell_import_format_fvoci,
  trello: m.shell_import_format_trello,
  notion: m.shell_import_format_notion,
  obsidian: m.shell_import_format_obsidian,
  evernote: m.shell_import_format_evernote,
  keep: m.shell_import_format_keep,
  bear: m.shell_import_format_bear,
  applenotes: m.shell_import_format_applenotes,
  logseq: m.shell_import_format_logseq,
  roam: m.shell_import_format_roam,
};

/** What an import of `format` makes in the workspace named `workspace`. */
export function importHint(format: ImportFormat, workspace: string): string {
  switch (format) {
    case 'trello':
      return m.shell_import_hint_trello({ workspace });
    case 'notion':
      return m.shell_import_hint_notion({ workspace });
    case 'obsidian':
      return m.shell_import_hint_obsidian({ workspace });
    case 'evernote':
      return m.shell_import_hint_evernote({ workspace });
    case 'keep':
      return m.shell_import_hint_keep({ workspace });
    case 'bear':
      return m.shell_import_hint_bear({ workspace });
    case 'applenotes':
      return m.shell_import_hint_applenotes({ workspace });
    case 'logseq':
      return m.shell_import_hint_logseq({ workspace });
    case 'roam':
      return m.shell_import_hint_roam({ workspace });
    default:
      return m.shell_import_hint({ workspace });
  }
}
