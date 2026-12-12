/**
 * `ImportDayOneDialog` when the import is refused: the file is blamed for a file
 * the server could not read (400) alone. A full storage or an import that waits its
 * turn is said as the shell's problem line says it, not as a file to check. Closed
 * while it waits for the server's room, the import is given up and says nothing.
 * Once the server holds it, Cancel is Close: closed then, it goes on, and its card
 * tells what came in. Its answer lost, the dialog says it may still be going on.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ImportDayOneDialog from '$lib/features/diary/ImportDayOneDialog.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { DiaryStore, firstDiary } from '$lib/state/diary.svelte.ts';
import type { ImportSummary } from '$lib/state/import-types.ts';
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
  async function waitingDiary() {
    const made = setup();
    const own = (await made.backend.workspaces()).find((one) => one.kind === 'personal');
    if (!own) throw new Error('no own space');
    await made.workspace.load(own.id);
    const found = await firstDiary(made.workspace);
    if (!found) throw new Error('no diary');
    const sent: TransferOptions[] = [];
    let answer: (summary: ImportSummary) => void = () => undefined;
    let refuse: (error: unknown) => void = () => undefined;
    Object.assign(made.backend, {
      importDiaryDayOne: vi.fn(
        (_ws: string, _diary: string, _file: File, options: TransferOptions) =>
          new Promise((resolve, reject) => {
            sent.push(options);
            [answer, refuse] = [resolve, reject];
            options.signal.addEventListener('abort', () => {
              reject(options.signal.reason as Error);
            });
          }),
      ),
    });
    return {
      diary: new DiaryStore(made.workspace, found.id),
      sent: () => sent,
      answer: (summary: ImportSummary) => {
        answer(summary);
      },
      refuse: (error: unknown) => {
        refuse(error);
      },
    };
  }

  /** Gives the dialog rendered last new props: opens it again. */
  let rerender: ((props: { open: boolean; diary: DiaryStore }) => Promise<void>) | undefined;

  async function submitted(diary: DiaryStore): Promise<void> {
    const shown = render(ImportDayOneDialog, { props: { open: true, diary } });
    rerender = (props) => shown.rerender(props);
    const input = await screen.findByTestId<HTMLInputElement>('import-dayone-file');
    // The same file each time: the same import, which is not sent twice at once.
    const zip = new File(['PK'], 'Export.zip', { type: 'application/zip', lastModified: 1 });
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

  /** The footer's button that gives the import up, or, once the server holds it, closes. */
  const footerButton = (): HTMLElement =>
    within(document.querySelector<HTMLElement>('[data-slot="dialog-footer"]') ?? document.body)
      .getAllByRole('button')
      .at(0) ?? document.body;

  /** Submitted, and taken by the server. */
  async function held() {
    const waiting = await waitingDiary();
    await submitted(waiting.diary);
    await waitFor(() => {
      expect(waiting.sent()).toHaveLength(1);
    });
    flushSync(() => {
      waiting.sent()[0]?.onHeld(true);
    });
    return waiting;
  }

  it('offers Close, not Cancel, once the server holds it, and says it goes on', async () => {
    const { sent } = await held();
    expect(footerButton()).toHaveTextContent(m.ui_close());
    expect(screen.getByTestId('import-dayone-finishing')).toHaveTextContent(
      m.diary_import_dayone_finishing(),
    );
    // Given back to wait for room, it can be given up again.
    flushSync(() => {
      sent()[0]?.onHeld(false);
    });
    expect(footerButton()).toHaveTextContent(m.shared_cancel());
    expect(screen.queryByTestId('import-dayone-finishing')).toBeNull();
  });

  it('closed once the server holds it, goes on, and its card tells what came in', async () => {
    const { diary, sent, answer } = await held();
    const reload = vi.spyOn(diary, 'reload');
    await fireEvent.click(footerButton());
    await waitFor(() => {
      expect(screen.queryByTestId('import-dayone-dialog')).toBeNull();
    });
    expect(sent()[0]?.signal.aborted).toBe(false);
    expect(diary.workspace.transfers.list).toMatchObject([
      { kind: 'import', name: 'Export.zip', finishing: true },
    ]);
    const imported = { boards: 0, wikis: 0, cards: 0, pages: 0, comments: 0, files: 2 };
    answer({
      format: 'dayone',
      imported: { ...imported, entries: 3 },
      membersLeftOut: 0,
      containerIds: [],
      skipped: [{ code: 'missing_local_asset', item: 'a.jpg', reason: 'not in the export' }],
      warnings: [],
    });
    await waitFor(() => {
      expect(diary.workspace.transfers.list).toMatchObject([{ finished: true }]);
    });
    expect(diary.workspace.transfers.list[0]?.note).toBe(
      [
        m.diary_import_dayone_done({ entries: 3, files: 2 }),
        m.shell_import_skipped_summary({ count: 1 }),
      ].join(' · '),
    );
    await waitFor(() => {
      expect(reload).toHaveBeenCalled();
    });
  });

  it('opened again while it goes on, still offers Close, and Cancel once the server lets it go', async () => {
    const { diary, sent } = await held();
    await fireEvent.click(footerButton());
    await waitFor(() => {
      expect(screen.queryByTestId('import-dayone-dialog')).toBeNull();
    });
    await rerender?.({ open: true, diary });
    await screen.findByTestId('import-dayone-dialog');
    expect(footerButton()).toHaveTextContent(m.ui_close());
    expect(screen.getByTestId('import-dayone-finishing')).toBeVisible();
    // Given back to wait for room: its Cancel gives it up, its first signal spent already.
    flushSync(() => {
      sent()[0]?.onHeld(false);
    });
    expect(footerButton()).toHaveTextContent(m.shared_cancel());
    await fireEvent.click(footerButton());
    expect(sent()[0]?.signal.aborted).toBe(true);
    expect(diary.workspace.transfers.list).toEqual([]);
  });

  it('sent again from a dialog mounted anew, follows the one going on and says so', async () => {
    const { diary, sent } = await held();
    await fireEvent.click(footerButton());
    await waitFor(() => {
      expect(screen.queryByTestId('import-dayone-dialog')).toBeNull();
    });
    cleanup();
    await submitted(diary);
    expect(await screen.findByTestId('import-dayone-error')).toHaveTextContent(
      m.import_problem_busy(),
    );
    expect(footerButton()).toHaveTextContent(m.ui_close());
    expect(sent()).toHaveLength(1);
  });

  it('says it may still be going on when its answer was lost, not to try again', async () => {
    const { diary, refuse } = await held();
    refuse(new BackendError(0, { detail: 'no answer' }));
    expect(await screen.findByTestId('import-dayone-error')).toHaveTextContent(
      m.import_problem_unanswered(),
    );
    expect(diary.workspace.problems).toEqual([]);
    expect(diary.workspace.transfers.list).toMatchObject([{ unanswered: true }]);
  });
});
