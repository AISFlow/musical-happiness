/**
 * The accounting data workbench's state: it reads the dictionary only where the service
 * is configured and has a release, sends the visual spec or the TOML text as asked, drops
 * a preview or a trace overtaken by a later one, says the code of a refusal the server
 * passed on, stores an extraction on a board, and gives every read up when the page goes.
 */
import { describe, expect, it } from 'vitest';

import { AccountingWorkbench, problemOf } from '$lib/features/accounting-data/workbench.svelte.ts';
import type {
  AccountingData,
  AccountingDocument,
  AccountingExportRequest,
  AccountingLineageRequest,
  AccountingPreviewRequest,
} from '$lib/state/accounting-types.ts';
import { BackendError } from '$lib/state/problems.ts';

const WS = 'ws-1';
const RELEASED = {
  configured: true,
  health: { status: 'ok' },
  release: { releaseId: 'rel-1', licenseClass: 'public_demo', tables: [] },
};
const DICTIONARY = {
  dictionaryVersion: 'dict-1',
  variables: [{ name: 'v_alpha', labelKo: '알파', sourceTable: 'obs_alpha' }],
  curatedViews: [{ name: 'panel_a', labelKo: '패널', defaultVariables: ['v_alpha'] }],
};

function previewDocument(tag: string): AccountingDocument {
  return {
    releaseId: 'rel-1',
    licenseClass: 'public_demo',
    tables: { obs_alpha: 'b1' },
    specSha256: tag,
    columns: ['entity', 'alpha_obs_id'],
    columnInfo: [{ name: 'alpha_obs_id', role: 'provenance', variable: 'v_alpha' }],
    provenanceColumns: ['alpha_obs_id'],
    totalMatchedRows: 1,
    rows: [{ entity: 'E1', alpha_obs_id: 'obs-1' }],
  };
}

interface Pending<T> {
  resolve: (value: T) => void;
  reject: (error: unknown) => void;
  signal: AbortSignal | undefined;
}

/** A service whose previews and traces answer when the test says. */
class FakeData implements AccountingData {
  status_: AccountingDocument = RELEASED;
  statusSignal: AbortSignal | undefined;
  dictionaries = 0;
  previews: { request: AccountingPreviewRequest; pending: Pending<AccountingDocument> }[] = [];
  traces: { request: AccountingLineageRequest; pending: Pending<AccountingDocument> }[] = [];
  exports: AccountingExportRequest[] = [];

  status(workspaceId: string, signal?: AbortSignal): Promise<AccountingDocument> {
    expect(workspaceId).toBe(WS);
    this.statusSignal = signal;
    return Promise.resolve(this.status_);
  }
  dictionary(): Promise<AccountingDocument> {
    this.dictionaries += 1;
    return Promise.resolve(DICTIONARY);
  }
  preview(
    _: string,
    request: AccountingPreviewRequest,
    signal?: AbortSignal,
  ): Promise<AccountingDocument> {
    return new Promise((resolve, reject) => {
      this.previews.push({ request, pending: { resolve, reject, signal } });
    });
  }
  exportToDrive(_: string, request: AccountingExportRequest) {
    this.exports.push(request);
    return Promise.resolve({
      fileId: 'f1',
      containerId: request.containerId,
      cardId: 'c1',
      name: request.fileName,
      size: 10,
      format: request.format,
      releaseId: 'rel-1',
      licenseClass: 'public_demo',
      specSha256: 'x',
      rows: 2,
    });
  }
  lineage(
    _: string,
    request: AccountingLineageRequest,
    signal?: AbortSignal,
  ): Promise<AccountingDocument> {
    return new Promise((resolve, reject) => {
      this.traces.push({ request, pending: { resolve, reject, signal } });
    });
  }
}

async function loaded(data = new FakeData()) {
  const bench = new AccountingWorkbench(data, WS);
  await bench.load();
  return { bench, data };
}

const refused = (code: string) =>
  new BackendError(400, {
    detail: `the accounting data service refused the extraction (${code})`,
    reason: 'accounting_request_refused',
  });

