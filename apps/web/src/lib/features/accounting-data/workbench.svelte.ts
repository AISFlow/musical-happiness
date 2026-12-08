/**
 * The state of the accounting data workbench of one workspace: the service's status and
 * dictionary, the specification being built (visually or as TOML), its preview, the file
 * an extraction was stored as, and the lineage of a value. Each read the page makes is
 * given up when the page goes (`destroy`), and an answer overtaken by a later request of
 * its kind changes nothing.
 */
import type {
  AccountingData,
  AccountingExport,
  AccountingExportFormat,
  AccountingExtraction,
} from '$lib/state/accounting-types.ts';
import { isBackendError } from '$lib/state/problems.ts';

import {
  type AccountingColumn,
  type AccountingDictionary,
  type AccountingLineage,
  type AccountingPreview,
  type AccountingStatus,
  type AccountingView,
  dictionaryOf,
  lineageOf,
  previewOf,
  provenanceTable,
  statusOf,
} from './documents.ts';
import { type SpecDraft, draftProblem, emptyDraft, specOf, tomlOf } from './spec.ts';

/** How a request of the workbench failed, for the page to say. */
export type WorkbenchProblem =
  | { kind: 'draft'; problem: 'variables' | 'period' | 'corpCodes' }
  | { kind: 'refused'; code: string | undefined }
  | { kind: 'invalid' }
  | { kind: 'tooLarge' }
  | { kind: 'unavailable' }
  | { kind: 'failed'; error: unknown };

/** The rows a preview shows at first, and the most the academic studio is handed. */
export const PREVIEW_ROWS = 50;
export const STUDIO_ROWS = 500;

/** The code of the service's refusal the server passed on: `… (licensed_data)`. */
const REFUSAL_CODE = /\(([a-z0-9_]{1,64})\)$/;

export function problemOf(error: unknown): WorkbenchProblem {
  if (!isBackendError(error)) return { kind: 'failed', error };
  if (error.reason === 'accounting_request_refused') {
    return { kind: 'refused', code: REFUSAL_CODE.exec(error.message)?.[1] };
  }
  if (error.reason === 'accounting_bridge_unavailable') return { kind: 'unavailable' };
  if (error.status === 413) return { kind: 'tooLarge' };
  if (error.status === 400) return { kind: 'invalid' };
  return { kind: 'failed', error };
}

const aborted = (error: unknown): boolean =>
  error instanceof DOMException && error.name === 'AbortError';

export class AccountingWorkbench {
  readonly #api: AccountingData;
  readonly #workspaceId: string;
  /** Given up when the page goes, with the load, preview and trace asked last. */
  readonly #page = new AbortController();
  #load: AbortController | undefined;
  #preview: AbortController | undefined;
  #lineage: AbortController | undefined;

  loading = $state(true);
  loadProblem = $state.raw<WorkbenchProblem | undefined>();
  status = $state.raw<AccountingStatus | undefined>();
  dictionary = $state.raw<AccountingDictionary | undefined>();

  draft = $state<SpecDraft>(emptyDraft());
  /** Whether the specification is edited as TOML text, which is then what is sent. */
  editingToml = $state(false);
  toml = $state('');
  allowLicensed = $state(false);

  previewing = $state(false);
  preview = $state.raw<AccountingPreview | undefined>();
  previewProblem = $state.raw<WorkbenchProblem | undefined>();

  exporting = $state(false);
  exported = $state.raw<AccountingExport | undefined>();
  exportProblem = $state.raw<WorkbenchProblem | undefined>();

  tracing = $state(false);
  traced = $state.raw<{ column: string; obsId: string } | undefined>();
  lineage = $state.raw<AccountingLineage | undefined>();
  lineageProblem = $state.raw<WorkbenchProblem | undefined>();

  constructor(api: AccountingData, workspaceId: string) {
    this.#api = api;
    this.#workspaceId = workspaceId;
  }

