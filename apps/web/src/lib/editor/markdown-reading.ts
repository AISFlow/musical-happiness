/**
 * How a Markdown text is taken apart (`marked`) before markdown.ts makes blocks
 * of it: GitHub's Markdown, a single line break a line break, and formulas.
 *
 * A formula is taken out of a line first and as it is written, as the server
 * does: read as text, `$\{1,2\}$` would lose its backslashes and `$a*b*c$`
 * would be half in italics. What is a formula and what an amount of money is
 * math-tokens.ts's to say.
 */
import type { MarkedOptions, Token, TokenizerExtensionFunction } from 'marked';

import { parseMathTokens } from '../logic/math-tokens.ts';

/** The type of the token of a formula in a line; its `latex` is its source. */
export const FORMULA = 'formula';

/** What may be a formula: up to the first `$` (or `$$`) that no backslash is before. */
const MAY_BE_FORMULA = /^(?:\$\$(?:\\[^]|[^\\$]|\$(?!\$))+\$\$|\$(?:\\[^\n]|[^\\$\n])+\$)/;
/** What a `$` beside it makes no formula (`US$5`, `$5$6`). */
const JOINED_BEFORE = /[\p{L}\p{N}$]$/u;
const JOINED_AFTER = /^[\p{L}\p{N}$]/u;

const formula: TokenizerExtensionFunction = (src) => {
  const raw = MAY_BE_FORMULA.exec(src)?.[0];
  if (raw === undefined) return undefined;
  const after = JOINED_AFTER.exec(src.slice(raw.length, raw.length + 2))?.[0] ?? '';
  const read = parseMathTokens(raw + after).find(({ kind }) => kind !== 'text');
  if (!read || read.kind === 'text' || read.raw !== raw) return undefined;
  return { type: FORMULA, raw, latex: read.latex };
};

/**
 * Whether what is before a formula makes it none. Asked once the line is taken apart: until
 * then the text before grows with every `$`, and to look at its end each time reads all of it.
 */
export function joinsFormula(before: Token | undefined, formulaRaw: string): boolean {
  // An escaped letter is a letter by itself.
  if (!before || before.type === 'escape') return false;
  const last = JOINED_BEFORE.exec(before.raw.slice(-2))?.[0] ?? '';
  // `$$…$$` is a formula after a letter too.
  return last !== '' && (last === '$' || !formulaRaw.startsWith('$$'));
}

export const READING: MarkedOptions = {
  gfm: true,
  breaks: true,
  extensions: {
    renderers: {},
    childTokens: {},
    inline: [formula],
    startInline: [
      (src) => {
        const start = src.indexOf('$');
        return start < 0 ? undefined : start;
      },
    ],
  },
};
