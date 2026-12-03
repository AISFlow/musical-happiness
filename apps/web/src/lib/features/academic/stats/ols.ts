/**
 * Ordinary least squares for the regression table (다중회귀분석): the
 * coefficients, their classical or heteroskedasticity-robust (HC1: White's
 * estimator scaled by n / (n − k), Stata's `vce(robust)`) standard errors,
 * t statistics and two-tailed p-values on n − k degrees of freedom, R²,
 * adjusted R², and the F test that every slope shown is zero (a Wald test
 * with the chosen variance, which for classical errors and no fixed effects
 * is the usual overall F).
 *
 * Rows missing any variable of the model are left out (listwise deletion).
 * Fixed effects are absorbed (absorb.ts) and their constant with them, so a
 * model with fixed effects reports no constant. A regressor the others span
 * is reported as omitted (linalg.ts).
 */
import { absorb, absorbedDegrees, levelsOf, type Levels } from './absorb.ts';
import { twoTailedT, upperF } from './distributions.ts';
import { dot, factor, invertSymmetric, invertUpper, type Column, type Factored } from './linalg.ts';
import { isPresent, mean, type Cell } from './numeric.ts';

export type Vce = 'classical' | 'hc1';

export interface Regressor {
  name: string;
  values: readonly Cell[];
}

export interface FixedEffect {
  name: string;
  /** The level of each row; null or empty where it is missing. */
  values: readonly (string | null)[];
}

export interface OlsSpec {
  y: readonly Cell[];
  regressors: readonly Regressor[];
  fixedEffects?: readonly FixedEffect[];
  /** True unless given; ignored with fixed effects, which hold the constant. */
  intercept?: boolean;
  vce: Vce;
}

/** The name the constant is reported under. */
export const CONSTANT = '_cons';

export interface Coefficient {
  name: string;
  estimate: number;
  se: number;
  t: number;
  p: number;
  /** Left out as collinear: no estimate. */
  omitted: boolean;
}

export interface OlsFit {
  ok: true;
  coefficients: Coefficient[];
  n: number;
  /** The parameters estimated, absorbed fixed effects and the constant included. */
  k: number;
  dfResidual: number;
  r2: number;
  adjR2: number;
  f: number;
  fDf: [number, number];
  fP: number;
  vce: Vce;
  fixedEffects: string[];
}

export type OlsProblem = 'no-regressors' | 'too-few-observations';

export type OlsResult = OlsFit | { ok: false; problem: OlsProblem; n: number };

/** The rows where the outcome, every regressor and every fixed effect are present. */
function usableRows(spec: OlsSpec): number[] {
  const rows: number[] = [];
  for (let row = 0; row < spec.y.length; row += 1) {
    const complete =
      isPresent(spec.y[row]) &&
      spec.regressors.every((x) => isPresent(x.values[row])) &&
      (spec.fixedEffects ?? []).every((fe) => (fe.values[row] ?? '') !== '');
    if (complete) rows.push(row);
  }
  return rows;
}

/** The design: its columns, their names, the lengths they are measured against, and the outcome. */
interface Design {
  names: string[];
  columns: Column[];
  scales: number[];
  y: Column;
  absorbed: number;
  hasConstant: boolean;
}

function design(spec: OlsSpec, rows: readonly number[]): Design {
  const pick = (values: readonly Cell[]): Column =>
    Float64Array.from(rows, (row) => values[row] ?? 0);
  const effects: Levels[] = (spec.fixedEffects ?? []).map((fe) =>
    levelsOf(rows.map((row) => fe.values[row] ?? '')),
  );
  const raw = spec.regressors.map((x) => pick(x.values));
  const scales = raw.map((column) => Math.sqrt(dot(column, column)));
  if (effects.length > 0) {
    return {
      names: spec.regressors.map((x) => x.name),
      columns: raw.map((column) => absorb(column, effects)),
      scales,
      y: absorb(pick(spec.y), effects),
      absorbed: absorbedDegrees(effects),
      hasConstant: true,
    };
  }
  const constant = spec.intercept !== false;
  const ones = constant ? [new Float64Array(rows.length).fill(1)] : [];
  return {
    names: [...(constant ? [CONSTANT] : []), ...spec.regressors.map((x) => x.name)],
    columns: [...ones, ...raw],
    scales: [...ones.map(() => Math.sqrt(rows.length)), ...scales],
    y: pick(spec.y),
    absorbed: 0,
    hasConstant: constant,
  };
}

/** The rows of (XᵀX)⁻¹Xᵀ, one per kept column: each estimate is the dot product of its row with y. */
function projections(factored: Factored): Column[] {
  const inverse = invertUpper(factored.r);
  const rows = factored.q[0]?.length ?? 0;
  return inverse.map((row) => {
    const out = new Float64Array(rows);
    row.forEach((weight, l) => {
      const q = factored.q[l];
      if (weight === 0 || !q) return;
      for (let at = 0; at < rows; at += 1) out[at] = (out[at] ?? 0) + weight * (q[at] ?? 0);
    });
    return out;
  });
}

