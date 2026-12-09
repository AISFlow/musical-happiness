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
  | { kind: 'forbidden' }
  | { kind: 'storageFull' }
  | { kind: 'rateLimited' }
  | { kind: 'tooLarge' }
  | { kind: 'unavailable' }
  | { kind: 'gone' }
  | { kind: 'failed'; error: unknown };

/** The rows a preview shows at first, and the most the academic studio is handed. */
export const PREVIEW_ROWS = 50;
export const STUDIO_ROWS = 500;

/** The server's prefix and trailing code for a bridge refusal: `… (licensed_data)`. */
const REFUSAL_PREFIX = 'the accounting data service refused the extraction';
const REFUSAL_CODE = /\(([a-z0-9_]{1,64})\)$/;

export function problemOf(error: unknown): WorkbenchProblem {
  if (!isBackendError(error)) return { kind: 'failed', error };
  if (error.status === 503) return { kind: 'unavailable' };
  if (error.status === 429) return { kind: 'rateLimited' };
  if (error.status === 403) return { kind: 'forbidden' };
  if (error.status === 507) return { kind: 'storageFull' };
  if (error.status === 413) return { kind: 'tooLarge' };
  // The module's door answers as no route, naming nothing of the request: switched off,
  // or no longer open to this session. A board that is gone names `containerId`.
  if (error.status === 404 && error.errors.length === 0) return { kind: 'gone' };
  if (error.status === 400) {
    if (error.errors.length === 0 && error.message.startsWith(REFUSAL_PREFIX)) {
      return { kind: 'refused', code: REFUSAL_CODE.exec(error.message)?.[1] };
    }
    return { kind: 'invalid' };
  }
  return { kind: 'failed', error };
}

const aborted = (error: unknown): boolean =>
  error instanceof DOMException && error.name === 'AbortError';

export class AccountingWorkbench {
  readonly #api: AccountingData;
  readonly #workspaceId: string;
  /** Told when the module answers as gone, so the page can read the workspaces again. */
  readonly #onGone: (() => void) | undefined;
  /** Given up when the page goes, with the load, preview and trace asked last. */
  readonly #page = new AbortController();
  #load: AbortController | undefined;
  #preview: AbortController | undefined;
  #lineage: AbortController | undefined;
  /** The exact request that produced `this.preview`, so expanding never reads unsaved edits. */
  #previewAsked: { extraction: AccountingExtraction; allowLicensed: boolean } | undefined;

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

  constructor(api: AccountingData, workspaceId: string, onGone?: () => void) {
    this.#api = api;
    this.#workspaceId = workspaceId;
    this.#onGone = onGone;
  }

  /** What the page says of `error`, telling `onGone` of a module that is gone. */
  #problem(error: unknown): WorkbenchProblem {
    const problem = problemOf(error);
    if (problem.kind === 'gone') this.#onGone?.();
    return problem;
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
    if (!this.dictionary) this.status = undefined;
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
      if (!stale() && !aborted(error)) this.loadProblem = this.#problem(error);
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

  /** Adds the variable `name` to the specification, or takes it away. Ignored in TOML mode. */
  toggleVariable(name: string): void {
    if (this.editingToml) return;
    const chosen = this.draft.variables;
    this.draft.variables = chosen.includes(name)
      ? chosen.filter((one) => one !== name)
      : [...chosen, name];
  }

  /** Switches to editing TOML, starting from the visual specification; no-op if already in TOML. */
  editAsToml(): void {
    if (this.editingToml) return;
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

  async #fetchPreview(
    extraction: AccountingExtraction,
    allowLicensed: boolean,
    limit: number,
  ): Promise<AccountingPreview | undefined> {
    if (this.#page.signal.aborted) return undefined;
    this.#preview?.abort();
    const asked = new AbortController();
    this.#preview = asked;
    const { signal } = asked;
    this.previewing = true;
    this.previewProblem = undefined;
    try {
      const request = { extraction, limit, allowLicensed };
      const preview = previewOf(await this.#api.preview(this.#workspaceId, request, signal));
      if (signal.aborted) return undefined;
      this.#lineage?.abort();
      this.#lineage = undefined;
      this.tracing = false;
      this.lineageProblem = undefined;
      this.#previewAsked = { extraction, allowLicensed };
      [this.preview, this.traced, this.lineage] = [preview, undefined, undefined];
      return preview;
    } catch (error) {
      if (!signal.aborted && !aborted(error)) this.previewProblem = this.#problem(error);
      return undefined;
    } finally {
      if (this.#preview === asked) this.previewing = false;
    }
  }

  /** Previews `limit` rows of the current specification, giving up the preview asked before. */
  async runPreview(limit = PREVIEW_ROWS): Promise<AccountingPreview | undefined> {
    if (this.#page.signal.aborted) return undefined;
    const extraction = this.#extraction();
    if ('kind' in extraction) {
      this.previewProblem = extraction;
      return undefined;
    }
    return this.#fetchPreview(extraction, this.allowLicensed, limit);
  }

  /**
   * Re-fetches up to `limit` rows of the currently displayed preview's own specification
   * (ignoring any unsaved edits made in the draft or TOML box since that preview ran).
   */
  async expandPreview(limit = STUDIO_ROWS): Promise<AccountingPreview | undefined> {
    if (this.#page.signal.aborted || !this.preview) return undefined;
    const asked = this.#previewAsked;
    const extraction: AccountingExtraction | undefined =
      asked?.extraction ??
      (this.preview.canonicalSpecToml ? { specToml: this.preview.canonicalSpecToml } : undefined);
    if (!extraction) return this.preview;
    return this.#fetchPreview(extraction, asked?.allowLicensed ?? this.allowLicensed, limit);
  }

  /** Stores the extraction as `fileName` on a new card of the board `containerId`. */
  async exportTo(
    format: AccountingExportFormat,
    containerId: string,
    fileName: string,
  ): Promise<void> {
    const gone = (): boolean => this.#page.signal.aborted;
    if (gone()) return;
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
      if (!gone()) this.exported = stored;
    } catch (error) {
      if (!gone()) this.exportProblem = this.#problem(error);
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
    if (this.#page.signal.aborted) return;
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
      if (!signal.aborted && !aborted(error)) this.lineageProblem = this.#problem(error);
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
