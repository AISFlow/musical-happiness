/**
 * The columns of a grid mapped, and the cards and properties its rows make,
 * for the in-memory backend, as the server makes them
 * (`crates/server/src/app/import/spreadsheet/columns.rs`,
 * `crates/model/src/spreadsheet_import/plan.rs`): checked mappings refused at
 * `/columns/N`, options matched without case and added at most 100 a
 * property, values of each type or dropped with a warning.
 */
import type { DocNode } from '../../editor/schema.ts';
import type {
  PropertyColor,
  PropertyOption,
  PropertyTemplate,
  PropertyType,
} from '../../logic/wire.ts';
import {
  isImportableType,
  type ColumnMapping,
  type InferredColumn,
  type SpreadsheetPreview,
  type SpreadsheetWarning,
} from '../spreadsheet-import-types.ts';

import { fail } from './refuse.ts';
import {
  chooseTitleColumn,
  inferColumn,
  isEmailAddress,
  parseCheckbox,
  parseDay,
  parseNumber,
  splitChoices,
} from './spreadsheet-cells.ts';
import { warn, type Grid } from './spreadsheet-read.ts';

const INFERENCE_ROWS = 200;
const PREVIEW_ROWS = 10;
const MAX_NEW_OPTIONS = 100;
const MAX_HEADER_CHARS = 200;
const TITLE_MAX_CHARS = 255;
const OPTION_COLORS: PropertyColor[] = [
  'blue',
  'green',
  'orange',
  'purple',
  'yellow',
  'pink',
  'red',
  'brown',
  'gray',
];

export function inferColumns(grid: Grid): InferredColumn[] {
  const sampled = grid.rows.slice(0, INFERENCE_ROWS);
  const values = grid.headers.map((_, index) =>
    sampled.map((row) => (row.cells[index] ?? '').trim()).filter((value) => value !== ''),
  );
  const title = chooseTitleColumn(grid.headers, values);
  return grid.headers.map((header, index) => {
    if (index === title)
      return { index, header, target: 'title', propertyType: 'text', options: [] };
    const kind = inferColumn(header, values[index] ?? []);
    return {
      index,
      header,
      target: 'newProperty',
      propertyType: kind.propertyType,
      options: kind.options,
    };
  });
}

export function previewOf(grid: Grid, fileName: string): SpreadsheetPreview {
  const width = grid.headers.length;
  return {
    fileName,
    format: grid.format,
    encoding: grid.encoding,
    sheets: grid.sheets,
    selectedSheet: grid.selectedSheet,
    headers: grid.headers,
    sampleRows: grid.rows
      .slice(0, PREVIEW_ROWS)
      .map((row) => Array.from({ length: width }, (_, index) => row.cells[index] ?? '')),
    inferredColumns: inferColumns(grid),
    totalRows: grid.rows.length,
    warnings: grid.warnings,
  };
}

/** A column that sets a property: one of the board's, or a new one. */
export type ImportColumn =
  | { readonly column: number; readonly propertyId: string }
  | { readonly column: number; readonly name: string; readonly propertyType: PropertyType };

export interface Layout {
  readonly title: number | undefined;
  readonly body: number | undefined;
  readonly properties: ImportColumn[];
}

const refuseAt = (index: number, detail: string): never =>
  fail(400, detail, { field: String(index), within: 'columns' });