describe('the accounting data workbench', () => {
  it('reads the dictionary only of a configured service with a release', async () => {
    const { bench, data } = await loaded();
    expect(bench.status?.release?.releaseId).toBe('rel-1');
    expect(bench.dictionary?.views.map((view) => view.name)).toEqual(['panel_a']);
    expect(data.dictionaries).toBe(1);

    const none = new FakeData();
    none.status_ = { configured: true, health: { status: 'no_release' } };
    const empty = await loaded(none);
    expect(empty.bench.status?.release).toBeUndefined();
    expect(none.dictionaries).toBe(0);
  });

  it('checks the draft, then sends the spec or the TOML text as asked', async () => {
    const { bench, data } = await loaded();
    expect(await bench.runPreview()).toBeUndefined();
    expect(bench.previewProblem).toEqual({ kind: 'draft', problem: 'variables' });
    expect(data.previews).toHaveLength(0);

    const view = bench.dictionary?.views[0];
    if (!view) throw new Error('a view');
    bench.applyView(view);
    void bench.runPreview();
    expect(data.previews[0]?.request).toEqual({
      extraction: {
        spec: { variables: ['v_alpha'], curatedView: 'panel_a', dictionaryVersion: 'dict-1' },
      },
      limit: 50,
      allowLicensed: false,
    });
    bench.editAsToml();
    expect(bench.toml).toContain('curated_view = "panel_a"');
    bench.allowLicensed = true;
    void bench.runPreview(500);
    expect(data.previews[1]?.request).toEqual({
      extraction: { specToml: bench.toml },
      limit: 500,
      allowLicensed: true,
    });
  });

  it('drops a preview overtaken by a later one', async () => {
    const { bench, data } = await loaded();
    bench.toggleVariable('v_alpha');
    const first = bench.runPreview();
    const second = bench.runPreview();
    expect(data.previews[0]?.pending.signal?.aborted).toBe(true);
    data.previews[1]?.pending.resolve(previewDocument('second'));
    await second;
    data.previews[0]?.pending.resolve(previewDocument('first'));
    await first;
    expect(bench.preview?.specSha256).toBe('second');
    expect(bench.previewing).toBe(false);
  });

  it('says the code of a refusal, and an outage as one', async () => {
    const { bench, data } = await loaded();
    bench.toggleVariable('v_alpha');
    const asked = bench.runPreview();
    data.previews[0]?.pending.reject(refused('licensed_data'));
    await asked;
    expect(bench.previewProblem).toEqual({ kind: 'refused', code: 'licensed_data' });
    const unavailable = new BackendError(503, { reason: 'accounting_bridge_unavailable' });
    expect(problemOf(unavailable)).toEqual({ kind: 'unavailable' });
    expect(problemOf(new BackendError(413, {}))).toEqual({ kind: 'tooLarge' });
    expect(problemOf(new BackendError(400, {}))).toEqual({ kind: 'invalid' });
  });

  it('traces a provenance value, dropping a trace overtaken by a later one', async () => {
    const { bench, data } = await loaded();
    bench.toggleVariable('v_alpha');
    const asked = bench.runPreview();
    data.previews[0]?.pending.resolve(previewDocument('p'));
    await asked;
    const column = bench.preview?.columns[1];
    if (!column) throw new Error('a provenance column');
    expect(bench.canTrace(column)).toBe(true);
    expect(bench.canTrace({ ...column, role: 'spine' })).toBe(false);
    const first = bench.trace(column, 'obs-1');
    const second = bench.trace(column, 'obs-2');
    expect(data.traces.map((one) => one.request)).toEqual([
      { table: 'obs_alpha', obsId: 'obs-1', allowLicensed: false },
      { table: 'obs_alpha', obsId: 'obs-2', allowLicensed: false },
    ]);
    data.traces[1]?.pending.resolve({ rawId: 'raw-2', snippet: 'two' });
    await second;
    data.traces[0]?.pending.resolve({ rawId: 'raw-1', snippet: 'one' });
    await first;
    expect(bench.lineage?.rawId).toBe('raw-2');
    expect(bench.traced).toEqual({ column: 'alpha_obs_id', obsId: 'obs-2' });

    // A newer preview aborts an in-flight trace from the earlier preview.
    const staleTrace = bench.trace(column, 'obs-3');
    const nextPreview = bench.runPreview();
    data.previews[1]?.pending.resolve(previewDocument('p2'));
    await nextPreview;
    expect(data.traces[2]?.pending.signal?.aborted).toBe(true);
    expect(bench.tracing).toBe(false);
    data.traces[2]?.pending.resolve({ rawId: 'raw-stale', snippet: 'stale' });
    await staleTrace;
    expect(bench.lineage).toBeUndefined();
    expect(bench.traced).toBeUndefined();
  });

  it('supersedes an in-flight load when load() is called again', async () => {
    const data = new FakeData();
    let resolveFirst!: (value: AccountingDocument) => void;
    let firstSignal: AbortSignal | undefined;
    let calls = 0;
    data.status = (_ws, signal) => {
      calls += 1;
      if (calls === 1) {
        firstSignal = signal;
        return new Promise((resolve) => {
          resolveFirst = resolve;
        });
      }
      data.statusSignal = signal;
      return Promise.resolve({
        configured: true,
        health: { status: 'ok' },
        release: { releaseId: 'rel-2', licenseClass: 'public_demo', tables: [] },
      });
    };
    const bench = new AccountingWorkbench(data, WS);
    const first = bench.load();
    const second = bench.load();
    expect(firstSignal?.aborted).toBe(true);
    await second;
    resolveFirst(RELEASED);
    await first;
    expect(bench.status?.release?.releaseId).toBe('rel-2');
    expect(bench.loading).toBe(false);
  });

  it('stores an extraction on a board, and gives every read up when it goes', async () => {
    const { bench, data } = await loaded();
    bench.toggleVariable('v_alpha');
    await bench.exportTo('csv', 'board-1', 'extract.csv');
    expect(data.exports).toEqual([
      {
        extraction: { spec: { variables: ['v_alpha'], dictionaryVersion: 'dict-1' } },
        format: 'csv',
        fileName: 'extract.csv',
        containerId: 'board-1',
        allowLicensed: false,
      },
    ]);
    expect(bench.exported?.rows).toBe(2);

    const pending = bench.runPreview();
    bench.destroy();
    expect(data.statusSignal?.aborted).toBe(true);
    expect(data.previews[0]?.pending.signal?.aborted).toBe(true);
    data.previews[0]?.pending.resolve(previewDocument('late'));
    await pending;
    expect(bench.preview).toBeUndefined();
  });
});
