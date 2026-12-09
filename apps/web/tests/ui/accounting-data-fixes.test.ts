/**
 * UI regressions for Wave 29I R1 fixes across the secret accounting module:
 * - P2-1: `BodyEditor` reads `academic`/`filing` props live (no `untrack` capture) and
 *   `BodyStudiosHost` closes open studios immediately when `secret` flips to `false`.
 * - P2-2 & P3-4: `PreviewPane` suppresses buttons on empty provenance cells and displays
 *   `accounting-studio-problem` when `openStudio` reports a problem.
 * - P2-4: `CatalogPane` disables variable toggles with a hint while editing TOML.
 * - P2-6 & P3-4: `ExportForm` preserves `dir/`/`..` for server rejection and intercepts
 *   unmodified primary clicks on "Open the card" via `onOpenCard`.
 */
import type { Editor } from '@tiptap/core';
import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';

import BodyEditor from '$lib/editor/BodyEditor.svelte';
import CatalogPane from '$lib/features/accounting-data/CatalogPane.svelte';
import ExportForm from '$lib/features/accounting-data/ExportForm.svelte';
import PreviewPane from '$lib/features/accounting-data/PreviewPane.svelte';
import { AccountingWorkbench } from '$lib/features/accounting-data/workbench.svelte.ts';
import { createBoard, type Container } from '$lib/logic/wire.ts';
import type {
  AccountingData,
  AccountingDocument,
  AccountingExportRequest,
} from '$lib/state/accounting-types.ts';

import { BodyStudios } from '../../src/app/body-studios.ts';
import BodyStudiosHost from '../../src/app/BodyStudiosHost.svelte';

class StubData implements AccountingData {
  exports: AccountingExportRequest[] = [];
  status(): Promise<AccountingDocument> {
    return Promise.resolve({
      configured: true,
      health: { status: 'ok' },
      release: { releaseId: 'rel-1', licenseClass: 'public_demo', tables: [] },
    });
  }
  dictionary(): Promise<AccountingDocument> {
    return Promise.resolve({
      dictionaryVersion: 'dict-1',
      variables: [{ name: 'v_alpha', labelKo: '알파', sourceTable: 'obs_alpha' }],
      curatedViews: [],
    });
  }
  preview(): Promise<AccountingDocument> {
    return Promise.resolve({
      releaseId: 'rel-1',
      licenseClass: 'public_demo',
      tables: { obs_alpha: 'b1' },
      specSha256: 'abc1234567890000',
      columns: ['entity', 'alpha_obs_id'],
      columnInfo: [{ name: 'alpha_obs_id', role: 'provenance', variable: 'v_alpha' }],
      provenanceColumns: ['alpha_obs_id'],
      totalMatchedRows: 2,
      rows: [
        { entity: 'E1', alpha_obs_id: 'obs-1' },
        { entity: 'E2', alpha_obs_id: '' },
      ],
    });
  }
  exportToDrive(_: string, request: AccountingExportRequest) {
    this.exports.push(request);
    return Promise.resolve({
      fileId: 'f1',
      containerId: request.containerId,
      cardId: 'card-9',
      name: `${request.fileName}.${request.format}`,
      size: 12,
      format: request.format,
      releaseId: 'rel-1',
      licenseClass: 'public_demo',
      specSha256: 'x',
      rows: 2,
    });
  }
  lineage(): Promise<AccountingDocument> {
    return Promise.resolve({ rawId: 'raw-1', snippet: 'text' });
  }
}

const BOARD: Container = {
  ...createBoard(),
  id: 'board-1',
  workspaceId: 'ws-1',
  title: 'Board One',
};

function slashEntryValues(editor: Editor): string[] {
  const ext = editor.extensionManager.extensions.find((one) => one.name === 'slashMenu');
  const opts = ext?.options as { entries?: (e: Editor) => { value: string }[] } | undefined;
  return opts?.entries?.(editor).map((entry) => entry.value) ?? [];
}

