/**
 * What the server computes of a board's formulas and rollups, as the web asks
 * for it (`Computed`, through the backend's `computed`): the values of the
 * board's cards, and what a formula would come to before it is stored.
 */
import type { ComputedCards, ComputedValue } from '../logic/computed.svelte.ts';

/** The type a formula comes to. */
export type FormulaType = 'number' | 'text' | 'bool' | 'date';

/** What is wrong with a formula, as the server tells it apart. */
export type FormulaErrorKind =
  | 'tooLong'
  | 'syntax'
  | 'tooDeep'
  | 'tooManyNodes'
  | 'unknownFunction'
  | 'arity'
  | 'unknownProperty'
  | 'ambiguousProperty'
  | 'unsupportedProperty'
  | 'typeMismatch'
  | 'cycle';

/**
 * What is wrong with a formula, and the character it is at, counted from 0; for
 * a type mismatch, the type the place takes (where it takes one) and the type found.
 */
export interface FormulaError {
  kind: FormulaErrorKind;
  at: number;
  expected?: FormulaType | undefined;
  found?: FormulaType | undefined;
}

/** What a formula would come to on a board: its type and values, or what is wrong. */
export interface FormulaPreview {
  valueType?: FormulaType | undefined;
  error?: FormulaError | undefined;
  /** By card identifier, the board's oldest cards where it comes to something. */
  values: Readonly<Record<string, ComputedValue>>;
}

export interface Computed {
  /** The computed values of the board's cards, as the reader's clock and zone count them. */
  values(workspaceId: string, boardId: string): Promise<ComputedCards>;
  /** What `formula` would come to as the formula of `propertyId` (a new one where none is named). */
  preview(
    workspaceId: string,
    boardId: string,
    formula: string,
    propertyId?: string,
  ): Promise<FormulaPreview>;
}

/** The calls of computed values, which the server's backend fetches as their own chunk the first time. */
export interface ComputedOfBackend {
  readonly computed?: () => Promise<Computed>;
}
