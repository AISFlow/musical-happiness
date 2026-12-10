/**
 * `ImportDayOneDialog` when the import is refused: the file is blamed for a file
 * the server could not read (400) alone. A full storage or an import that waits its
 * turn is said as the shell's problem line says it, not as a file to check.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ImportDayOneDialog from '$lib/features/diary/ImportDayOneDialog.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { DiaryStore, firstDiary } from '$lib/state/diary.svelte.ts';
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

  it('asks to check the file only when the server could not read it', async () => {
    const said = await importRefusedWith(new BackendError(400, { detail: 'not a journal' }));
    expect(said).toBe(m.diary_import_dayone_failed());
  });
});
