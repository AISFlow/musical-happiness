/**
 * The accounting data module on the server (`/w/{workspaceId}/accounting-data/*`),
 * fetched as its own chunk the first time its page opens (`ServerRequests.accountingData`).
 */
import type {
  AccountingData,
  AccountingDocument,
  AccountingExport,
  AccountingExportRequest,
  AccountingLineageRequest,
  AccountingPreviewRequest,
} from '../state/accounting-types.ts';

import type { Schemas } from './convert.ts';
import type { RequestOptions } from './http.ts';
import type { WorkspacePath } from './requests.ts';

/** A request under the workspace `workspaceId`. */
type Ask = <T>(
  path: WorkspacePath,
  params: Record<string, string>,
  options: RequestOptions,
  workspaceId: string,
) => Promise<T>;

/** `options` with `signal` where there is one. */
const withSignal = (options: RequestOptions, signal?: AbortSignal): RequestOptions =>
  signal ? { ...options, signal } : options;

export class ServerAccountingData implements AccountingData {
  readonly #ask: Ask;

  constructor(ask: Ask) {
    this.#ask = ask;
  }

  status(workspaceId: string, signal?: AbortSignal): Promise<AccountingDocument> {
    const options = withSignal({}, signal);
    return this.#ask<AccountingDocument>('/accounting-data/status', {}, options, workspaceId);
  }

  dictionary(workspaceId: string, signal?: AbortSignal): Promise<AccountingDocument> {
    const options = withSignal({}, signal);
    return this.#ask<AccountingDocument>('/accounting-data/dictionary', {}, options, workspaceId);
  }

  preview(
    workspaceId: string,
    request: AccountingPreviewRequest,
    signal?: AbortSignal,
  ): Promise<AccountingDocument> {
    const json: Schemas['AccountingPreviewRequest'] = request;
    const options = withSignal({ method: 'POST', json }, signal);
    return this.#ask<AccountingDocument>('/accounting-data/preview', {}, options, workspaceId);
  }

  exportToDrive(workspaceId: string, request: AccountingExportRequest): Promise<AccountingExport> {
    const json: Schemas['AccountingExportRequest'] = request;
    return this.#ask<Schemas['AccountingExport']>(
      '/accounting-data/export-to-drive',
      {},
      { method: 'POST', json },
      workspaceId,
    ).then(({ rows, ...stored }) =>
      rows === null || rows === undefined ? stored : { ...stored, rows },
    );
  }

  lineage(
    workspaceId: string,
    request: AccountingLineageRequest,
    signal?: AbortSignal,
  ): Promise<AccountingDocument> {
    const json: Schemas['AccountingLineageRequest'] = request;
    const options = withSignal({ method: 'POST', json }, signal);
    return this.#ask<AccountingDocument>('/accounting-data/lineage', {}, options, workspaceId);
  }
}
