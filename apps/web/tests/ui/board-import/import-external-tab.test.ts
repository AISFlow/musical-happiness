/**
 * The external (calendar and task manager) tab of `ImportSpreadsheetDialog`:
 * - a file read on the sheet tab does not stay behind an empty picker once the
 *   reader has looked at the other tab and come back;
 * - a file chosen for one format is let go, picker and all, when the format changes;
 * - a board made whose views cannot then be read is said, not passed over;
 * - a refused import says what the server refused, not only that it failed;
 * - one whose answer was lost once the server held it may still be going on: it
 *   says so, not to try again.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ImportSpreadsheetDialog from '$lib/features/board-import/ImportSpreadsheetDialog.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { BackendError } from '$lib/state/problems.ts';

import { openFirstBoard } from '../../state/support.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

async function chooseFile(testId: string, file: File): Promise<HTMLInputElement> {
  const input = await screen.findByTestId<HTMLInputElement>(testId);
  Object.defineProperty(input, 'files', { value: [file], configurable: true });
  await fireEvent.change(input);
  return input;
}

const calendar = (): File =>
  new File(['BEGIN:VCALENDAR\nEND:VCALENDAR\n'], 'Trips.ics', { type: 'text/calendar' });

describe('the tabs of the import dialog', () => {
  it('leave no sheet read behind an empty picker on coming back to the sheet tab', async () => {
    const { board } = await openFirstBoard();
    render(ImportSpreadsheetDialog, { props: { open: true, board } });
    await chooseFile(
      'import-spreadsheet-file',
      new File(['Title\nOne\n'], 'tasks.csv', { type: 'text/csv' }),
    );
    const submit = (): HTMLButtonElement =>
      screen.getByTestId<HTMLButtonElement>('import-spreadsheet-submit');
    await waitFor(
      () => {
        expect(submit().disabled).toBe(false);
      },
      { timeout: 4000 },
    );

    await fireEvent.click(screen.getByTestId('import-source-external'));
    await fireEvent.click(await screen.findByTestId('import-source-spreadsheet'));
    await tick();

    expect(screen.getByTestId<HTMLInputElement>('import-spreadsheet-file').value).toBe('');
    expect(submit().disabled).toBe(true);
  });

  it('let a file chosen for one format go, picker and all, when the format changes', async () => {
    const { board } = await openFirstBoard();
    render(ImportSpreadsheetDialog, { props: { open: true, board } });
    await fireEvent.click(await screen.findByTestId('import-source-external'));
    const input = await chooseFile('import-external-file', calendar());
    const cleared = vi.fn<(value: string) => void>();
    Object.defineProperty(input, 'value', { set: cleared, get: () => '', configurable: true });
    const submit = screen.getByTestId<HTMLButtonElement>('import-external-submit');
    expect(submit.disabled).toBe(false);

    const format = screen.getByTestId<HTMLSelectElement>('import-external-format');
    format.value = 'todoist';
    await fireEvent.change(format);

    expect(cleared).toHaveBeenCalledWith('');
    expect(submit.disabled).toBe(true);
  });

  it('say that the views of a board just made could not be read', async () => {
    const { board } = await openFirstBoard();
    const refused = new BackendError(500, { detail: 'views unread' });
    vi.spyOn(board.workspace.backend, 'views').mockRejectedValue(refused);
    const report = vi.spyOn(board.workspace, 'report');
    render(ImportSpreadsheetDialog, { props: { open: true, board } });
    await fireEvent.click(await screen.findByTestId('import-source-external'));
    await fireEvent.click(screen.getByTestId('import-external-mode-new'));
    await chooseFile('import-external-file', calendar());

    await fireEvent.click(screen.getByTestId('import-external-submit'));

    await waitFor(() => {
      expect(report).toHaveBeenCalledWith('load', refused);
    });
  });

  it('say what the server refused of a calendar import', async () => {
    const { board } = await openFirstBoard();
    const refused = new BackendError(403, { detail: 'not yours' });
    vi.spyOn(board.workspace.backend, 'importArchive').mockRejectedValue(refused);
    render(ImportSpreadsheetDialog, { props: { open: true, board } });
    await fireEvent.click(await screen.findByTestId('import-source-external'));
    await chooseFile('import-external-file', calendar());

    await fireEvent.click(screen.getByTestId('import-external-submit'));

    const said = await screen.findByTestId('import-external-error');
    expect(said.textContent.trim()).toBe(m.board_import_error_forbidden());
  });

  it('say that an import whose answer was lost may still be going on', async () => {
    const { board } = await openFirstBoard();
    const importing = vi
      .spyOn(board.workspace.backend, 'importArchive')
      .mockImplementation((_ws, _file, options) => {
        options?.onHeld?.(true);
        return Promise.reject(new BackendError(0, { detail: 'no answer' }));
      });
    render(ImportSpreadsheetDialog, { props: { open: true, board } });
    await fireEvent.click(await screen.findByTestId('import-source-external'));
    await chooseFile('import-external-file', calendar());

    await fireEvent.click(screen.getByTestId('import-external-submit'));

    const said = await screen.findByTestId('import-external-error');
    expect(said.textContent.trim()).toBe(m.import_problem_unanswered());
    expect(board.workspace.problems).toEqual([]);

    // Sent again, it is not: the same words say why, not that it failed.
    await fireEvent.click(screen.getByTestId('import-external-submit'));
    await waitFor(() => {
      expect(screen.getByTestId('import-external-submit')).not.toBeDisabled();
    });
    expect(screen.getByTestId('import-external-error').textContent.trim()).toBe(
      m.import_problem_unanswered(),
    );
    expect(importing).toHaveBeenCalledTimes(1);
  });
});
