/**
 * How ready an export is to be imported, and the report of an import done: which authors are
 * matched and what its notices are about, and a file of it that says nothing of a diary.
 */
import { describe, expect, it } from 'vitest';

import {
  reportCsv,
  reportMarkdown,
  type ReportFacts,
} from '$lib/features/migration-hub/migration-report.ts';
import {
  countNotices,
  noticeLines,
  scorecardOf,
} from '$lib/features/migration-hub/migration-scorecard.ts';
import type { ImportWarning, ImportWarningCode } from '$lib/state/import-types.ts';
import type { CommitMigrationResponse } from '$lib/state/migration-types.ts';

const notice = (code: ImportWarningCode, item = 'item', reason = 'reason'): ImportWarning => ({
  code,
  item,
  reason,
});
const member = (id: string) => ({ id, username: id, displayName: id });
const author = (externalKey: string) => ({
  externalKey,
  displayName: externalKey,
  email: null,
  suggestedMemberId: null,
});

describe('the scorecard', () => {
  const authors = ['a', 'b', 'c'].map(author);
  const inspection = { detectedAuthors: authors, warnings: [notice('missing_local_asset')] };
  const members = [member('m1'), member('m2')];
  const shared = { ownSpace: false, members };

  it('counts an author as matched only to a member who is still there', () => {
    const authorMap = { a: 'm1', b: 'gone', c: '', other: 'm2' };
    const card = scorecardOf(inspection, { ...shared, authorMap });
    expect(card).toMatchObject({ mappedAuthors: 1, unmappedAuthors: 2, totalAuthors: 3 });
    expect(card).toMatchObject({ matchesAuthors: true, coveragePercent: 33 });
    expect(card.status).toBe('unmapped_authors');
  });

  it('asks for the notices once every author is matched, then for nothing', () => {
    const authorMap = { a: 'm1', b: 'm1', c: 'm2' };
    const matched = scorecardOf(inspection, { ...shared, authorMap });
    expect([matched.coveragePercent, matched.status]).toEqual([100, 'review_warnings']);
    const clean = { ...inspection, warnings: [] };
    expect(scorecardOf(clean, { ...shared, authorMap }).status).toBe('ready');
  });

  it.each([
    ["the reader's own space", { ownSpace: true, members }],
    ['a workspace of one', { ownSpace: false, members: [member('m1')] }],
  ])('asks for no authors where none are matched: %s', (_, place) => {
    const card = scorecardOf({ ...inspection, warnings: [] }, { ...place, authorMap: { a: 'm1' } });
    expect([card.matchesAuthors, card.mappedAuthors, card.status]).toEqual([false, 0, 'ready']);
  });

  it('tells what the notices are about by their codes', () => {
    const counts = countNotices([
      notice('missing_local_asset'),
      notice('unresolved_reference'),
      notice('closed_item_skipped'),
      notice('unsupported_entry_skipped'),
      notice('duplicate_skipped'),
      notice('external_attachment_linked', 'broken link'),
      notice('content_truncated'),
      notice('csv_row_warning'),
    ]);
    expect(counts).toEqual({ brokenLinks: 2, skippedItems: 3, permissions: 1, other: 2 });
    const lines = noticeLines({ ...counts, permissions: 0 });
    expect(lines.map(({ kind }) => kind)).toEqual(['brokenLinks', 'skippedItems', 'other']);
    // One the server has added since is counted too.
    expect(countNotices([notice('new_code' as ImportWarningCode)]).other).toBe(1);
  });

  it('is never ready, nor whole, where the dry run told of as many as it can', () => {
    const many = Array.from({ length: 200 }, (_, at) => author(`a${at}`));
    const authorMap = Object.fromEntries(many.map(({ externalKey }) => [externalKey, 'm1']));
    const warnings = many.map(() => notice('closed_item_skipped'));
    const card = scorecardOf({ detectedAuthors: many, warnings }, { ...shared, authorMap });
    expect(card).toMatchObject({ unmappedAuthors: 0, coveragePercent: 99, authorsCapped: true });
    expect(card.status).toBe('unmapped_authors');
    expect(noticeLines(card.notices, card.noticesCapped)[0]?.text).toBe('Skipped items: 200+');
  });
});

