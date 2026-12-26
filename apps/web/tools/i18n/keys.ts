/**
 * The key sets, the placeholders and the use of the message files, held
 * against the base locale.
 *
 * A locale may lack keys: the compiled message falls back to the base locale.
 * It may not have a key the base locale lacks, because nothing can call such
 * a message. The locales named as complete may not lack any key either. A key
 * both locales have puts the same placeholders in at run time, and every key
 * the base locale has is referred to by a source file, so no message is left
 * behind to rot untranslated and uncalled.
 */

/** The locales that have to have every key the base locale has. */
export const COMPLETE_LOCALES = ['ko'];

export interface KeyDifference {
  /** In the base locale, not in the other. */
  missing: string[];
  /** In the other, not in the base locale. */
  extra: string[];
}

export function compareKeys(base: Iterable<string>, other: Iterable<string>): KeyDifference {
  const baseKeys = new Set(base);
  const otherKeys = new Set(other);
  return {
    missing: [...baseKeys].filter((key) => !otherKeys.has(key)),
    extra: [...otherKeys].filter((key) => !baseKeys.has(key)),
  };
}

/**
 * The messages of a parsed message file by key. A string or an array is a
 * message; an object nests messages, whose keys are joined with a dot, as
 * the message format plugin does. `$schema` is not a message.
 */
export function messagesByKey(file: unknown, prefix = ''): Map<string, unknown> {
  const messages = new Map<string, unknown>();
  if (typeof file !== 'object' || file === null || Array.isArray(file)) return messages;
  for (const [key, value] of Object.entries(file)) {
    if (prefix === '' && key === '$schema') continue;
    const name = prefix + key;
    const nests = typeof value === 'object' && value !== null && !Array.isArray(value);
    if (nests) {
      for (const [nested, message] of messagesByKey(value, `${name}.`))
        messages.set(nested, message);
    } else {
      messages.set(name, value);
    }
  }
  return messages;
}

/** The message keys of a parsed message file, in its order. */
export function messageKeys(file: unknown): string[] {
  return [...messagesByKey(file).keys()];
}

/** The texts of a message: the message itself, or every text among its variants. */
export function messageTexts(message: unknown): string[] {
  if (typeof message === 'string') return [message];
  if (typeof message === 'object' && message !== null) {
    return Object.values(message).flatMap(messageTexts);
  }
  return [];
}

export interface Placeholders {
  /** The names of the values put in at run time: `{name}`, `{count: number}`. */
  values: Set<string>;
  /** The names of the tags: `{#b}…{/b}`, `{#br/}`. */
  tags: Set<string>;
  /** Every placeholder as written, `{...}`: what two locales have to share. */
  tokens: Set<string>;
  /** What paraglide cannot read: an escaped, unclosed or stray brace, or a tag that closes nothing. */
  problems: string[];
}

/**
 * The placeholders of a text in the inlang message format, and what is not
 * one. A brace is a placeholder unless it is not closed, closes nothing, or
 * is escaped: escaping a placeholder is refused because the text then shows
 * `{name}` as letters and no value is put in, which is almost never wanted.
 */
export function placeholdersOf(text: string): Placeholders {
  const values = new Set<string>();
  const tags = new Set<string>();
  const tokens = new Set<string>();
  const problems: string[] = [];
  const open: string[] = [];
  for (let index = 0; index < text.length; index += 1) {
    const character = text[index];
    if (character === '\\') {
      const escaped = text[index + 1];
      if (escaped === '{' || escaped === '}') {
        problems.push(
          `an escaped brace "\\${escaped}" at ${index}; write it without the backslash`,
        );
      }
      index += 1;
    } else if (character === '}') {
      problems.push(`a "}" that closes nothing at ${index}`);
    } else if (character === '{') {
      const end = text.indexOf('}', index);
      const next = text.indexOf('{', index + 1);
      if (end === -1 || (next !== -1 && next < end)) {
        problems.push(`a "{" that is not closed at ${index}`);
        continue;
      }
      const inside = text.slice(index + 1, end).trim();
      tokens.add(`{${inside}}`);
      index = end;
      if (inside.startsWith('#')) {
        const standalone = inside.endsWith('/');
        const name = inside.slice(1, standalone ? -1 : undefined).trim();
        tags.add(name);
        if (!standalone) open.push(name);
      } else if (inside.startsWith('/')) {
        const name = inside.slice(1).trim();
        if (open.pop() !== name) problems.push(`{/${name}} closes no {#${name}}`);
      } else {
        values.add(inside.split(/[\s:]/)[0] ?? inside);
      }
    }
  }
  for (const name of open) problems.push(`{#${name}} is not closed`);
  return { values, tags, tokens, problems };
}