  /** Reads the service's status and dictionary, in place of what was read before. */
  async load(): Promise<void> {
    if (this.#page.signal.aborted) return;
    this.#load?.abort();
    const asked = new AbortController();
    this.#load = asked;
    const { signal } = asked;
    const stale = (): boolean => signal.aborted;
    this.loading = true;
    this.loadProblem = undefined;
    try {
      const status = statusOf(await this.#api.status(this.#workspaceId, signal));
      if (stale()) return;
      this.status = status;
      if (status.configured && status.release) {
        const dictionary = dictionaryOf(await this.#api.dictionary(this.#workspaceId, signal));
        if (stale()) return;
        this.dictionary = dictionary;
      } else {
        this.dictionary = undefined;
      }
    } catch (error) {
      if (!stale() && !aborted(error)) this.loadProblem = problemOf(error);
    } finally {
      if (this.#load === asked) this.loading = false;
    }
  }

  /** Starts from the curated view `view`: its variables, and the view to read them through. */
  applyView(view: AccountingView): void {
    const variables = view.defaultVariables.length > 0 ? view.defaultVariables : view.variables;
    this.draft.curatedView = view.name;
    this.draft.variables = [...variables];
    this.editingToml = false;
  }

  /** Adds the variable `name` to the specification, or takes it away. */
  toggleVariable(name: string): void {
    const chosen = this.draft.variables;
    this.draft.variables = chosen.includes(name)
      ? chosen.filter((one) => one !== name)
      : [...chosen, name];
  }

  /** Switches to editing TOML, starting from the visual specification. */
  editAsToml(): void {
    this.toml = tomlOf(specOf(this.draft, this.dictionary?.version));
    this.editingToml = true;
  }

  /** What is sent: the TOML text, or the visual specification; undefined while it is wrong. */
  #extraction(): AccountingExtraction | WorkbenchProblem {
    if (this.editingToml) {
      return this.toml.trim() === '' ? { kind: 'invalid' } : { specToml: this.toml };
    }
    const problem = draftProblem(this.draft);
    if (problem) return { kind: 'draft', problem };
    return { spec: specOf(this.draft, this.dictionary?.version) };
  }

  /** Previews `limit` rows of the specification, giving up the preview asked before. */
  async runPreview(limit = PREVIEW_ROWS): Promise<AccountingPreview | undefined> {
    const extraction = this.#extraction();
    if ('kind' in extraction) {
      this.previewProblem = extraction;
      return undefined;
    }
    this.#preview?.abort();
    const asked = new AbortController();
    this.#preview = asked;
    const { signal } = asked;
    this.previewing = true;
    this.previewProblem = undefined;
    try {
      const request = { extraction, limit, allowLicensed: this.allowLicensed };
      const preview = previewOf(await this.#api.preview(this.#workspaceId, request, signal));
      if (signal.aborted) return undefined;
      this.#lineage?.abort();
      this.#lineage = undefined;
      this.tracing = false;
      this.lineageProblem = undefined;
      [this.preview, this.traced, this.lineage] = [preview, undefined, undefined];
      return preview;
    } catch (error) {
      if (!signal.aborted && !aborted(error)) this.previewProblem = problemOf(error);
      return undefined;
    } finally {
      if (this.#preview === asked) this.previewing = false;
    }
  }

  /** Stores the extraction as `fileName` on a new card of the board `containerId`. */
  async exportTo(
    format: AccountingExportFormat,
    containerId: string,
    fileName: string,
  ): Promise<void> {
    const extraction = this.#extraction();
    if ('kind' in extraction) {
      this.exportProblem = extraction;
      return;
    }
    if (this.exporting) return;
    this.exporting = true;
    this.exportProblem = undefined;
    this.exported = undefined;
    try {
      const request = {
        extraction,
        format,
        fileName,
        containerId,
        allowLicensed: this.allowLicensed,
      };
      const stored = await this.#api.exportToDrive(this.#workspaceId, request);
      if (!this.#page.signal.aborted) this.exported = stored;
    } catch (error) {
      if (!this.#page.signal.aborted) this.exportProblem = problemOf(error);
    } finally {
      this.exporting = false;
    }
  }

  /** Whether a value of the column can be traced to where it came from. */
  canTrace(column: AccountingColumn): boolean {
    const preview = this.preview;
    if (column.role !== 'provenance' || !preview) return false;
    return provenanceTable(column, this.dictionary, preview) !== undefined;
  }

  /** Traces the observation `obsId` of the provenance column `column`. */
  async trace(column: AccountingColumn, obsId: string): Promise<void> {
    const preview = this.preview;
    const table = preview && provenanceTable(column, this.dictionary, preview);
    if (!table || obsId === '') return;
    this.#lineage?.abort();
    const asked = new AbortController();
    this.#lineage = asked;
    const { signal } = asked;
    this.tracing = true;
    this.traced = { column: column.name, obsId };
    this.lineage = undefined;
    this.lineageProblem = undefined;
    try {
      const request = { table, obsId, allowLicensed: this.allowLicensed };
      const found = await this.#api.lineage(this.#workspaceId, request, signal);
      if (!signal.aborted) this.lineage = lineageOf(found);
    } catch (error) {
      if (!signal.aborted && !aborted(error)) this.lineageProblem = problemOf(error);
    } finally {
      if (this.#lineage === asked) this.tracing = false;
    }
  }

  /** Gives up every read of the page: it is gone. */
  destroy(): void {
    this.#page.abort();
    this.#load?.abort();
    this.#preview?.abort();
    this.#lineage?.abort();
  }
}
