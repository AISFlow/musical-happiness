/**
 * The summary of a finished import names each count by what it counts: the entries of a
 * diary apart from those of a journal, when both came in.
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ArchiveImportSection from '$lib/features/shell/ArchiveImportSection.svelte';
import type { ImportSummary } from '$lib/state/import-types.ts';

import { setup } from '../../state/support.ts';

afterEach(cleanup);

describe('the summary of an import', () => {
  it('tells the entries of a diary from those of a journal', () => {
    const { workspace } = setup();
    const summary: ImportSummary = {
      format: 'fvoci',
      imported: {
        boards: 0,
        wikis: 0,
        cards: 0,
        pages: 0,
        comments: 0,
        files: 0,
        entries: 3,
        journalEntries: 2,
      },
      membersLeftOut: 0,
      containerIds: [],
      skipped: [],
      warnings: [],
    };
    render(ArchiveImportSection, {
      props: {
        workspace,
        workspaceName: 'Ours',
        summary,
        onStartImport: () => 1,
        onImported: vi.fn(),
      },
    });
    expect(screen.getByText('Diary entries: 3')).toBeVisible();
    expect(screen.getByText('Journal entries: 2')).toBeVisible();
  });
});