/** The placeholders of every text of a message, together. */
export function messagePlaceholders(message: unknown): Placeholders {
  const all: Placeholders = { values: new Set(), tags: new Set(), tokens: new Set(), problems: [] };
  for (const text of messageTexts(message)) {
    const one = placeholdersOf(text);
    for (const value of one.values) all.values.add(value);
    for (const tag of one.tags) all.tags.add(tag);
    for (const token of one.tokens) all.tokens.add(token);
    all.problems.push(...one.problems);
  }
  return all;
}

/**
 * One line per problem a text has, and per locale and key whose placeholders
 * differ from the base locale's. Keys only one locale has are a key-set
 * difference, not this one: here both have the key, and the values put in at
 * run time have to match so that neither text leaves a value out or asks for
 * one the other does not.
 */
export function placeholderErrors(
  locales: ReadonlyMap<string, ReadonlyMap<string, unknown>>,
  baseLocale: string,
): string[] {
  const errors: string[] = [];
  const base = locales.get(baseLocale) ?? new Map<string, unknown>();
  for (const [locale, messages] of locales) {
    for (const [key, message] of messages) {
      const own = messagePlaceholders(message);
      for (const problem of own.problems) errors.push(`${locale} ${key}: ${problem}`);
      if (locale === baseLocale || !base.has(key)) continue;
      const expected = messagePlaceholders(base.get(key));
      const missing = [...expected.tokens].filter((token) => !own.tokens.has(token));
      const extra = [...own.tokens].filter((token) => !expected.tokens.has(token));
      if (missing.length > 0) {
        errors.push(`${locale} ${key}: missing ${missing.join(', ')} of the base locale`);
      }
      if (extra.length > 0) {
        errors.push(`${locale} ${key}: extra ${extra.join(', ')} the base locale lacks`);
      }
    }
  }
  return errors;
}

interface Scan {
  readonly source: string;
  /** The message names found so far. */
  readonly names: Set<string>;
  /** The code of the source: comments, and the text of strings, regular expressions, templates and markup, left out. */
  readonly code: string[];
  /** The end of `code`, white space as one space, to know what a quote or a `/` after it is. */
  tail: string;
}

/** As much of the code as says what comes after it: the longest word of `BEFORE_VALUE`, and what is before it. */
const TAIL_LENGTH = 16;

/** The messages, `m`, and no property (`x.m`) or longer name that ends so; `...m` is them. */
const MESSAGES = String.raw`(?<![\w$#]|(?<!\.\.)\.)m\s*`;
const NAME_AFTER = new RegExp(String.raw`${MESSAGES}\??\.\s*([A-Za-z_$][\w$]*)`, 'g');
const ID_OPENS = new RegExp(String.raw`${MESSAGES}(?:\?\.\s*)?\[\s*$`);

/**
 * The end of a value, the `!` of `value!` among it: a `/` after it divides, and after anything
 * else opens a regular expression. The `)` of `if (a) /b/.test(c)` is taken for a value's: no
 * source starts a statement so, and one that did could only have a message called unused.
 */
const VALUE = /(?:[\p{L}\p{N}_$)\]"]!*|\+\+|--) ?$/u;
/** The words that are no value, but come before one. */
const BEFORE_VALUE =
  /(?<![\w$.])(?:await|case|delete|do|else|if|in|instanceof|new|of|return|throw|typeof|void|yield) ?$/;
/** A regular expression, in one line; a `/` in its brackets does not end it. */
const PATTERN = /\/(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\[\n])+\//y;