/** The columns as `asked` maps them (as inferred when it maps none), checked. */
export function layoutOf(
  grid: Grid,
  asked: readonly ColumnMapping[] | undefined,
  board: readonly PropertyTemplate[] | undefined,
): Layout {
  const mappings: readonly ColumnMapping[] = asked?.length
    ? asked
    : inferColumns(grid).map((column) => ({
        column: column.index,
        target: column.target,
        propertyType: column.propertyType,
      }));
  const layout = {
    title: undefined as number | undefined,
    body: undefined as number | undefined,
    properties: [] as ImportColumn[],
  };
  const [columns, properties] = [new Set<number>(), new Set<string>()];
  mappings.forEach((mapping, index) => {
    if (columns.has(mapping.column)) refuseAt(index, 'the column is mapped twice');
    columns.add(mapping.column);
    const header = grid.headers[mapping.column];
    if (header === undefined) refuseAt(index, 'the sheet has no such column');
    switch (mapping.target) {
      case 'skip':
        return;
      case 'title':
        if (layout.title !== undefined) refuseAt(index, "only one column is the cards' titles");
        layout.title = mapping.column;
        return;
      case 'body':
        if (layout.body !== undefined) refuseAt(index, "only one column is the cards' bodies");
        layout.body = mapping.column;
        return;
      case 'property': {
        if (!board) return refuseAt(index, 'a new board has no properties to map a column to');
        const property = board.find((each) => each.id === mapping.propertyId);
        if (!property) return refuseAt(index, 'the board has no property of that `propertyId`');
        if (!isImportableType(property.type))
          refuseAt(index, 'a property of that type takes no values from a spreadsheet');
        if (properties.has(property.id))
          refuseAt(index, 'two columns are mapped to the same property');
        properties.add(property.id);
        layout.properties.push({ column: mapping.column, propertyId: property.id });
        return;
      }
      case 'newProperty': {
        const propertyType = mapping.propertyType ?? 'text';
        if (!isImportableType(propertyType))
          refuseAt(index, 'a property of that type takes no values from a spreadsheet');
        const name = mapping.name?.trim() || header || '';
        layout.properties.push({
          column: mapping.column,
          name: Array.from(name).slice(0, MAX_HEADER_CHARS).join(''),
          propertyType,
        });
      }
    }
  });
  return layout;
}

export interface PlannedCard {
  readonly title: string;
  readonly body: DocNode | null;
  readonly properties: Record<string, unknown>;
}

export interface CardsPlan {
  readonly cardProperties: PropertyTemplate[];
  readonly addedPropertyIds: string[];
  readonly cards: PlannedCard[];
  readonly skippedEmptyRows: number;
  readonly warnings: SpreadsheetWarning[];
}

const optionKey = (label: string): string => label.normalize('NFC').trim().toLowerCase();

function bodyOf(markdown: string): DocNode | null {
  const lines = markdown.split('\n');
  return {
    type: 'doc',
    content: lines.map((line) =>
      line.trim() === ''
        ? { type: 'paragraph' }
        : { type: 'paragraph', content: [{ type: 'text', text: line }] },
    ),
  };
}

function valueOf(property: PropertyTemplate, cell: string, keys: Map<string, string>): unknown {
  switch (property.type) {
    case 'number':
      return parseNumber(cell);
    case 'date': {
      const day = parseDay(cell);
      return day === undefined ? undefined : { from: day };
    }
    case 'checkbox': {
      const checked = parseCheckbox(cell);
      return checked === undefined ? undefined : String(checked);
    }
    case 'url':
      return /\s/u.test(cell.trim()) || !/[\p{L}\p{N}]/u.test(cell) ? undefined : cell.trim();
    case 'email':
      return isEmailAddress(cell) ? cell.trim() : undefined;
    case 'select':
      return keys.get(optionKey(cell)) ?? null;
    case 'multiSelect': {
      const ids = splitChoices(cell).map((label) => keys.get(optionKey(label)) ?? null);
      return ids.includes(null) ? null : ids.length === 0 ? undefined : [...new Set(ids)];
    }
    default:
      return cell;
  }
}

/**
 * The option of each label of each property (by property id), the labels of the
 * rows the properties of choices lack added to them first where `newId` is
 * given, at most 100 a property, in the colours in turn.
 */