describe('secret accounting module R1 UI fixes', () => {
  it('updates BodyEditor slash menu studios reactively and closes open studios when secret turns false (P2-1)', async () => {
    let editor: Editor | undefined;
    const studios = new BodyStudios();
    const onEditor = (made: Editor): void => {
      editor = made;
    };
    const { rerender } = render(BodyEditor, {
      doc: null,
      editable: true,
      onEditor,
      ...studios.slashFor(false),
    });
    if (!editor) throw new Error('expected editor');
    expect(slashEntryValues(editor)).not.toContain('academic');
    expect(slashEntryValues(editor)).not.toContain('filing');

    await rerender({
      doc: null,
      editable: true,
      onEditor,
      ...studios.slashFor(true),
    });
    expect(slashEntryValues(editor)).toContain('academic');
    expect(slashEntryValues(editor)).toContain('filing');

    await rerender({
      doc: null,
      editable: true,
      onEditor,
      ...studios.slashFor(false),
    });
    expect(slashEntryValues(editor)).not.toContain('academic');
    expect(slashEntryValues(editor)).not.toContain('filing');

    const host = render(BodyStudiosHost, { studios, secret: true });
    studios.academic.open = true;
    studios.filing.open = true;
    await host.rerender({ studios, secret: false });
    expect(studios.academic.open).toBe(false);
    expect(studios.filing.open).toBe(false);
  });

  it('disables CatalogPane variable toggles in TOML mode (P2-4)', async () => {
    const bench = new AccountingWorkbench(new StubData(), 'ws-1');
    await bench.load();
    render(CatalogPane, { bench });
    const variableButton = screen.getByTestId('accounting-variable');
    expect(variableButton).not.toBeDisabled();
    bench.editAsToml();
    await Promise.resolve();
    expect(screen.getByTestId('accounting-variable')).toBeDisabled();
  });

  it('omits provenance button on empty cells and shows studio error on open failure (P2-2, P3-4)', async () => {
    const bench = new AccountingWorkbench(new StubData(), 'ws-1');
    await bench.load();
    bench.toggleVariable('v_alpha');
    await bench.runPreview();

    const openStudio = vi.fn(() => 'too-large');
    render(PreviewPane, { bench, openStudio });

    // Only row 1 (`obs-1`) renders a trace button; row 2 (`""`) renders plain text.
    const traceButtons = screen.getAllByTestId('accounting-trace');
    expect(traceButtons).toHaveLength(1);
    expect(traceButtons[0]?.textContent.trim()).toBe('obs-1');

    await fireEvent.click(screen.getByTestId('accounting-open-academic'));
    expect(openStudio).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId('accounting-studio-problem')).toBeInTheDocument();
  });

  it('preserves dir/ for server filename validation and uses SPA click handler on Open the card (P2-6, P3-4)', async () => {
    const data = new StubData();
    const bench = new AccountingWorkbench(data, 'ws-1');
    await bench.load();
    bench.toggleVariable('v_alpha');

    const onOpenCard = vi.fn();
    render(ExportForm, {
      bench,
      boards: [BOARD],
      cardHref: (boardId, cardId) => `/w/ws-1/boards/${boardId}/-/${cardId}`,
      onOpenCard,
    });

    const input = screen.getByTestId<HTMLInputElement>('accounting-export-name');
    await fireEvent.input(input, { target: { value: 'dir/' } });
    await fireEvent.click(screen.getByTestId('accounting-export-csv'));
    expect(data.exports[0]?.fileName).toBe('dir/');

    const openLink = await screen.findByRole('link');
    await fireEvent.click(openLink);
    expect(onOpenCard).toHaveBeenCalledWith('board-1', 'card-9');

    // Ctrl-click leaves default new-tab navigation untouched.
    await fireEvent.click(openLink, { ctrlKey: true });
    expect(onOpenCard).toHaveBeenCalledTimes(1);
  });
});
