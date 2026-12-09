/**
 * What the accounting data service answered, as the workbench shows it. The server passes
 * the service's JSON objects on as they came (`AccountingDocument`): these readers keep what
 * they recognise and drop an entry that is not as the service's protocol says, so a newer
 * service adds keys without breaking the page. The app knows no dataset of its own: every
 * variable, view, table and licence class is the service's.
 */
import type { AccountingDocument } from '$lib/state/accounting-types.ts';

/** A cell of a preview: decimals and integers of 2^53 or more come as strings. */
export type AccountingCell = string | number | boolean | null;

export interface AccountingVariable {
  name: string;
  label: string;
  category: string;
  sourceTable: string;
  unit: string;
  licenseClass: string;
  definition: string;
}

export interface AccountingView {
  name: string;
  label: string;
  description: string;
  grain: string[];
  defaultVariables: string[];
  variables: string[];
}

export interface AccountingDictionary {
  version: string;
  variables: AccountingVariable[];
  views: AccountingView[];
}

export interface AccountingRelease {
  releaseId: string;
  createdAt: string;
  licenseClass: string;
  note: string;
  tableCount: number;
  dictionaryVersion: string;
}

export interface AccountingStatus {
  /** Whether the server's operator configured a service at all. */
  configured: boolean;
  /** `ok`, `no_release`, or what else the service said of its health. */
  health: string;
  release: AccountingRelease | undefined;
}

export type ColumnRole = 'spine' | 'policy' | 'variable' | 'provenance' | 'status';

export interface AccountingColumn {
  name: string;
  role: ColumnRole | undefined;
  variable: string | undefined;
  label: string | undefined;
  unit: string | undefined;
}

export interface AccountingPreview {
  releaseId: string;
  licenseClass: string;
  /** The licence class of each table the extraction read. */
  licenseClasses: [string, string][];
  /** The tables the extraction read. */
  tables: string[];
  specSha256: string;
  canonicalSpecToml: string;
  columns: AccountingColumn[];
  totalMatchedRows: number;
  rows: Record<string, AccountingCell>[];
}

export interface AccountingLineage {
  table: string | undefined;
  obsId: string | undefined;
  rawId: string;
  locator: string;
  resolver: string;
  licenseClass: string;
  snippet: string;
  truncated: boolean;
  maxSnippetBytes: number;
}

const ROLES: readonly ColumnRole[] = ['spine', 'policy', 'variable', 'provenance', 'status'];

const objectOf = (value: unknown): Readonly<Record<string, unknown>> | undefined =>
  typeof value === 'object' && value !== null && !Array.isArray(value)
    ? (value as Readonly<Record<string, unknown>>)
    : undefined;
const text = (value: unknown): string => (typeof value === 'string' ? value : '');
const optional = (value: unknown): string | undefined =>
  typeof value === 'string' && value !== '' ? value : undefined;
const texts = (value: unknown): string[] =>
  Array.isArray(value) ? value.filter((one): one is string => typeof one === 'string') : [];
const count = (value: unknown): number =>
  typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : 0;
const isCell = (value: unknown): value is AccountingCell =>
  value === null || ['string', 'number', 'boolean'].includes(typeof value);

function variableOf(value: unknown): AccountingVariable | undefined {
  const one = objectOf(value);
  const name = optional(one?.name);
  if (!one || !name) return undefined;
  return {
    name,
    label: text(one.labelKo) || name,
    category: text(one.category),
    sourceTable: text(one.sourceTable),
    unit: text(one.unit),
    licenseClass: text(one.licenseClass),
    definition: text(one.definitionKo),
  };
}

function viewOf(value: unknown): AccountingView | undefined {
  const one = objectOf(value);
  const name = optional(one?.name);
  if (!one || !name) return undefined;
  return {
    name,
    label: text(one.labelKo) || name,
    description: text(one.descriptionKo),
    grain: texts(one.grain),
    defaultVariables: texts(one.defaultVariables),
    variables: texts(one.variables),
  };
}

const defined = <T>(each: T | undefined): each is T => each !== undefined;