function optionKeysOf(
  properties: readonly PropertyTemplate[],
  rows: readonly (readonly string[])[],
  newId: (() => string) | undefined,
): Map<string, Map<string, string>> {
  const keysOf = new Map<string, Map<string, string>>();
  properties.forEach((property, at) => {
    const keys = new Map(property.options.map((option) => [optionKey(option.label), option.id]));
    keysOf.set(property.id, keys);
    if (!newId || (property.type !== 'select' && property.type !== 'multiSelect')) return;
    let added = 0;
    for (const cells of rows) {
      const labels =
        property.type === 'select'
          ? [cells[at] ?? ''].filter(Boolean)
          : splitChoices(cells[at] ?? '');
      for (const label of labels) {
        if (keys.has(optionKey(label)) || added === MAX_NEW_OPTIONS) continue;
        const option: PropertyOption = {
          id: newId(),
          label,
          color: OPTION_COLORS[property.options.length % OPTION_COLORS.length] ?? 'gray',
        };
        property.options.push(option);
        keys.set(optionKey(label), option.id);
        added += 1;
      }
    }
  });
  return keysOf;
}

/** The properties after the rows, and the cards they make, as the server plans them. */
export function planCards(
  grid: Grid,
  layout: Layout,
  existing: readonly PropertyTemplate[],
  newId: () => string,
  addOptions: boolean,
): CardsPlan {
  const warnings = [...grid.warnings];
  const cardProperties: PropertyTemplate[] = existing.map((property) => ({
    ...property,
    options: [...property.options],
  }));
  const addedPropertyIds: string[] = [];
  const columns = layout.properties.map((column) => {
    if ('propertyId' in column) {
      const property = cardProperties.find((each) => each.id === column.propertyId);
      if (!property) return fail(409, 'the property changed while the sheet was read');
      return { column: column.column, property };
    }
    const property: PropertyTemplate = {
      id: newId(),
      name: column.name,
      type: column.propertyType,
      options: [],
    };
    cardProperties.push(property);
    addedPropertyIds.push(property.id);
    return { column: column.column, property };
  });
  let skippedEmptyRows = grid.skippedEmptyRows;
  const rows = grid.rows.flatMap((row) => {
    const cell = (at: number | undefined): string =>
      at === undefined ? '' : (row.cells[at] ?? '').trim();
    const cells = columns.map(({ column }) => cell(column));
    if (
      cell(layout.title) === '' &&
      cell(layout.body) === '' &&
      cells.every((each) => each === '')
    ) {
      skippedEmptyRows += 1;
      return [];
    }
    return [{ row, cells }];
  });
  const keysOf = optionKeysOf(
    columns.map(({ property }) => property),
    rows.map(({ cells }) => cells),
    addOptions ? newId : undefined,
  );
  const cards = rows.map(({ row, cells }) => {
    let title = (layout.title === undefined ? '' : (row.cells[layout.title] ?? '')).trim();
    if (Array.from(title).length > TITLE_MAX_CHARS) {
      title = Array.from(title).slice(0, TITLE_MAX_CHARS).join('');
      warn(
        warnings,
        'titleCut',
        `the title was cut to ${TITLE_MAX_CHARS} characters`,
        row.number,
        layout.title,
      );
    }
    const properties: Record<string, unknown> = {};
    columns.forEach(({ column, property }, index) => {
      const text = cells[index] ?? '';
      if (text === '') return;
      const value = valueOf(property, text, keysOf.get(property.id) ?? new Map<string, string>());
      if (value === undefined || value === null) {
        const code = value === null ? 'optionLimit' : 'valueDropped';
        warn(
          warnings,
          code,
          `the value does not fit the property "${property.name}"`,
          row.number,
          column,
        );
        return;
      }
      properties[property.id] = value;
    });
    const markdown = layout.body === undefined ? '' : (row.cells[layout.body] ?? '').trim();
    return { title, body: markdown === '' ? null : bodyOf(markdown), properties };
  });
  return { cardProperties, addedPropertyIds, cards, skippedEmptyRows, warnings };
}
