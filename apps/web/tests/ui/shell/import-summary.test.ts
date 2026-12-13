/**
 * The summary of a finished import names each count by what it counts: the entries of a
 * diary apart from those of a journal, when both came in. An import whose answer was lost
 * holds the section's pickers no longer: its card says it may still be going on.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ArchiveImportSection from '$lib/features/shell/ArchiveImportSection.svelte';
import type { ImportSummary } from '$lib/state/import-types.ts';
import { BackendError } from '$lib/state/problems.ts';

import { setup } from '../../state/support.ts';

function fakeFolderInput(relativePath: string, content: string): FileList {
  const file = new File([content], 'note.md', { type: 'text/markdown' });
  Object.defineProperty(file, 'webkitRelativePath', { value: relativePath, configurable: true });
  return {
    0: file,
    length: 1,
    item: (index: number) => (index === 0 ? file : null),
    [Symbol.iterator]: function* () {
      yield file;
    },
  } as unknown as FileList;
}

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

describe('an import in the settings', () => {
  it('holds the pickers while it goes, not once its answer was lost', async () => {
    const { workspace } = setup();
    let lose: (error: unknown) => void = () => undefined;
    const done = workspace.transfers.run('import', 'key', 'held.json', (options) => {
      options.onHeld(true);
      return new Promise<never>((_resolve, reject) => {
        lose = reject;
      });
    });
    render(ArchiveImportSection, {
      props: { workspace, workspaceName: 'Ours', onStartImport: () => 1, onImported: vi.fn() },
    });
    expect(screen.getByTestId('import-progress')).toBeVisible();
    lose(new BackendError(0, { detail: 'no answer' }));
    await done;
    await tick();
    expect(workspace.transfers.list).toMatchObject([{ unanswered: true }]);
    expect(screen.queryByTestId('import-progress')).toBeNull();
    expect(screen.getByTestId('import-archive')).not.toBeDisabled();
  });

  it('aborts folder import when the active workspace switches while awaiting maxImportBytes', async () => {
    const { workspace } = setup();
    await workspace.load();
    const initialInfo = workspace.info;
    expect(initialInfo).toBeDefined();
    if (!initialInfo) return;

    let resolveMaxBytes: (bytes: number) => void = () => undefined;
    (workspace.backend as { maxImportBytes?: () => Promise<number> }).maxImportBytes = () =>
      new Promise<number>((resolve) => {
        resolveMaxBytes = resolve;
      });
    const importSpy = vi.spyOn(workspace, 'importArchive').mockResolvedValue(undefined);
    const onImported = vi.fn();

    render(ArchiveImportSection, {
      props: {
        workspace,
        workspaceName: 'Ours',
        onStartImport: () => 1,
        onImported,
      },
    });

    const obsidianRadio = document.querySelector<HTMLButtonElement>(
      '[data-setting="importFormat"] [data-value="obsidian"]',
    );
    expect(obsidianRadio).not.toBeNull();
    if (!obsidianRadio) return;
    await fireEvent.click(obsidianRadio);

    const folderInput = screen.getByTestId<HTMLInputElement>('import-folder');
    Object.defineProperty(folderInput, 'files', {
      value: fakeFolderInput('vault/Note.md', '# Hello'),
      configurable: true,
    });
    await fireEvent.change(folderInput);

    // Switch workspaces before maxImportBytes resolves.
    workspace.info = { ...initialInfo, id: 'other-workspace' };
    await tick();

    resolveMaxBytes(1024 * 1024);
    await new Promise((resolve) => setTimeout(resolve, 25));

    expect(importSpy).not.toHaveBeenCalled();
    expect(onImported).not.toHaveBeenCalled();
  });

  it('aborts folder import when unmounted while awaiting maxImportBytes', async () => {
    const { workspace } = setup();
    await workspace.load();
    const initialInfo = workspace.info;
    expect(initialInfo).toBeDefined();
    if (!initialInfo) return;

    let resolveMaxBytes: (bytes: number) => void = () => undefined;
    (workspace.backend as { maxImportBytes?: () => Promise<number> }).maxImportBytes = () =>
      new Promise<number>((resolve) => {
        resolveMaxBytes = resolve;
      });
    const importSpy = vi.spyOn(workspace, 'importArchive').mockResolvedValue(undefined);

    const { unmount } = render(ArchiveImportSection, {
      props: {
        workspace,
        workspaceName: 'Ours',
        onStartImport: () => 1,
        onImported: vi.fn(),
      },
    });

    const obsidianRadio = document.querySelector<HTMLButtonElement>(
      '[data-setting="importFormat"] [data-value="obsidian"]',
    );
    expect(obsidianRadio).not.toBeNull();
    if (!obsidianRadio) return;
    await fireEvent.click(obsidianRadio);

    const folderInput = screen.getByTestId<HTMLInputElement>('import-folder');
    Object.defineProperty(folderInput, 'files', {
      value: fakeFolderInput('vault/Note.md', '# Hello'),
      configurable: true,
    });
    await fireEvent.change(folderInput);

    unmount();
    resolveMaxBytes(1024 * 1024);
    await new Promise((resolve) => setTimeout(resolve, 25));

    expect(importSpy).not.toHaveBeenCalled();
  });

  it('aborts folder import if the workspace switches away and back while awaiting maxImportBytes', async () => {
    const { workspace } = setup();
    await workspace.load();
    const initialInfo = workspace.info;
    expect(initialInfo).toBeDefined();
    if (!initialInfo) return;

    let resolveMaxBytes: (bytes: number) => void = () => undefined;
    (workspace.backend as { maxImportBytes?: () => Promise<number> }).maxImportBytes = () =>
      new Promise<number>((resolve) => {
        resolveMaxBytes = resolve;
      });
    const importSpy = vi.spyOn(workspace, 'importArchive').mockResolvedValue(undefined);

    render(ArchiveImportSection, {
      props: {
        workspace,
        workspaceName: 'Ours',
        onStartImport: () => 1,
        onImported: vi.fn(),
      },
    });

    const obsidianRadio = document.querySelector<HTMLButtonElement>(
      '[data-setting="importFormat"] [data-value="obsidian"]',
    );
    expect(obsidianRadio).not.toBeNull();
    if (!obsidianRadio) return;
    await fireEvent.click(obsidianRadio);

    const folderInput = screen.getByTestId<HTMLInputElement>('import-folder');
    Object.defineProperty(folderInput, 'files', {
      value: fakeFolderInput('vault/Note.md', '# Hello'),
      configurable: true,
    });
    await fireEvent.change(folderInput);

    workspace.info = { ...initialInfo, id: 'other-workspace' };
    await tick();
    workspace.info = initialInfo;
    await tick();

    resolveMaxBytes(1024 * 1024);
    await new Promise((resolve) => setTimeout(resolve, 25));

    expect(importSpy).not.toHaveBeenCalled();
  });
});
