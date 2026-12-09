/**
 * The specification of an extraction as the workbench builds it: a draft of the visual
 * editor, the `AccountingSpec` it makes, that spec as TOML for the text editor, and the
 * rows of a preview as CSV for the academic studio. Identifiers are the service's; the
 * server checks every one of them again.
 */
import type { AccountingSpec } from '$lib/state/accounting-types.ts';

import type { AccountingCell } from './documents.ts';

/** Path segment under `/w/{workspaceId}/` for the secret accounting workbench. */
export const ACCOUNTING_ROUTE_SLUG = 'accounting-data';

export type AccountingBasis = '' | 'consolidated' | 'separate' | 'both';
export type AccountingMissing = '' | 'keep_with_status' | 'complete_cases';

/** What the visual editor holds; empty text is the service's default. */
export interface SpecDraft {
  variables: string[];
  curatedView: string;
  periodFrom: string;
  periodTo: string;
  corpCodes: string;
  basis: AccountingBasis;
  pointInTime: boolean;
  missingPolicy: AccountingMissing;
}

/** At most this many variables per extraction, as the server enforces. */
export const MAX_VARIABLES = 64;

/** At most this many companies, as the server takes them. */
export const MAX_CORP_CODES = 1000;

/** A period as the service reads one: a year, a month, or a calendar day. */
const PERIOD = /^(\d{4})(?:-(\d{2})(?:-(\d{2}))?)?$/;

function daysInMonth(year: number, month: number): number {
  if (month === 2) {
    return year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0) ? 29 : 28;
  }
  return month === 4 || month === 6 || month === 9 || month === 11 ? 30 : 31;
}

/** Whether `text` is a calendar-valid `YYYY`, `YYYY-MM`, or `YYYY-MM-DD` period. */
export function isValidPeriod(text: string): boolean {
  const match = PERIOD.exec(text);
  if (!match) return false;
  const year = Number(match[1]);
  if (year < 1) return false;
  if (match[2] === undefined) return true;
  const month = Number(match[2]);
  if (month < 1 || month > 12) return false;
  if (match[3] === undefined) return true;
  const day = Number(match[3]);
  return day >= 1 && day <= daysInMonth(year, month);
}

export const emptyDraft = (): SpecDraft => ({
  variables: [],
  curatedView: '',
  periodFrom: '',
  periodTo: '',
  corpCodes: '',
  basis: '',
  pointInTime: false,
  missingPolicy: '',
});

/** The company codes of `text`, split at commas, spaces and line breaks, each once. */
export function corpCodesOf(text: string): string[] {
  return [...new Set(text.split(/[\s,]+/).filter((code) => code !== ''))];
}

/** What is wrong with `draft` before it is sent; undefined when nothing is. */
export type DraftProblem = 'variables' | 'period' | 'corpCodes';

export function draftProblem(draft: SpecDraft): DraftProblem | undefined {
  if (draft.variables.length === 0 || draft.variables.length > MAX_VARIABLES) return 'variables';
  const from = draft.periodFrom.trim();
  const to = draft.periodTo.trim();
  if (from !== '' && !isValidPeriod(from)) return 'period';
  if (to !== '' && !isValidPeriod(to)) return 'period';
  if (from !== '' && to !== '' && (from.length !== to.length || from > to)) return 'period';
  if (corpCodesOf(draft.corpCodes).length > MAX_CORP_CODES) return 'corpCodes';
  return undefined;
}

/** The specification `draft` makes, for the dictionary `dictionaryVersion` if one was read. */
export function specOf(draft: SpecDraft, dictionaryVersion?: string): AccountingSpec {
  const corpCodes = corpCodesOf(draft.corpCodes);
  const [periodFrom, periodTo] = [draft.periodFrom.trim(), draft.periodTo.trim()];
  return {
    variables: [...draft.variables],
    ...(draft.curatedView ? { curatedView: draft.curatedView } : {}),
    ...(periodFrom ? { periodFrom } : {}),
    ...(periodTo ? { periodTo } : {}),
    ...(corpCodes.length > 0 ? { corpCodes } : {}),
    ...(draft.basis ? { basis: draft.basis } : {}),
    ...(draft.pointInTime ? { pointInTime: true } : {}),
    ...(draft.missingPolicy ? { missingPolicy: draft.missingPolicy } : {}),
    ...(dictionaryVersion ? { dictionaryVersion } : {}),
  };
}

/**
 * `value` as a TOML basic string: JSON's escapes of a string (`\"`, `\\`, `\n`, `\t`,
 * `\b`, `\f`, `\r`, `\u00XX`) are TOML's too; only DEL, which JSON leaves as it is, is
 * escaped besides.
 */
function tomlString(value: string): string {
  return JSON.stringify(value).replaceAll('\u007f', '\\u007f');
}

/** `spec` as the TOML text the service reads (`specToml`), its keys in snake case. */
export function tomlOf(spec: AccountingSpec): string {
  const lines = [`variables = [${spec.variables.map(tomlString).join(', ')}]`];
  const scalar = (key: string, value: string | undefined): void => {
    if (value !== undefined) lines.push(`${key} = ${tomlString(value)}`);
  };
  scalar('release_id', spec.releaseId);
  scalar('curated_view', spec.curatedView);
  scalar('period_from', spec.periodFrom);
  scalar('period_to', spec.periodTo);
  if (spec.corpCodes && spec.corpCodes.length > 0) {
    lines.push(`corp_codes = [${spec.corpCodes.map(tomlString).join(', ')}]`);
  }
  scalar('basis', spec.basis);
  if (spec.pointInTime !== undefined) lines.push(`point_in_time = ${String(spec.pointInTime)}`);
  scalar('selection_policy', spec.selectionPolicy);
  scalar('missing_policy', spec.missingPolicy);
  scalar('dictionary_version', spec.dictionaryVersion);
  return `${lines.join('\n')}\n`;
}

function csvCell(cell: AccountingCell): string {
  if (cell === null) return '';
  const value = String(cell);
  return /[",\r\n]/.test(value) || value !== value.trim()
    ? `"${value.replace(/"/g, '""')}"`
    : value;
}

/** The rows of a preview as CSV, in the order of `columns`, with a header. */
export function csvOf(
  columns: readonly string[],
  rows: readonly Readonly<Record<string, AccountingCell>>[],
): string {
  const lines = [columns.map(csvCell).join(',')];
  for (const row of rows) lines.push(columns.map((name) => csvCell(row[name] ?? null)).join(','));
  return `${lines.join('\n')}\n`;
}