/** Write to the code, keeping its tail. */
function emit(scan: Scan, text: string): void {
  scan.code.push(text);
  for (const character of text) {
    if (!/\s/.test(character)) scan.tail = (scan.tail + character).slice(-TAIL_LENGTH);
    else if (!scan.tail.endsWith(' ')) scan.tail += ' ';
  }
}

/** Stand a value without words in the code, for one whose words are no code. */
const emitValue = (scan: Scan): void => {
  emit(scan, '""');
};

/** Where `closing` ends, looked for from `from`; the end of the source without one. */
function past(source: string, closing: string, from: number): number {
  const at = source.indexOf(closing, from);
  return at === -1 ? source.length : at + closing.length;
}

/** Skip the comment that opens at `start` (`//` or `/*`). */
function scanComment(scan: Scan, start: number): number {
  emit(scan, ' ');
  const isLine = scan.source[start + 1] === '/';
  return past(scan.source, isLine ? '\n' : '*/', start + 2);
}

const opensComment = (source: string, at: number): boolean =>
  source[at] === '/' && (source[at + 1] === '/' || source[at + 1] === '*');

/**
 * Skip a quoted string. A string right after `m[` is the id of a message, so
 * it is kept as a reference; every other string is left out, since a message
 * named inside one is not a call of it.
 */
function scanString(scan: Scan, start: number, quote: string): number {
  const { source } = scan;
  let index = start + 1;
  while (index < source.length && source[index] !== quote && source[index] !== '\n') {
    index += source[index] === '\\' ? 2 : 1;
  }
  if (ID_OPENS.test(scan.tail)) {
    const key = source.slice(start + 1, index);
    if (key !== '') scan.names.add(key.replace(/\\(.)/g, '$1'));
  }
  emitValue(scan);
  return source[index] === quote ? index + 1 : index;
}

/** Skip a regular expression, whose quotes and backticks open nothing; or pass a `/` that divides. */
function scanSlash(scan: Scan, start: number): number {
  PATTERN.lastIndex = start;
  const opens = !VALUE.test(scan.tail) || BEFORE_VALUE.test(scan.tail);
  if (opens && PATTERN.test(scan.source)) {
    emitValue(scan);
    return PATTERN.lastIndex;
  }
  emit(scan, '/');
  return start + 1;
}

/** Skip a template literal, keeping the expressions its `${...}` parts hold. */
function scanTemplate(scan: Scan, start: number): number {
  const { source } = scan;
  let index = start + 1;
  while (index < source.length && source[index] !== '`') {
    if (source.startsWith('${', index)) {
      emit(scan, '{');
      index = scanCode(scan, index + 2);
    } else index += source[index] === '\\' ? 2 : 1;
  }
  emitValue(scan);
  return index + 1;
}

/**
 * Scan code from `start` to `end`, or past the brace that closes it where it is
 * the expression of a template or of markup: what is in it is source and can
 * call a message, unlike the text around it.
 */
function scanCode(scan: Scan, start: number, end = scan.source.length): number {
  let index = start;
  let depth = 1;
  while (index < end) {
    const character = scan.source.charAt(index);
    if (opensComment(scan.source, index)) index = scanComment(scan, index);
    else if (character === '/') index = scanSlash(scan, index);
    else if (character === '"' || character === "'") index = scanString(scan, index, character);
    else if (character === '`') index = scanTemplate(scan, index);
    else {
      emit(scan, character);
      index += 1;
      if (character === '{') depth += 1;
      else if (character === '}') depth -= 1;
      if (depth === 0) return index;
    }
  }
  return index;
}