describe('the report of an import', () => {
  const imported = { boards: 1, wikis: 0, cards: 12, pages: 0, comments: 0, files: 0 };
  const result: CommitMigrationResponse = {
    detectedFormat: 'trello',
    sourceProduct: 'Trello',
    conceptBridgeKey: 'trello_jira_linear',
    createdContainers: [{ id: 'b1', kind: 'board', title: '=Plan | A', path: '/w/w1/boards/b1' }],
    summary: {
      format: 'trello',
      imported,
      membersLeftOut: 0,
      containerIds: ['b1'],
      skipped: [notice('closed_item_skipped', 'Old card', 'closed at the source')],
      warnings: [notice('external_attachment_linked', 'plan.pdf', 'kept as a link')],
      warningsOmitted: 3,
    },
  };
  const facts: ReportFacts = {
    result,
    ownSpace: false,
    inspectedModules: ['board'],
    workspaceName: 'Team <b>',
    addressOf: ({ path }) => `https://fvoci.test${path}`,
    checks: [
      { text: 'Open each', done: true },
      { text: 'Read them', done: false },
    ],
    writtenAt: new Date('2026-12-30T00:00:00Z'),
  };

  it('is Markdown that says what was made, what was left out and what was checked', () => {
    const report = reportMarkdown(facts);
    for (const line of [
      '# FVOCI post-migration verification report',
      '- Source: Trello',
      '- Workspace: Team \\<b>',
      '| =Plan \\| A | Board | https://fvoci.test/w/w1/boards/b1 |',
      '- Cards: 12',
      '- Skipped items: 1',
      '| Old card | closed at the source |',
      '| plan.pdf | kept as a link |',
      '- 3 additional notices omitted.',
      '- [x] Open each',
      '- [ ] Read them',
    ]) {
      expect(report.split('\n')).toContain(line);
    }
  });

  it('is a CSV a spreadsheet reads as UTF-8, and runs nothing of', () => {
    const csv = reportCsv(facts);
    expect(csv.startsWith('\uFEFF"Section","Name","Kind","Details"\r\n')).toBe(true);
    const rows = csv.split('\r\n');
    expect(rows).toContain(`"New spaces","'=Plan | A","Board","https://fvoci.test/w/w1/boards/b1"`);
    expect(rows).toContain('"Imported","Cards",,12');
    expect(rows).toContain('"Notices","Skipped items",,1');
    expect(rows).toContain('"Notices","Old card",,"closed at the source"');
    expect(rows).toContain('"Checklist","Open each",,"Checked"');
  });

  it.each([
    ['one made', 'fvoci' as const, 'diary' as const, 0, {}],
    ['entries put into the one there', 'dayone' as const, undefined, 2, {}],
    ['one of the own space left out', 'fvoci' as const, undefined, 0, { ownSpace: true }],
    ['one left out', 'fvoci' as const, undefined, 0, { inspectedModules: ['diary' as const] }],
  ])(
    'says of a diary only that it is one and how much it got: %s',
    (_, format, kind, entries, of) => {
      const diary = {
        ...result,
        createdContainers: kind
          ? [{ id: 'secret-id', kind, title: 'secret title', path: '/w/w1/diaries/secret-id' }]
          : [],
        summary: {
          ...result.summary,
          format,
          imported: { boards: 0, wikis: 0, cards: 0, pages: 0, comments: 0, files: 0, entries },
          skipped: [notice('unsupported_entry_skipped', 'secret diary title', 'secret words')],
          warnings: [notice('missing_local_asset', 'secret photo', 'secret words')],
        },
      };
      for (const file of [reportMarkdown, reportCsv].map((write) =>
        write({ ...facts, ...of, result: diary }),
      )) {
        expect(file).not.toContain('secret');
        expect(file).toContain('Broken links and missing files');
        expect(file).toContain('Notices can name what is in a diary');
        if (entries > 0) expect(file).toContain('Diary entries');
        if (kind) expect(file).toMatch(/^(- Diary: 1|"Imported","Diary",,1)\r?$/m);
      }
    },
  );
});
