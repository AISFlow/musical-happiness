/**
 * Importing a Confluence space and the issue trackers' exports from the
 * workspace settings: each format's chooser accepts its files and says what
 * importing it does, the chosen format goes with the file, and the in-memory
 * backend makes the container it would (a wiki of a space, a board of issues).
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { nameOfWorkspace } from '$lib/components/workspace-name.ts';
import SettingsDialog from '$lib/features/shell/SettingsDialog.svelte';
import { ACCEPT_BY_FORMAT, importHint } from '$lib/features/shell/import-formats.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import {
  IMPORT_FORMATS,
  type ImportFormat,
  type ImportSummary,
  type WorkspaceImportFormat,
} from '$lib/state/import-types.ts';

import { loadTemplates, settle, setup } from '../../state/support.ts';

afterEach(() => {
  cleanup();
  localStorage.clear();
});

interface Case {
  format: WorkspaceImportFormat;
  option: RegExp;
  accepts: readonly string[];
  refuses: readonly string[];
  file: string;
}

const CASES: readonly Case[] = [
  {
    format: 'confluence',
    option: /Confluence/,
    accepts: ['.zip'],
    refuses: ['.csv'],
    file: 'space.zip',
  },
  {
    format: 'jira',
    option: /Jira/,
    accepts: ['.csv', '.json'],
    refuses: ['.zip'],
    file: 'jira.csv',
  },
  {
    format: 'linear',
    option: /Linear/,
    accepts: ['.csv', '.json'],
    refuses: ['.zip'],
    file: 'linear.csv',
  },
  {
    format: 'github',
    option: /GitHub/,
    accepts: ['.json'],
    refuses: ['.csv'],
    file: 'issues.json',
  },
  {
    format: 'asana',
    option: /Asana/,
    accepts: ['.csv', '.json'],
    refuses: ['.zip'],
    file: 'asana.json',
  },
];

function summaryOf(format: ImportFormat): ImportSummary {
  return {
    format,
    imported: { boards: 1, wikis: 0, cards: 4, pages: 0, comments: 2, files: 0 },
    membersLeftOut: 0,
    containerIds: [],
    skipped: [],
    warnings: [],
  };
}

describe('the import formats', () => {
  it('offer every format the server reads, each with its files and a hint naming the workspace', () => {
    expect(IMPORT_FORMATS).toEqual([
      'fvoci',
      'trello',
      'notion',
      'obsidian',
      'ics',
      'todoist',
      'ticktick',
      'mstodo',
      'confluence',
      'jira',
      'linear',
      'github',
      'asana',
      'evernote',
      'keep',
      'bear',
      'applenotes',
      'logseq',
      'roam',
    ]);
    for (const format of IMPORT_FORMATS) {
      expect(ACCEPT_BY_FORMAT[format]).not.toBe('');
      expect(importHint(format, 'Team Space')).toContain('Team Space');
    }
    for (const { format, accepts, refuses } of CASES) {
      const offered = ACCEPT_BY_FORMAT[format].split(',');
      for (const extension of accepts) expect(offered).toContain(extension);
      for (const extension of refuses) expect(offered).not.toContain(extension);
    }
  });

  it.each(CASES)(
    '$format: the chooser takes its files and sends the format with them',
    async (one: Case) => {
      const { workspace } = setup(await loadTemplates());
      await workspace.load();
      const spy = vi.spyOn(workspace, 'importArchive').mockResolvedValue(summaryOf(one.format));
      render(SettingsDialog, { props: { open: true, workspace } });
      const field = await screen.findByTestId<HTMLInputElement>('import-archive');
      await fireEvent.click(screen.getByRole('radio', { name: one.option }));
      await tick();
      expect(field.accept).toBe(ACCEPT_BY_FORMAT[one.format]);
      expect(screen.getByTestId('import-hint')).toHaveTextContent(
        importHint(one.format, nameOfWorkspace(workspace.info, m.shell_workspace_unnamed)),
      );
      expect(screen.queryByTestId('import-folder-trigger')).toBeNull();

      const file = new File(['x'], one.file);
      Object.defineProperty(field, 'files', { value: [file], configurable: true });
      await fireEvent.change(field);
      await settle();
      await tick();
      expect(spy).toHaveBeenCalledWith(file, one.format, { grouping: undefined });
      expect(screen.getByTestId('import-counts')).toHaveTextContent(/Cards: 4/);
    },
  );
});

describe('the in-memory backend', () => {
  it('makes a board of an issue tracker’s export and a wiki of a Confluence space', async () => {
    const { workspace } = setup(await loadTemplates());
    await workspace.load();
    const jira = await workspace.importArchive(
      new File(['Summary,Issue key\n'], 'DEV.csv'),
      'jira',
    );
    expect(jira?.format).toBe('jira');
    expect(jira?.imported.boards).toBe(1);
    const space = await workspace.importArchive(
      new File(['PK\u0003\u0004'], 'ENG.zip'),
      'confluence',
    );
    expect(space?.imported.wikis).toBe(1);
    const titles = workspace.containers.map((container) => container.title);
    expect(titles).toEqual(expect.arrayContaining(['DEV', 'ENG']));
  });
});
