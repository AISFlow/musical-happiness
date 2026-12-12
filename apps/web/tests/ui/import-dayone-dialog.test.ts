/**
 * `ImportDayOneDialog` when the import is refused: the file is blamed for a file
 * the server could not read (400) alone. A full storage or an import that waits its
 * turn is said as the shell's problem line says it, not as a file to check. Closed
 * while it waits for the server's room, the import is given up and says nothing;
 * closed once the server holds it, it is not, and its card follows it to the end.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ImportDayOneDialog from '$lib/features/diary/ImportDayOneDialog.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { DiaryStore, firstDiary } from '$lib/state/diary.svelte.ts';
import type { TransferOptions } from '$lib/state/transfers.svelte.ts';
import { BackendError } from '$lib/state/problems.ts';

import { setup } from '../state/support.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

/** The reader's diary, with a server that refuses its Day One imports with `refusal`. */
async function refusingDiary(refusal: BackendError): Promise<DiaryStore> {
  const made = setup();
  const own = (await made.backend.workspaces()).find((one) => one.kind === 'personal');
  if (!own) throw new Error('no own space');
  await made.workspace.load(own.id);
  const diary = await firstDiary(made.workspace);
  if (!diary) throw new Error('no diary');
  Object.assign(made.backend, {
    importDiaryDayOne: vi.fn(() => Promise.reject(refusal)),
  });
  return new DiaryStore(made.workspace, diary.id);
}

async function importRefusedWith(refusal: BackendError): Promise<string> {
  const diary = await refusingDiary(refusal);
  render(ImportDayOneDialog, { props: { open: true, diary } });
  const input = await screen.findByTestId<HTMLInputElement>('import-dayone-file');
  const zip = new File(['PK'], 'Export.zip', { type: 'application/zip' });
  Object.defineProperty(input, 'files', { value: [zip], configurable: true });
  await fireEvent.change(input);
  await fireEvent.click(screen.getByTestId('import-dayone-submit'));
  return (await screen.findByTestId('import-dayone-error')).textContent.trim();
}

describe('a Day One import the server refuses', () => {
  it('says a full storage, not that the file is wrong', async () => {
    const said = await importRefusedWith(new BackendError(507, { reason: 'storage_full' }));
    expect(said).toBe(m.app_problem_storage_full());
  });

  it('says the reader’s own import running, not that the file is wrong', async () => {
    const said = await importRefusedWith(new BackendError(429, { reason: 'import_running' }));
    expect(said).toBe(m.import_problem_busy());
  });

  it('says to try again later when the server had no room, never why', async () => {
    const said = await importRefusedWith(
      new BackendError(429, { reason: 'server_imports_busy', detail: 'the server is full' }),
    );
    expect(said).toBe(m.import_problem_server_busy());
    expect(said).not.toMatch(/server|서버/i);
  });

  it('speaks of the reader’s own uploads only when those are what it waits on', async () => {
    const own = await importRefusedWith(new BackendError(429, { reason: 'too_many_uploads' }));
    expect(own).toBe(m.app_problem_upload_busy());
    cleanup();
    const server = await importRefusedWith(new BackendError(429, { reason: 'uploads_busy' }));
    expect(server).toBe(m.problem_not_now());
  });

  it('asks to check the file only when the server could not read it', async () => {
    const said = await importRefusedWith(new BackendError(400, { detail: 'not a journal' }));
    expect(said).toBe(m.diary_import_dayone_failed());
  });
});

describe('a Day One import closed while it waits for the server’s room', () => {
  /** A diary whose import waits, as `Http` does for room, until its transfer is given up. */
  async function waitingDiary(): Promise<{ diary: DiaryStore; sent: () => TransferOptions[] }> {
    const made = setup();
    const own = (await made.backend.workspaces()).find((one) => one.kind === 'personal');
    if (!own) throw new Error('no own space');
    await made.workspace.load(own.id);
    const found = await firstDiary(made.workspace);
    if (!found) throw new Error('no diary');
    const sent: TransferOptions[] = [];
    Object.assign(made.backend, {
      importDiaryDayOne: vi.fn(
        (_ws: string, _diary: string, _file: File, options: TransferOptions) =>
          new Promise((_resolve, reject) => {
            sent.push(options);
            options.signal.addEventListener('abort', () => {
              reject(options.signal.reason as Error);
            });
          }),
      ),
    });
    return { diary: new DiaryStore(made.workspace, found.id), sent: () => sent };
  }

  async function submitted(diary: DiaryStore): Promise<void> {
    render(ImportDayOneDialog, { props: { open: true, diary } });
    const input = await screen.findByTestId<HTMLInputElement>('import-dayone-file');
    const zip = new File(['PK'], 'Export.zip', { type: 'application/zip' });
    Object.defineProperty(input, 'files', { value: [zip], configurable: true });
    await fireEvent.change(input);
    await fireEvent.click(screen.getByTestId('import-dayone-submit'));
  }

  it('is given up by Cancel, says nothing, and reads the diary again', async () => {
    const { diary, sent } = await waitingDiary();
    const reload = vi.spyOn(diary, 'reload');
    await submitted(diary);
    await waitFor(() => {
      expect(sent()).toHaveLength(1);
    });
    await fireEvent.click(screen.getByRole('button', { name: m.shared_cancel() }));
    await waitFor(() => {
      expect(screen.queryByTestId('import-dayone-dialog')).toBeNull();
    });
    expect(sent()[0]?.signal.aborted).toBe(true);
    await waitFor(() => {
      expect(reload).toHaveBeenCalled();
    });
    expect(diary.workspace.problems).toEqual([]);
    expect(sent()).toHaveLength(1);
  });

  it('is given up by Escape', async () => {
    const { diary, sent } = await waitingDiary();
    await submitted(diary);
    await waitFor(() => {
      expect(sent()).toHaveLength(1);
    });
    await fireEvent.keyDown(screen.getByTestId('import-dayone-dialog'), { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('import-dayone-dialog')).toBeNull();
    });
    expect(sent()[0]?.signal.aborted).toBe(true);
  });

  it('is not given up once the server holds it: its card follows it to the end', async () => {
    const { diary, sent } = await waitingDiary();
    await submitted(diary);
    await waitFor(() => {
      expect(sent()).toHaveLength(1);
    });
    sent()[0]?.onHeld(true);
    await fireEvent.click(screen.getByRole('button', { name: m.shared_cancel() }));
    await waitFor(() => {
      expect(screen.queryByTestId('import-dayone-dialog')).toBeNull();
    });
    expect(sent()[0]?.signal.aborted).toBe(false);
    expect(diary.workspace.transfers.list).toMatchObject([
      { kind: 'import', name: 'Export.zip', finishing: true },
    ]);
  });
});