/** The dictionary of variables and curated views (`getAccountingDictionary`). */
export function dictionaryOf(document: AccountingDocument): AccountingDictionary {
  const variables = Array.isArray(document.variables) ? document.variables : [];
  const views = Array.isArray(document.curatedViews) ? document.curatedViews : [];
  return {
    version: text(document.dictionaryVersion),
    variables: variables.map(variableOf).filter(defined),
    views: views.map(viewOf).filter(defined),
  };
}

function releaseOf(value: unknown): AccountingRelease | undefined {
  const one = objectOf(value);
  const releaseId = optional(one?.releaseId);
  if (!one || !releaseId) return undefined;
  return {
    releaseId,
    createdAt: text(one.createdAt),
    licenseClass: text(one.licenseClass),
    note: text(one.note),
    tableCount: Array.isArray(one.tables) ? one.tables.length : 0,
    dictionaryVersion: text(one.dictionaryVersion),
  };
}

/** The service's status (`getAccountingDataStatus`): configured, its health and release. */
export function statusOf(document: AccountingDocument): AccountingStatus {
  const health = objectOf(document.health);
  return {
    configured: document.configured === true,
    health: text(health?.status) || 'unknown',
    release: releaseOf(document.release),
  };
}

function columnOf(value: unknown): AccountingColumn | undefined {
  const one = objectOf(value);
  const name = optional(one?.name);
  if (!one || !name) return undefined;
  const role = ROLES.find((each) => each === one.role);
  return {
    name,
    role,
    variable: optional(one.variable),
    label: optional(one.labelKo),
    unit: optional(one.unit),
  };
}

function rowOf(value: unknown, names: readonly string[]): Record<string, AccountingCell> {
  const one = objectOf(value) ?? {};
  const row: Record<string, AccountingCell> = {};
  for (const name of names) {
    const cell = one[name];
    row[name] = isCell(cell) ? cell : null;
  }
  return row;
}

/** A preview of an extraction (`previewAccountingExtraction`), its columns in order. */
export function previewOf(document: AccountingDocument): AccountingPreview {
  const info = Array.isArray(document.columnInfo)
    ? document.columnInfo.map(columnOf).filter(defined)
    : [];
  const byName = new Map(info.map((column) => [column.name, column]));
  // A column the service names twice is read once: the screen keys its columns by name.
  const columns: AccountingColumn[] = [...new Set(texts(document.columns))].map(
    (name) =>
      byName.get(name) ?? {
        name,
        role: undefined,
        variable: undefined,
        label: undefined,
        unit: undefined,
      },
  );
  const provenance = new Set(texts(document.provenanceColumns));
  for (const column of columns) if (provenance.has(column.name)) column.role = 'provenance';
  const names = columns.map((column) => column.name);
  const classes = objectOf(document.licenseClasses) ?? {};
  return {
    releaseId: text(document.releaseId),
    licenseClass: text(document.licenseClass),
    licenseClasses: Object.entries(classes).flatMap(([table, licence]) =>
      typeof licence === 'string' ? [[table, licence] as [string, string]] : [],
    ),
    tables: Object.keys(objectOf(document.tables) ?? {}),
    specSha256: text(document.specSha256),
    canonicalSpecToml: text(document.canonicalSpecToml),
    columns,
    totalMatchedRows: count(document.totalMatchedRows),
    rows: Array.isArray(document.rows) ? document.rows.map((row) => rowOf(row, names)) : [],
  };
}

/** Where a value came from (`resolveAccountingLineage`). */
export function lineageOf(document: AccountingDocument): AccountingLineage {
  return {
    table: optional(document.table),
    obsId: optional(document.obsId),
    rawId: text(document.rawId),
    locator: text(document.locator),
    resolver: text(document.resolver),
    licenseClass: text(document.licenseClass),
    snippet: text(document.snippet),
    truncated: document.truncated === true,
    maxSnippetBytes: count(document.maxSnippetBytes),
  };
}

/**
 * The table an observation of the provenance column `column` belongs to: the source table
 * of the variable the column names, or the one table the preview read. Undefined when
 * neither tells.
 */
export function provenanceTable(
  column: AccountingColumn,
  dictionary: AccountingDictionary | undefined,
  preview: AccountingPreview,
): string | undefined {
  const variable = column.variable
    ? dictionary?.variables.find((one) => one.name === column.variable)
    : undefined;
  if (variable?.sourceTable) return variable.sourceTable;
  return preview.tables.length === 1 ? preview.tables[0] : undefined;
}
