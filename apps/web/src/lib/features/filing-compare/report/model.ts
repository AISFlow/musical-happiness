/**
 * What a comparison says, as a report: a title and the years compared, how
 * many sections were added, removed, modified and unchanged, the signals of
 * risk, a matrix of the sections that changed (status, note moved, signals),
 * the key changes in words (callouts: sentences taken out and written anew,
 * the sections with signals first), and the figures that changed. Built in
 * the reader's language (`ReportWords`), from which the body's summary
 * (body.ts) and the files (markdown.ts, docx.ts, hwpx.ts) are written.
 */
import { formatAmount, formatChange } from '../compare/amounts.ts';
import type { PairStatus } from '../compare/align.ts';
import type { ComparedPair, Comparison } from '../compare/compare.ts';
import { figureChanges, unitOf } from '../compare/figures.ts';
import { RISK_KINDS, type RiskKind } from '../compare/risk.ts';
import { sentencesOf } from '../compare/sentences.ts';

/** The words of a report, in the reader's language. */
export interface ReportWords {
  title: (periods: { prior: string; current: string }) => string;
  sources: (sources: { prior: string; current: string }) => string;
  counts: (counts: Record<PairStatus, number>) => string;
  radar: (signals: string) => string;
  verify: string;
  status: Record<PairStatus, string>;
  risk: Record<RiskKind, string>;
  preamble: string;
  headings: { matrix: string; callouts: string; figures: string };
  matrix: { section: string; status: string; shift: string; signals: string };
  figures: { section: string; item: string; change: string; percent: string };
  unchangedLeftOut: (count: number) => string;
  more: (count: number) => string;
}

export interface ReportTable {
  head: string[];
  rows: string[][];
}

/** A key change: the section, its signals, and its sentences taken out and written anew. */
export interface Callout {
  title: string;
  signals: string;
  status: PairStatus;
  removed: string[];
  added: string[];
}

export interface Report {
  title: string;
  /** The paragraphs under the title: the sources, the counts, the signals, a word of caution. */
  lines: string[];
  headings: ReportWords['headings'];
  matrix: ReportTable;
  /** What the matrix leaves out. */
  matrixNotes: string[];
  callouts: Callout[];
  figures: ReportTable | undefined;
  figureNotes: string[];
  /** The words a callout's changes are marked with. */
  marks: { removed: string; added: string };
}

/** How much a report holds: the body's summary holds less than a file. */
export interface ReportScope {
  /** Unchanged sections left out of the matrix. */
  changesOnly: boolean;
  /** The most rows of the matrix and of the figures. */
  rows: number;
  callouts: number;
  /** The most sentences of a callout, taken out and written each. */
  sentences: number;
  /** The most characters of a sentence. */
  characters: number;
}

export const FILE_SCOPE: ReportScope = {
  changesOnly: false,
  rows: 1000,
  callouts: 60,
  sentences: 6,
  characters: 600,
};

/** A section's name: its title as written, the opening text's name when it has none. */
export function sectionName(pair: ComparedPair, preamble: string): string {
  const side = pair.current ?? pair.prior;
  return side?.title || preamble;
}

/** A note's or an item's move, in the filing's own words: `주석 14 → 15`, `Note 11 → 12`. */
export function shiftText(pair: ComparedPair): string {
  if (!pair.shift) return '';
  const side = pair.current ?? pair.prior;
  const korean = /\p{Script=Hangul}/u.test(`${side?.label ?? ''}${side?.title ?? ''}`);
  const word = side?.kind === 'item' ? 'Item' : korean ? '주석' : 'Note';
  return `${word} ${pair.shift.from} → ${pair.shift.to}`;
}

const cut = (text: string, most: number): string =>
  text.length > most ? `${text.slice(0, most - 1)}…` : text;

/** The signals of a pair, in words, joined. */
const signalsOf = (pair: ComparedPair, words: ReportWords): string =>
  pair.risks.map((risk) => words.risk[risk]).join(', ');

