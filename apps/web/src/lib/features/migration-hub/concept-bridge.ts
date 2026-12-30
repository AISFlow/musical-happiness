/**
 * Source-to-fvoci Concept & Terminology Bridge definitions and source-tailored
 * 3-minute soft-landing tips (`Wave 29W`).
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { ContainerKind } from '$lib/logic/wire.ts';
import type { ImportCounts } from '$lib/state/import-types.ts';
import type {
  BridgeSourcePillKey,
  ConceptBridgeKey,
  MigrationTargetModule,
} from '$lib/state/migration-types.ts';

export interface ConceptPair {
  readonly source: string;
  readonly target: string;
}

export interface SourceBridgeGuide {
  readonly key: BridgeSourcePillKey;
  readonly label: string;
  readonly pairs: readonly ConceptPair[];
  readonly exportHint: string;
  readonly supportsFolder: boolean;
}

export const SOURCE_PILL_ORDER: readonly BridgeSourcePillKey[] = [
  'notion',
  'obsidian',
  'trello_jira_linear',
  'confluence_office',
  'evernote_keep_day_one',
  'spreadsheet_csv',
  'academic_lms',
];

export function bridgeGuideOf(key: BridgeSourcePillKey): SourceBridgeGuide {
  switch (key) {
    case 'notion':
      return {
        key,
        label: m.migrate_pill_notion(),
        pairs: [
          { source: m.migrate_notion_s1(), target: m.migrate_notion_t1() },
          { source: m.migrate_notion_s2(), target: m.migrate_notion_t2() },
          { source: m.migrate_notion_s3(), target: m.migrate_notion_t3() },
        ],
        exportHint: m.migrate_notion_export(),
        supportsFolder: true,
      };
    case 'obsidian':
      return {
        key,
        label: m.migrate_pill_obsidian(),
        pairs: [
          { source: m.migrate_obsidian_s1(), target: m.migrate_obsidian_t1() },
          { source: m.migrate_obsidian_s2(), target: m.migrate_obsidian_t2() },
          { source: m.migrate_obsidian_s3(), target: m.migrate_obsidian_t3() },
        ],
        exportHint: m.migrate_obsidian_export(),
        supportsFolder: true,
      };
    case 'trello_jira_linear':
      return {
        key,
        label: m.migrate_pill_trello(),
        pairs: [
          { source: m.migrate_trello_s1(), target: m.migrate_trello_t1() },
          { source: m.migrate_trello_s2(), target: m.migrate_trello_t2() },
          { source: m.migrate_trello_s3(), target: m.migrate_trello_t3() },
        ],
        exportHint: m.migrate_trello_export(),
        supportsFolder: false,
      };
    case 'confluence_office':
      return {
        key,
        label: m.migrate_pill_confluence(),
        pairs: [
          { source: m.migrate_confluence_s1(), target: m.migrate_confluence_t1() },
          { source: m.migrate_confluence_s2(), target: m.migrate_confluence_t2() },
          { source: m.migrate_confluence_s3(), target: m.migrate_confluence_t3() },
        ],
        exportHint: m.migrate_confluence_export(),
        supportsFolder: true,
      };
    case 'evernote_keep_day_one':
      return {
        key,
        label: m.migrate_pill_evernote(),
        pairs: [
          { source: m.migrate_evernote_s1(), target: m.migrate_evernote_t1() },
          { source: m.migrate_evernote_s2(), target: m.migrate_evernote_t2() },
          { source: m.migrate_evernote_s3(), target: m.migrate_evernote_t3() },
        ],
        exportHint: m.migrate_evernote_export(),
        supportsFolder: true,
      };
    case 'spreadsheet_csv':
      return {
        key,
        label: m.migrate_pill_spreadsheet(),
        pairs: [
          { source: m.migrate_spreadsheet_s1(), target: m.migrate_spreadsheet_t1() },
          { source: m.migrate_spreadsheet_s2(), target: m.migrate_spreadsheet_t2() },
          { source: m.migrate_spreadsheet_s3(), target: m.migrate_spreadsheet_t3() },
        ],
        exportHint: m.migrate_spreadsheet_export(),
        supportsFolder: false,
      };
    case 'academic_lms':
      return {
        key,
        label: m.migrate_pill_academic(),
        pairs: [
          { source: m.migrate_academic_s1(), target: m.migrate_academic_t1() },
          { source: m.migrate_academic_s2(), target: m.migrate_academic_t2() },
          { source: m.migrate_academic_s3(), target: m.migrate_academic_t3() },
        ],
        exportHint: m.migrate_academic_export(),
        supportsFolder: false,
      };
  }
}

export function pillForBridgeKey(
  detected: ConceptBridgeKey,
  current: BridgeSourcePillKey,
): BridgeSourcePillKey {
  return detected === 'fvoci' ? current : detected;
}

/** What a new space is called; no import makes a trip. */
export const kindLabelOf = (kind: ContainerKind): string =>
  moduleLabelOf(kind === 'trip' ? 'board' : kind);

