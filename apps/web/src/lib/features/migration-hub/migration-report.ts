/**
 * What an import did, as a file to check it by or to keep: a report in Markdown, or its figures
 * and lines as a CSV a spreadsheet opens. Both are made here, of what the import answered, and
 * saved on the reader's own device.
 *
 * Nothing of a diary is written in either but that one was made and how many entries it got: not
 * its name or address, nor, where the export has or may have one, what the notices say. A notice
 * names what it is about: an entry, or a diary left out because there is one of its name already.
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { getLocale } from '$lib/i18n/paraglide/runtime.js';
import { csvText } from '$lib/logic/csv.ts';
import { markdownTable } from '$lib/logic/table-export.ts';
import { markdownText } from '$lib/logic/view-markdown.ts';
import type { ImportWarning } from '$lib/state/import-types.ts';
import type {
  CommitMigrationResponse,
  CreatedMigrationContainer,
  InspectMigrationResponse,
} from '$lib/state/migration-types.ts';
import { warningLine } from '$lib/state/spreadsheet-warning-words.ts';

import { kindLabelOf, summaryCountBadges } from './concept-bridge.ts';
import { countNotices, noticeLines } from './migration-scorecard.ts';

/** A line of the checklist, and whether the reader ticked it. */
export interface Check {
  readonly text: string;
  readonly done: boolean;
}

/** What the dry run of an import said that its answer does not. */
export type Inspected = Pick<InspectMigrationResponse, 'targetModules' | 'detectedAuthors'>;

export interface ReportFacts {
  readonly result: CommitMigrationResponse;
  /** Whether it went into the reader's own space, the only one with diaries. */
  readonly ownSpace: boolean;
  readonly inspectedModules: Inspected['targetModules'];
  readonly workspaceName: string;
  /** The address a new space opens at. */
  readonly addressOf: (container: CreatedMigrationContainer) => string;
  readonly checks: readonly Check[];
  readonly writtenAt: Date;
}

/** What was left out of the import, and what was changed on its way in. */
export const noticesOf = ({ summary }: CommitMigrationResponse): readonly ImportWarning[] => [
  ...summary.skipped,
  ...summary.warnings,
];

/**
 * Whether the export has a diary, or may: one made, entries of one there already, or one the dry
 * run found, which the import may have left out whole. An archive of the reader's own space is
 * taken to have one whatever else is said of it.
 */
function mayHoldDiary({ result, ownSpace, inspectedModules }: ReportFacts): boolean {
  const { summary, createdContainers } = result;
  return (
    summary.format === 'dayone' ||
    (ownSpace && summary.format === 'fvoci') ||
    inspectedModules.includes('diary') ||
    (summary.imported.entries ?? 0) > 0 ||
    createdContainers.some((container) => container.kind === 'diary')
  );
}

/** The facts as both files write them, in the order they do. */
function linesOf(facts: ReportFacts) {
  const { result, workspaceName, addressOf, writtenAt } = facts;
  const { summary, createdContainers } = result;
  const notices = noticesOf(result);
  const secret = mayHoldDiary(facts);
  const when = new Intl.DateTimeFormat(getLocale(), { dateStyle: 'long', timeStyle: 'long' });
  const omitted = summary.warningsOmitted ?? 0;
  const diary = kindLabelOf('diary');
  const diaries = createdContainers.filter(({ kind }) => kind === 'diary').length;
  const left = { count: summary.membersLeftOut, workspace: workspaceName };
  return {
    about: [
      [m.migrate_report_source(), result.sourceProduct],
      [m.migrate_report_workspace(), workspaceName],
      [m.migrate_report_made(), when.format(writtenAt)],
    ] as const,
    spaces: createdContainers.map((container) =>
      container.kind === 'diary'
        ? ([m.migrate_report_private(), diary, ''] as const)
        : ([container.title, kindLabelOf(container.kind), addressOf(container)] as const),
    ),
    /** A new diary is in none of the answer's counts: with nothing else, "None" would be said. */
    imported: [
      ...(diaries > 0
        ? [
            {
              name: diary,
              count: diaries,
              label: m.migrate_notice_line({ name: diary, count: diaries }),
            },
          ]
        : []),
      ...summaryCountBadges(summary.imported),
    ],
    noticeKinds: noticeLines(countNotices(notices)),
    /** What each notice says; none where that would tell of a diary. */
    notices: secret
      ? []
      : notices.map(({ item, reason, spreadsheetWarning }) =>
          spreadsheetWarning
            ? (['', warningLine(spreadsheetWarning)] as const)
            : ([item, reason] as const),
        ),
    remarks: [
      ...(secret && notices.length > 0 ? [m.migrate_report_private_notices()] : []),
      ...(omitted > 0 ? [m.shell_import_warnings_omitted({ count: omitted })] : []),
      ...(left.count > 0 ? [m.shell_import_left_out(left)] : []),
    ],
  };
}

const inline = (text: string): string => markdownText(text, ' ');

export function reportMarkdown(facts: ReportFacts): string {
  const { about, spaces, imported, noticeKinds, notices, remarks } = linesOf(facts);
  const list = (lines: readonly string[]): string => lines.map((line) => `- ${line}`).join('\n');
  const table = (heading: readonly string[], rows: readonly (readonly string[])[]): string =>
    rows.length > 0 ? markdownTable([heading, ...rows]) : '';
  const section = (title: string, ...parts: readonly string[]): string => {
    const filled = parts.filter((part) => part !== '');
    return [`## ${title}`, ...(filled.length > 0 ? filled : [m.migrate_report_none()])].join(
      '\n\n',
    );
  };
  return `${[
    `# ${m.migrate_report_title()}`,
    list(about.map(([name, value]) => `${name}: ${inline(value)}`)),
    section(
      m.migrate_report_spaces(),
      table([m.migrate_report_name(), m.migrate_report_kind(), m.migrate_report_address()], spaces),
    ),
    section(m.migrate_report_imported(), list(imported.map(({ label }) => label))),
    section(
      m.migrate_report_notices(),
      list(noticeKinds.map(({ text }) => text)),
      table([m.migrate_report_name(), m.migrate_report_detail()], notices),
      list(remarks.map(inline)),
    ),
    section(
      m.migrate_report_checks(),
      facts.checks.map(({ text, done }) => `- [${done ? 'x' : ' '}] ${inline(text)}`).join('\n'),
    ),
  ].join('\n\n')}\n`;
}

export function reportCsv(facts: ReportFacts): string {
  const { about, spaces, imported, noticeKinds, notices, remarks } = linesOf(facts);
  return csvText([
    [
      m.migrate_report_section(),
      m.migrate_report_name(),
      m.migrate_report_kind(),
      m.migrate_report_detail(),
    ],
    ...about.map(([name, value]) => [m.migrate_report_title(), name, '', value]),
    ...spaces.map(([name, kind, address]) => [m.migrate_report_spaces(), name, kind, address]),
    ...imported.map(({ name, count }) => [m.migrate_report_imported(), name, '', count]),
    ...noticeKinds.map(({ name, count }) => [m.migrate_report_notices(), name, '', count]),
    ...notices.map(([item, detail]) => [m.migrate_report_notices(), item, '', detail]),
    ...remarks.map((remark) => [m.migrate_report_notices(), '', '', remark]),
    ...facts.checks.map(({ text, done }) => [
      m.migrate_report_checks(),
      text,
      '',
      done ? m.migrate_report_done() : m.migrate_report_open(),
    ]),
  ]);
}