function matrixOf(comparison: Comparison, words: ReportWords, scope: ReportScope) {
  const listed = comparison.pairs.filter(
    (pair) => !scope.changesOnly || pair.status !== 'unchanged',
  );
  const rows = listed
    .slice(0, scope.rows)
    .map((pair) => [
      sectionName(pair, words.preamble),
      words.status[pair.status],
      shiftText(pair),
      signalsOf(pair, words),
    ]);
  const notes = [];
  const leftOut = comparison.pairs.length - listed.length;
  if (leftOut > 0) notes.push(words.unchangedLeftOut(leftOut));
  if (listed.length > scope.rows) notes.push(words.more(listed.length - scope.rows));
  const { section, status, shift, signals } = words.matrix;
  return { table: { head: [section, status, shift, signals], rows }, notes };
}

/** The key changes: the changed sections with signals first, then the rest, in order. */
function calloutsOf(comparison: Comparison, words: ReportWords, scope: ReportScope): Callout[] {
  const changed = comparison.pairs.filter((pair) => pair.status !== 'unchanged');
  const first = [
    ...changed.filter((pair) => pair.risks.length > 0),
    ...changed.filter((pair) => pair.risks.length === 0),
  ];
  return first.slice(0, scope.callouts).map((pair) => {
    const whole = (body: string | undefined) => sentencesOf(body ?? '');
    const removed = pair.status === 'removed' ? whole(pair.prior?.body) : pair.changes.removed;
    const added = pair.status === 'added' ? whole(pair.current?.body) : pair.changes.added;
    const kept = (sentences: readonly string[]) =>
      sentences.slice(0, scope.sentences).map((sentence) => cut(sentence, scope.characters));
    return {
      title: [sectionName(pair, words.preamble), shiftText(pair)].filter(Boolean).join(' · '),
      signals: signalsOf(pair, words),
      status: pair.status,
      removed: kept(removed),
      added: kept(added),
    };
  });
}

/** The figures that changed, in the sections that both years have. */
function figuresOf(comparison: Comparison, words: ReportWords, scope: ReportScope) {
  const rows: string[][] = [];
  for (const pair of comparison.pairs) {
    if (pair.status !== 'modified' || !pair.prior || !pair.current) continue;
    const unit = unitOf(pair.current.body);
    const name = sectionName(pair, words.preamble);
    for (const figure of figureChanges(pair.prior.body, pair.current.body)) {
      if (!figure.prior || !figure.current || figure.change === 0) continue;
      const percent = figure.percent === undefined ? '—' : `${formatChange(figure.percent, 1)}%`;
      rows.push([
        unit ? `${name} (${unit})` : name,
        figure.label,
        formatAmount(figure.prior.value, figure.decimals),
        formatAmount(figure.current.value, figure.decimals),
        formatChange(figure.change ?? 0, figure.decimals),
        percent,
      ]);
    }
  }
  if (rows.length === 0) return { table: undefined, notes: [] };
  const { section, item, change, percent } = words.figures;
  const head = [section, item, comparison.prior.period, comparison.current.period, change, percent];
  const notes = rows.length > scope.rows ? [words.more(rows.length - scope.rows)] : [];
  return { table: { head, rows: rows.slice(0, scope.rows) }, notes };
}

/** The report of `comparison`, in `words`, holding what `scope` allows. */
export function buildReport(
  comparison: Comparison,
  words: ReportWords,
  scope: ReportScope,
): Report {
  const { prior, current } = comparison;
  const signals = RISK_KINDS.filter((risk) => comparison.radar[risk] > 0)
    .map((risk) => `${words.risk[risk]} ${comparison.radar[risk]}`)
    .join(', ');
  const lines = [
    words.sources({ prior: prior.source, current: current.source }),
    words.counts(comparison.counts),
    ...(signals ? [words.radar(signals)] : []),
    words.verify,
  ];
  const matrix = matrixOf(comparison, words, scope);
  const figures = figuresOf(comparison, words, scope);
  return {
    title: words.title({ prior: prior.period, current: current.period }),
    lines,
    headings: words.headings,
    matrix: matrix.table,
    matrixNotes: matrix.notes,
    callouts: calloutsOf(comparison, words, scope),
    figures: figures.table,
    figureNotes: figures.notes,
    marks: { removed: words.status.removed, added: words.status.added },
  };
}
