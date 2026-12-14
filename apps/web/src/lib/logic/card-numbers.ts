/**
 * The numbers of a board's cards as a reader writes and finds them: `#12`
 * names the card numbered 12 on its board (the server numbers them from 1,
 * `Card.number`). A body never holds the number: what `#12` puts is a
 * reference to the card, by its identifier.
 */
import { CARDS } from '$lib/api/contract-bounds.ts';

import { foldCase } from './text.ts';
import type { Card } from './wire.ts';

/** The highest number a card can have (the contract's `int32`). */
const HIGHEST_NUMBER = 2_147_483_647;

/** Format of a board's project unique card ID prefix (e.g. `LAB`, `DEV2`). */
export const CARD_ID_PREFIX_MIN_CHARS = CARDS.idPrefixMinChars;
export const CARD_ID_PREFIX_MAX_CHARS = CARDS.idPrefixMaxChars;
export const CARD_ID_PREFIX_PATTERN = new RegExp(CARDS.idPrefixPattern);

const CARD_KEY_QUERY_PATTERN = new RegExp(
  `^([A-Za-z][A-Za-z0-9]{${String(CARDS.idPrefixMinChars - 1)},${String(CARDS.idPrefixMaxChars - 1)}})-(\\d*)$`,
);
const CARD_KEY_NEEDLE_PATTERN = new RegExp(
  `^[A-Z][A-Z0-9]{0,${String(CARDS.idPrefixMaxChars - 1)}}-?\\d*$`,
);

/** How many cards `#` offers at most. */
export const NAMED_AT_MOST = 8;

/**
 * The attribute of the link that a card's copied link carries as HTML
 * (`components/card-number/card-link.ts`): the words under it are for other
 * apps, and a body of this app pastes the address under it instead.
 */
export const COPIED_CARD_LINK = 'data-card-link';

/** Normalizes user input for a board card ID prefix (`lab` -> `LAB`). */
export function normalizeCardIdPrefix(value: string): string {
  return value.trim().toUpperCase();
}

/** Whether `value` is a valid board card ID prefix (`^[A-Z][A-Z0-9]{1,7}$`). */
export function isValidCardIdPrefix(value: string): boolean {
  return CARD_ID_PREFIX_PATTERN.test(value);
}

/** Formats a board's unique card key (`LAB-42`) when both prefix and positive number exist. */
export function formatCardKey(
  prefix: string | null | undefined,
  number: number | undefined,
): string | undefined {
  if (!prefix || number === undefined || number < 1) return undefined;
  return `${prefix}-${String(number)}`;
}

/** Displays `LAB-42` when prefixed, otherwise `#42`, or `undefined` when unnumbered. */
export function cardKeyOrNumber(
  card: { number?: number; cardKey?: string },
  boardPrefix?: string | null,
): string | undefined {
  const key = card.cardKey ?? formatCardKey(boardPrefix, card.number);
  if (key) return key;
  return card.number === undefined ? undefined : cardNumberText(card.number);
}

/**
 * Parses a card key search token (`#LAB-42`, `LAB-42`, `#LAB-`, `LAB-`) case-insensitively.
 * Returns `{ prefix, number }` for an exact key or `{ prefix }` for a prefix listing query.
 */
export function parseCardKeyQuery(text: string): { prefix: string; number?: number } | undefined {
  const raw = text.trim().replace(/^#/, '');
  const match = CARD_KEY_QUERY_PATTERN.exec(raw);
  if (!match?.[1]) return undefined;
  const prefix = match[1].toUpperCase();
  const digits = match[2] ?? '';
  if (digits === '') return { prefix };
  const normalized = digits.replace(/^0+/, '');
  if (normalized === '' || normalized.length > 10) return undefined;
  const number = Number(normalized);
  return number <= HIGHEST_NUMBER ? { prefix, number } : undefined;
}

/**
 * The number a text names: `12` or `#12`, as `Card.number` writes it (no
 * leading zero, no sign, no space within); none for anything else.
 */
export function cardNumberOf(text: string): number | undefined {
  const match = /^#?([1-9]\d{0,9})$/.exec(text.trim());
  if (!match?.[1]) return undefined;
  const number = Number(match[1]);
  return number <= HIGHEST_NUMBER ? number : undefined;
}

/**
 * The positive card number named by a `#`-prefixed search query (`#12`, or
 * `#00012` normalized to `12`), matching the server's card-number search rule:
 * `#` followed solely by ASCII digits whose value is at least 1 and at most
 * `HIGHEST_NUMBER`. Returns `undefined` for bare digits, zero, mixed text, or
 * overflow.
 */
export function hashCardNumberOf(text: string): number | undefined {
  const match = /^#(\d+)$/.exec(text.trim());
  if (!match?.[1]) return undefined;
  const normalized = match[1].replace(/^0+/, '');
  if (normalized === '' || normalized.length > 10) return undefined;
  const number = Number(normalized);
  return number <= HIGHEST_NUMBER ? number : undefined;
}

/** How a card's number is shown: `#12`. */
export function cardNumberText(number: number): string {
  return `#${String(number)}`;
}

/**
 * The cards that what was typed after `#` names, `NAMED_AT_MOST` at most:
 * for digits or prefixed keys (`LAB-42`, `LAB-`), matching keys/numbers first
 * lowest-first; then cards whose title has every word of it, newest first.
 */
export function cardsNamed(
  cards: readonly Card[],
  typed: string,
  boardPrefix?: string | null,
): Card[] {
  const words = foldCase(typed)
    .split(/\s+/u)
    .filter((word) => word !== '');
  if (words.length === 0) return [];
  const [first] = words;
  const keyNeedle = words.length === 1 && first !== undefined ? first.toUpperCase() : undefined;
  const byKey =
    keyNeedle && CARD_KEY_NEEDLE_PATTERN.test(keyNeedle)
      ? cards
          .filter((card) => {
            const key = card.cardKey ?? formatCardKey(boardPrefix, card.number);
            return key?.toUpperCase().startsWith(keyNeedle) ?? false;
          })
          .sort((a, b) => (a.number ?? 0) - (b.number ?? 0))
      : [];
  const digits =
    words.length === 1 && first !== undefined && /^\d+$/.test(first) ? first : undefined;
  const keyIds = new Set(byKey.map((card) => card.id));
  const byNumber = digits
    ? cards
        .filter(
          (card) =>
            !keyIds.has(card.id) &&
            card.number !== undefined &&
            String(card.number).startsWith(digits),
        )
        .sort((a, b) => (a.number ?? 0) - (b.number ?? 0))
    : [];
  const taken = new Set([...keyIds, ...byNumber.map((card) => card.id)]);
  const byTitle = cards
    .filter((card) => !taken.has(card.id))
    .filter((card) => words.every((word) => foldCase(card.title).includes(word)))
    .sort((a, b) => b.updatedAt - a.updatedAt || a.id.localeCompare(b.id));
  return [...byKey, ...byNumber, ...byTitle].slice(0, NAMED_AT_MOST);
}