/** The variance matrix of the estimates, by `vce`. */
function varianceOf(
  rows: readonly Column[],
  residuals: Column,
  dfResidual: number,
  vce: Vce,
): number[][] {
  const n = residuals.length;
  if (vce === 'classical') {
    const s2 = dot(residuals, residuals) / dfResidual;
    // (XᵀX)⁻¹ = A Aᵀ for A = (XᵀX)⁻¹Xᵀ.
    return rows.map((a) => rows.map((b) => s2 * dot(a, b)));
  }
  const squared = residuals.map((e) => e * e);
  const scale = n / dfResidual;
  return rows.map((a) =>
    rows.map((b) => {
      let total = 0;
      for (let at = 0; at < n; at += 1) total += (a[at] ?? 0) * (b[at] ?? 0) * (squared[at] ?? 0);
      return scale * total;
    }),
  );
}

/** The Wald F that every slope (each kept estimate but the constant) is zero. */
function waldF(estimates: readonly number[], variance: number[][], slopes: number[], df: number) {
  const q = slopes.length;
  const sub = slopes.map((i) => slopes.map((j) => variance[i]?.[j] ?? 0));
  const inverse = q > 0 ? invertSymmetric(sub) : undefined;
  if (!inverse) return { f: Number.NaN, fDf: [q, df] as [number, number], fP: Number.NaN };
  const b = slopes.map((i) => estimates[i] ?? 0);
  let quad = 0;
  b.forEach((bi, i) => {
    b.forEach((bj, j) => {
      quad += bi * (inverse[i]?.[j] ?? 0) * bj;
    });
  });
  const f = quad / q;
  return { f, fDf: [q, df] as [number, number], fP: upperF(f, q, df) };
}

/** Fits the model. */
export function ols(spec: OlsSpec): OlsResult {
  if (spec.regressors.length === 0) return { ok: false, problem: 'no-regressors', n: 0 };
  const rows = usableRows(spec);
  const built = design(spec, rows);
  const factored = factor(built.columns, built.scales);
  const n = rows.length;
  const k = factored.kept.length + built.absorbed;
  const dfResidual = n - k;
  if (dfResidual <= 0 || factored.kept.length === 0) {
    return { ok: false, problem: 'too-few-observations', n };
  }
  const projection = projections(factored);
  const estimates = projection.map((row) => dot(row, built.y));
  const residuals = Float64Array.from(built.y);
  factored.kept.forEach((column, at) => {
    const x = built.columns[column];
    const b = estimates[at] ?? 0;
    if (x)
      for (let row = 0; row < n; row += 1)
        residuals[row] = (residuals[row] ?? 0) - b * (x[row] ?? 0);
  });
  const variance = varianceOf(projection, residuals, dfResidual, spec.vce);
  const coefficients = coefficientsOf(built.names, factored, estimates, variance, dfResidual);
  const slopes = factored.kept.flatMap((column, at) =>
    built.names[column] === CONSTANT ? [] : [at],
  );
  const fit = goodness(spec, rows, residuals, built.hasConstant, n, k);
  return {
    ok: true,
    coefficients,
    n,
    k,
    dfResidual,
    ...fit,
    ...waldF(estimates, variance, slopes, dfResidual),
    vce: spec.vce,
    fixedEffects: (spec.fixedEffects ?? []).map((fe) => fe.name),
  };
}

function coefficientsOf(
  names: readonly string[],
  factored: Factored,
  estimates: readonly number[],
  variance: number[][],
  df: number,
): Coefficient[] {
  const all = names.map((name, column): Coefficient => {
    const at = factored.kept.indexOf(column);
    if (at === -1)
      return {
        name,
        estimate: Number.NaN,
        se: Number.NaN,
        t: Number.NaN,
        p: Number.NaN,
        omitted: true,
      };
    const estimate = estimates[at] ?? Number.NaN;
    const se = Math.sqrt(variance[at]?.[at] ?? Number.NaN);
    const t = estimate / se;
    return { name, estimate, se, t, p: twoTailedT(t, df), omitted: false };
  });
  // The constant is reported last, as Stata and every journal table have it.
  return [...all.filter((c) => c.name !== CONSTANT), ...all.filter((c) => c.name === CONSTANT)];
}

/** R² (centred where the model has a constant) and adjusted R². */
function goodness(
  spec: OlsSpec,
  rows: readonly number[],
  residuals: Column,
  centred: boolean,
  n: number,
  k: number,
) {
  const y = rows.map((row) => spec.y[row] ?? 0);
  const centre = centred ? mean(y) : 0;
  const total = y.reduce((sum, value) => sum + (value - centre) ** 2, 0);
  const r2 = total > 0 ? 1 - dot(residuals, residuals) / total : Number.NaN;
  const adjR2 = 1 - ((1 - r2) * (n - (centred ? 1 : 0))) / (n - k);
  return { r2, adjR2 };
}