export function moduleLabelOf(mod: MigrationTargetModule): string {
  switch (mod) {
    case 'board':
      return m.migrate_module_board();
    case 'wiki':
      return m.migrate_module_wiki();
    case 'diary':
      return m.migrate_module_diary();
    case 'journal':
      return m.migrate_module_journal();
    case 'reader':
      return m.migrate_module_reader();
    case 'library':
      return m.migrate_module_library();
    case 'flashcards':
      return m.migrate_module_flashcards();
    case 'course':
      return m.migrate_module_course();
  }
}

export function tipsForBridgeKey(key: ConceptBridgeKey, hasBoards: boolean): readonly string[] {
  if (key === 'trello_jira_linear' || key === 'spreadsheet_csv' || hasBoards) {
    return [m.migrate_tip_search(), m.migrate_tip_views(), m.migrate_tip_links()];
  }
  return [m.migrate_tip_search(), m.migrate_tip_links(), m.migrate_tip_slash()];
}

/** What an import counts, in the order it is said: with its count, and by its name alone. */
const COUNTED: readonly {
  key: keyof ImportCounts;
  line: (values: { count: number }) => string;
  name: () => string;
}[] = [
  { key: 'boards', line: m.shell_import_count_boards, name: m.migrate_count_boards },
  { key: 'wikis', line: m.shell_import_count_wikis, name: m.migrate_count_wikis },
  { key: 'courses', line: m.shell_import_count_courses, name: m.migrate_count_courses },
  { key: 'cards', line: m.shell_import_count_cards, name: m.migrate_count_cards },
  { key: 'pages', line: m.shell_import_count_pages, name: m.migrate_count_pages },
  { key: 'units', line: m.shell_import_count_units, name: m.migrate_count_units },
  { key: 'entries', line: m.shell_import_count_entries, name: m.migrate_count_entries },
  { key: 'journals', line: m.shell_import_count_journals, name: m.migrate_count_journals },
  {
    key: 'journalEntries',
    line: m.shell_import_count_journal_entries,
    name: m.migrate_count_journal_entries,
  },
  { key: 'comments', line: m.shell_import_count_comments, name: m.migrate_count_comments },
  { key: 'files', line: m.shell_import_count_files, name: m.migrate_count_files },
  { key: 'flashcards', line: m.shell_import_count_flashcards, name: m.migrate_count_flashcards },
  { key: 'references', line: m.shell_import_count_references, name: m.migrate_count_references },
];

export interface CountBadge {
  readonly key: string;
  readonly name: string;
  readonly count: number;
  readonly label: string;
}

export function summaryCountBadges(counts: ImportCounts | undefined): readonly CountBadge[] {
  return COUNTED.map(({ key, line, name }) => {
    const count = counts?.[key] ?? 0;
    return { key, name: name(), count, label: line({ count }) };
  }).filter(({ count }) => count > 0);
}