/** Scan what stands in braces in markup: an expression, or a block's (`{#if …}`, `{/if}`, `{@html …}`). */
function scanBraces(scan: Scan, start: number): number {
  const { source } = scan;
  emit(scan, '{');
  const inside = start + 1;
  const isBlock = /[#:@/]/.test(source.charAt(inside)) && !opensComment(source, inside);
  return scanCode(scan, isBlock ? inside + 1 : inside);
}

/**
 * Skip a quoted markup attribute, keeping the `{...}` expressions inside it:
 * Svelte writes `aria-label="{name} — {m.key()}"`, where the call is source
 * even though it sits in an attribute.
 */
function scanAttribute(scan: Scan, start: number, quote: string): number {
  let index = start + 1;
  while (index < scan.source.length && scan.source[index] !== quote) {
    index = scan.source[index] === '{' ? scanBraces(scan, index) : index + 1;
  }
  return index + 1;
}

/** Scan a tag from its `<` past its `>`. */
function scanTag(scan: Scan, start: number): number {
  const { source } = scan;
  let index = start + 1;
  while (index < source.length && source[index] !== '>') {
    const character = source.charAt(index);
    // The `//` of an address without quotes is no comment.
    const parted = /\s/.test(source.charAt(index - 1));
    if (character === '{') index = scanBraces(scan, index);
    else if (character === '"' || character === "'") index = scanAttribute(scan, index, character);
    else if (parted && opensComment(source, index)) index = scanComment(scan, index);
    else index += 1;
  }
  return index + 1;
}

/** Scan Svelte markup: its scripts and what stands in braces are code, and its text is not. */
function scanMarkup(scan: Scan): void {
  const { source } = scan;
  let index = 0;
  while (index < source.length) {
    if (source.startsWith('<!--', index)) index = past(source, '-->', index + 4);
    else if (source[index] === '{') index = scanBraces(scan, index);
    else if (/^<[A-Za-z/]/.test(source.slice(index, index + 2))) {
      const raw = /^<(script|style)\b/.exec(source.slice(index, index + 8))?.[1];
      index = scanTag(scan, index);
      if (raw === undefined) continue;
      const closing = source.indexOf(`</${raw}`, index);
      const end = closing === -1 ? source.length : closing;
      while (raw === 'script' && index < end) index = scanCode(scan, index, end);
      index = end;
    } else index += 1;
  }
}

/**
 * The names a source text refers to messages by: `m.name`, `m['name']`, or
 * `m["name"]`. Comments (JavaScript, and the HTML comments of Svelte markup),
 * the text of markup, and the inside of strings, regular expressions and
 * template literals are left out first, so `// m.gone()` or `"m.gone()"` does
 * not keep a message alive, and a quote or a backtick in any of them opens
 * nothing that would hide the calls after it. The expressions of a template's
 * `${...}` are source and are read. A source that starts with a tag, a comment
 * of HTML or a brace is markup, as every component is.
 *
 * Paraglide exports every message under its id only: a legacy id with a dot is
 * reached as `m['ContentBlock.Delete']`, and no shorter generated name exists.
 */
export function messageReferences(source: string): string[] {
  const scan: Scan = { source, names: new Set(), code: [], tail: '' };
  if (/^\s*[<{]/.test(source)) scanMarkup(scan);
  else for (let index = 0; index < source.length;) index = scanCode(scan, index);
  for (const [, name] of scan.code.join('').matchAll(NAME_AFTER)) {
    if (name) scan.names.add(name);
  }
  return [...scan.names];
}

/** The base keys no source text refers to. These are messages nothing can show. */
export function unusedKeys(keys: Iterable<string>, referenced: Iterable<string>): string[] {
  const references = new Set(referenced);
  return [...keys].filter((key) => !references.has(key));
}

/** One line per reason the key sets are not acceptable; none when they are. */
export function keyErrors(
  differences: ReadonlyMap<string, KeyDifference>,
  completeLocales: readonly string[],
): string[] {
  const errors: string[] = [];
  for (const [locale, { missing, extra }] of differences) {
    if (extra.length > 0) {
      errors.push(`${locale}: ${extra.length} key(s) the base locale does not have`);
    }
    if (completeLocales.includes(locale) && missing.length > 0) {
      errors.push(`${locale}: ${missing.length} key(s) missing; this locale has to be complete`);
    }
  }
  for (const locale of completeLocales) {
    if (!differences.has(locale)) errors.push(`${locale}: has to be complete but is not a locale`);
  }
  return errors;
}
