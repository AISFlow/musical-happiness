/**
 * What the formula builder writes for its reader: the properties and functions
 * it offers as chips and what each puts at the caret, the ready-made formulas
 * that fit the properties of a board, and where an error of the server is in
 * the text. The language itself is the server's (`crates/model/src/formula.rs`).
 */
import type { PropertyTemplate, PropertyType } from './wire.ts';

/** A text with its caret, as a chip leaves the field: a selection from `start` to `end`. */
export interface Written {
  text: string;
  start: number;
  end: number;
}

/** The kinds whose values would name people, files or other cards: no formula reads them. */
const UNREAD: ReadonlySet<PropertyType> = new Set([
  'person',
  'multiPerson',
  'createdBy',
  'updatedBy',
  'file',
  'relation',
]);

const DATES: ReadonlySet<PropertyType> = new Set(['date', 'createdTime', 'updatedTime']);

/** The properties of a board a formula of `ownId` may name. */
export function formulaProperties(
  properties: readonly PropertyTemplate[],
  ownId: string,
): PropertyTemplate[] {
  return properties.filter((other) => other.id !== ownId && !UNREAD.has(other.type));
}

/**
 * How a formula names `property`: by its name, or by its identifier where
 * another of `all` the board's has that name, of whatever kind, which the
 * server refuses (or it has none). A name goes before an identifier: where
 * another is called what the identifier is, nothing names `property`, and its
 * name is written, which is refused, rather than what would read the other.
 */
export function propertyReference(
  property: PropertyTemplate,
  all: readonly PropertyTemplate[],
): string {
  const alone = all.filter((other) => other.name === property.name).length === 1;
  const named = (alone && property.name !== '') || all.some(({ name }) => name === property.id);
  const name = named ? property.name : property.id;
  return `prop("${name.replaceAll(/["\\]/g, String.raw`\$&`)}")`;
}

/** A function chip: its name, and what stands after its first argument. */
export interface FunctionChip {
  name: string;
  /** Its arguments, as its tooltip shows them. */
  takes: string;
  rest: string;
}

const chip = (name: string, takes: string, rest = ''): FunctionChip => ({ name, takes, rest });

/** The functions the builder offers, those a board asks for most first. */
export const FUNCTION_CHIPS: readonly FunctionChip[] = [
  chip('if', 'condition, then, else', ', "", ""'),
  chip('daysUntil', 'date'),
  chip('isOverdue', 'date'),
  chip('coalesce', 'value, instead', ', 0'),
  chip('dateAdd', 'date, amount, "days" | "weeks" | "months"', ', 1, "days"'),
  chip('formatDate', 'date'),
  chip('daysBetween', 'from, to', ', '),
  chip('empty', 'value'),
  chip('round', 'number, decimals', ', 1'),
  chip('floor', 'number'),
  chip('ceil', 'number'),
  chip('abs', 'number'),
  chip('min', 'a, b, …', ', '),
  chip('max', 'a, b, …', ', '),
  chip('concat', 'a, b, …', ', '),
  chip('contains', 'text, part', ', ""'),
  chip('replace', 'text, from, to', ', "", ""'),
  chip('lower', 'text'),
  chip('upper', 'text'),
  chip('trim', 'text'),
  chip('len', 'text'),
];

/** `inserted` in place of what is selected, with the caret after it. */
export function insertText({ text, start, end }: Written, inserted: string): Written {
  const caret = start + inserted.length;
  return { text: text.slice(0, start) + inserted + text.slice(end), start: caret, end: caret };
}

/**
 * A call of `of` in place of what is selected, which becomes its first
 * argument: the caret is there where nothing was selected, and after the call
 * where something was.
 */
export function insertCall(written: Written, of: FunctionChip): Written {
  const selected = written.text.slice(written.start, written.end);
  const call = insertText(written, `${of.name}(${selected}${of.rest})`);
  if (selected !== '') return call;
  const caret = written.start + of.name.length + 1;
  return { ...call, start: caret, end: caret };
}

/**
 * Where the character `at` of `text` is, which the server counts in characters
 * and a field in UTF-16 units: the text before it, itself (nothing at the end
 * of the text), and what follows, each side cut to `around` characters.
 */
export function errorPlace(
  text: string,
  at: number,
  around = 24,
): { before: string; found: string; after: string; start: number; end: number } {
  const characters = Array.from(text);
  const place = Math.min(Math.max(at, 0), characters.length);
  const found = characters[place] ?? '';
  const start = characters.slice(0, place).join('').length;
  const before = characters.slice(Math.max(place - around, 0), place).join('');
  const after = characters.slice(place + 1, place + 1 + around).join('');
  return {
    before: place > around ? `…${before}` : before,
    found,
    after: characters.length > place + 1 + around ? `${after}…` : after,
    start,
    end: start + found.length,
  };
}

export type PresetId = 'countdown' | 'overdue' | 'variance' | 'leadTime';

/** A ready-made formula: `formula` is missing where the board has no properties for it. */
export interface FormulaPreset {
  id: PresetId;
  formula: string | undefined;
}

/** The first of `among` whose name `named` fits, or else the first there is. */
function likeliest(
  among: readonly PropertyTemplate[],
  named: RegExp,
): PropertyTemplate | undefined {
  return among.find((property) => named.test(property.name)) ?? among[0];
}

/**
 * The ready-made formulas for `ownId` of a board, written of `all` its properties:
 * those whose names say what they are where there are such, or else the first of
 * their kind. `words` are what a card is called that is late and that is not.
 */
export function formulaPresets(
  {
    all,
    ownId,
    dueId,
  }: {
    all: readonly PropertyTemplate[];
    ownId: string;
    dueId?: string | null | undefined;
  },
  words: { late: string; onTime: string },
): FormulaPreset[] {
  const refer = (property: PropertyTemplate): string => propertyReference(property, all);
  const properties = formulaProperties(all, ownId);
  const dates = properties.filter((property) => property.type === 'date');
  const due =
    dates.find((property) => property.id === dueId) ??
    likeliest(dates, /due|deadline|end|마감|종료/i);

  const numbers = properties.filter((property) => property.type === 'number');
  const spent = numbers.find((property) => /spent|actual|cost|지출|실제|비용/i.test(property.name));
  const budget = likeliest(
    numbers.filter((property) => property !== spent),
    /budget|plan|estimate|예산|계획|예상/i,
  );
  const against = spent ?? numbers.find((property) => property !== budget);

  const moments = properties.filter((property) => DATES.has(property.type));
  const finish =
    moments.find((property) => /done|finish|complete|deliver|완료|납품/i.test(property.name)) ??
    due ??
    moments.find((property) => property.type === 'updatedTime');
  const begin =
    moments.find(
      (property) => property !== finish && /start|begin|order|시작|착수|주문/i.test(property.name),
    ) ??
    moments.find((property) => property !== finish && property.type === 'createdTime') ??
    moments.find((property) => property !== finish);

  const quoted = (word: string): string => `"${word.replaceAll(/["\\]/g, String.raw`\$&`)}"`;
  return [
    { id: 'countdown', formula: due && `daysUntil(${refer(due)})` },
    {
      id: 'overdue',
      formula:
        due &&
        `if(empty(${refer(due)}), "", if(isOverdue(${refer(due)}), ${quoted(words.late)}, ${quoted(words.onTime)}))`,
    },
    {
      id: 'variance',
      formula: budget && against && `${refer(budget)} - ${refer(against)}`,
    },
    {
      id: 'leadTime',
      formula: begin && finish && `daysBetween(${refer(begin)}, ${refer(finish)})`,
    },
  ];
}
