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

export function summaryCountBadges(
  counts: ImportCounts | undefined,
): readonly { key: string; label: string }[] {
  if (!counts) return [];
  const items: { key: string; label: string }[] = [];
  if (counts.boards > 0) {
    items.push({ key: 'boards', label: m.shell_import_count_boards({ count: counts.boards }) });
  }
  if (counts.wikis > 0) {
    items.push({ key: 'wikis', label: m.shell_import_count_wikis({ count: counts.wikis }) });
  }
  if ((counts.courses ?? 0) > 0) {
    items.push({
      key: 'courses',
      label: m.shell_import_count_courses({ count: counts.courses ?? 0 }),
    });
  }
  if (counts.cards > 0) {
    items.push({ key: 'cards', label: m.shell_import_count_cards({ count: counts.cards }) });
  }
  if (counts.pages > 0) {
    items.push({ key: 'pages', label: m.shell_import_count_pages({ count: counts.pages }) });
  }
  if ((counts.units ?? 0) > 0) {
    items.push({ key: 'units', label: m.shell_import_count_units({ count: counts.units ?? 0 }) });
  }
  if ((counts.entries ?? 0) > 0) {
    items.push({
      key: 'entries',
      label: m.shell_import_count_entries({ count: counts.entries ?? 0 }),
    });
  }
  if ((counts.journals ?? 0) > 0) {
    items.push({
      key: 'journals',
      label: m.shell_import_count_journals({ count: counts.journals ?? 0 }),
    });
  }
  if ((counts.journalEntries ?? 0) > 0) {
    items.push({
      key: 'journalEntries',
      label: m.shell_import_count_journal_entries({ count: counts.journalEntries ?? 0 }),
    });
  }
  if (counts.comments > 0) {
    items.push({
      key: 'comments',
      label: m.shell_import_count_comments({ count: counts.comments }),
    });
  }
  if (counts.files > 0) {
    items.push({ key: 'files', label: m.shell_import_count_files({ count: counts.files }) });
  }
  if ((counts.flashcards ?? 0) > 0) {
    items.push({
      key: 'flashcards',
      label: m.shell_import_count_flashcards({ count: counts.flashcards ?? 0 }),
    });
  }
  if ((counts.references ?? 0) > 0) {
    items.push({
      key: 'references',
      label: m.shell_import_count_references({ count: counts.references ?? 0 }),
    });
  }
  return items;
}
