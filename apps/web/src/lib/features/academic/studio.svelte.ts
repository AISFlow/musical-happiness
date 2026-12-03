/**
 * What the academic studio holds while it is open: the dataset and its
 * codebook, the table being built and its options, and the references
 * loaded for citing. One for each body the studio is opened from
 * (`studioFor`), kept while that body's editor lives: opened again on the
 * same page or card it has what was loaded, and nothing loaded for one body
 * shows in another. Nothing here is stored or sent anywhere.
 */
import type { Editor } from '@tiptap/core';

import { parseBibtex } from './cite/bibtex.ts';
import type { CitationStyle } from './cite/format.ts';
import type { Reference } from './cite/reference.ts';
import { parseRis } from './cite/ris.ts';
import { mergeCodebook, type Codebook } from './data/codebook.ts';
import { datasetOf, numericNames, winsorized, type Dataset } from './data/dataset.ts';
import { parseDelimited, type DelimitedProblem } from './data/delimited.ts';
import type { Vce } from './stats/ols.ts';
import type { Decimals } from './table/format.ts';
import type { ModelSpec } from './table/regression-table.ts';

export type TableKind = 'descriptive' | 'correlation' | 'regression';

/** At most this many variables in a correlation matrix: the editor's tables stop at 20 columns. */
export const MAX_CORRELATED = 15;
/** At most this many models side by side, for the same reason. */
export const MAX_MODELS = 8;

/** Names of numeric columns that are years or identifiers. */
const NOT_A_MEASURE =
  /^(?:f?year|yr|fyear|date|id|gvkey|permno|cusip|code|연도|년도|회계연도|기업코드)$/i;

let nextModel = 0;
const modelId = (): string => {
  nextModel += 1;
  return `model-${nextModel}`;
};

export class StudioState {
  raw = $state.raw<Dataset | undefined>();
  source = $state('');
  loadProblem = $state<DelimitedProblem | undefined>();
  codebook = $state<Codebook>([]);
  winsorize = $state(false);

  kind = $state<TableKind>('descriptive');
  caption = $state('');
  variables = $state<string[]>([]);
  spearmanAbove = $state(true);
  stars = $state(true);
  decimals = $state<Decimals>(3);
  vce = $state<Vce>('hc1');
  show = $state<'t' | 'se'>('t');
  intercept = $state(true);
  models = $state<ModelSpec[]>([]);
  withCodebook = $state(false);

  references = $state.raw<Reference[]>([]);
  citeProblem = $state(false);
  style = $state<CitationStyle>('apa');
  chosen = $state<string[]>([]);

  /** The dataset the tables are built from: winsorized when asked. */
  readonly dataset = $derived(this.raw && this.winsorize ? winsorized(this.raw) : this.raw);
  readonly numeric = $derived(this.raw ? numericNames(this.raw) : []);
  readonly columns = $derived(this.raw?.columns.map((column) => column.name) ?? []);

  /** Reads delimited text; on success the codebook keeps what it knew of columns still there. */
  load(text: string, source: string): boolean {
    const parsed = parseDelimited(text);
    if (!parsed.ok) {
      this.loadProblem = parsed.problem;
      return false;
    }
    const dataset = datasetOf(parsed);
    this.raw = dataset;
    this.source = source;
    this.loadProblem = undefined;
    const numeric = numericNames(dataset);
    this.codebook = mergeCodebook(this.codebook, numeric);
    // A year or an identifier is numeric but no variable to describe or explain: not chosen first.
    const measures = numeric.filter((name) => !NOT_A_MEASURE.test(name));
    this.variables = measures.slice(0, MAX_CORRELATED);
    const [dependent, ...rest] = measures;
    this.models = dependent
      ? [{ id: modelId(), dependent, regressors: rest.slice(0, 3), fixedEffects: [] }]
      : [];
    return true;
  }

  /** Chooses the kind of table; a correlation matrix keeps the first `MAX_CORRELATED` variables. */
  setKind(kind: TableKind): void {
    this.kind = kind;
    if (kind === 'correlation') this.variables = this.variables.slice(0, MAX_CORRELATED);
  }

  /** Adds or takes away a variable, in the dataset's order; a full correlation matrix takes none. */
  toggleVariable(name: string, on: boolean): void {
    if (on && this.kind === 'correlation' && this.variables.length >= MAX_CORRELATED) return;
    this.variables = on
      ? this.numeric.filter((each) => each === name || this.variables.includes(each))
      : this.variables.filter((each) => each !== name);
  }

  addModel(): void {
    if (this.models.length >= MAX_MODELS) return;
    const last = this.models.at(-1);
    const dependent = last?.dependent ?? this.numeric[0];
    if (!dependent) return;
    this.models.push({
      id: modelId(),
      dependent,
      regressors: [...(last?.regressors ?? [])],
      fixedEffects: [...(last?.fixedEffects ?? [])],
    });
  }

  removeModel(id: string): void {
    this.models = this.models.filter((model) => model.id !== id);
  }

  /** Reads `.bib` or `.ris` text (RIS when its first tag is `TY`); adds what it finds, by key. */
  loadReferences(text: string): number {
    const read =
      /^\s*TY {2}-/m.test(text) && !/@\w+\s*[{(]/.test(text) ? parseRis(text) : parseBibtex(text);
    this.citeProblem = read.length === 0;
    // A key read again replaces the reference it named; the last of one key read wins.
    const fresh = read.filter(
      (reference, at) => !read.slice(at + 1).some((later) => later.key === reference.key),
    );
    const kept = this.references.filter(
      (reference) => !fresh.some((each) => each.key === reference.key),
    );
    this.references = [...kept, ...fresh];
    return read.length;
  }

  toggleReference(key: string, on: boolean): void {
    this.chosen = on
      ? [...this.chosen.filter((each) => each !== key), key]
      : this.chosen.filter((each) => each !== key);
  }

  /** The references chosen for a citation, in the order they were chosen. */
  get chosenReferences(): Reference[] {
    return this.chosen.flatMap(
      (key) => this.references.find((reference) => reference.key === key) ?? [],
    );
  }
}

/** The state of each body's studio, gone with the body's editor. */
const kept = new WeakMap<Editor, StudioState>();

/** The studio's state for the body of `editor`; a state of its own when there is no editor. */
export function studioFor(editor: Editor | undefined): StudioState {
  if (!editor) return new StudioState();
  const found = kept.get(editor);
  if (found) return found;
  const made = new StudioState();
  kept.set(editor, made);
  return made;
}
