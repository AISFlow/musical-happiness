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

/** A placeholder of a text: `{name}`, `{count: number}`, `{#b}`, `{/b}`. */
const PLACEHOLDER = /\{[^}]+\}/g;

/** The placeholders of a text, once each, in the order they appear. */
export function placeholdersOf(text: string): string[] {
  return [...new Set(text.match(PLACEHOLDER) ?? [])];
}

/** The placeholders of every text of a message, once each. */
export function messagePlaceholders(message: unknown): string[] {
  return [...new Set(messageTexts(message).flatMap(placeholdersOf))];
}

/**
 * One line per locale and key whose placeholders differ from the base
 * locale's. Keys only one locale has are a key-set difference, not this one:
 * here both have the key, and the values put in at run time have to match so
 * that neither text leaves a value out or asks for one the other does not.
 */
export function placeholderErrors(
  base: ReadonlyMap<string, unknown>,
  locales: ReadonlyMap<string, ReadonlyMap<string, unknown>>,
): string[] {
  const errors: string[] = [];
  for (const [locale, messages] of locales) {
    for (const [key, message] of messages) {
      if (!base.has(key)) continue;
      const expected = messagePlaceholders(base.get(key));
      const found = messagePlaceholders(message);
      const missing = expected.filter((placeholder) => !found.includes(placeholder));
      const extra = found.filter((placeholder) => !expected.includes(placeholder));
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

/**
 * The names a source text refers to messages by: `m.name`, `m['name']`,
 * `m["name"]`. Paraglide exports every message under its id, quoted when the
 * id is no identifier (a legacy id with a dot), so both forms name the same
 * message from the source.
 */
export function messageReferences(source: string): string[] {
  const names = new Set<string>();
  for (const match of source.matchAll(/\bm\.([A-Za-z_$][\w$]*)/g)) names.add(match[1] ?? '');
  for (const match of source.matchAll(/\bm\[\s*(['"])([^'"\n]+)\1\s*\]/g)) {
    names.add(match[2] ?? '');
  }
  names.delete('');
  return [...names];
}

/** The words a generated name cannot be: JavaScript keywords, and `then`. */
const RESERVED_NAMES = new Set([
  'break',
  'case',
  'catch',
  'class',
  'const',
  'continue',
  'debugger',
  'default',
  'delete',
  'do',
  'else',
  'export',
  'extends',
  'false',
  'finally',
  'for',
  'function',
  'if',
  'import',
  'in',
  'instanceof',
  'new',
  'null',
  'return',
  'super',
  'switch',
  'this',
  'throw',
  'true',
  'try',
  'typeof',
  'var',
  'void',
  'while',
  'with',
  'let',
  'static',
  'yield',
  'await',
  'enum',
  'implements',
  'interface',
  'package',
  'private',
  'protected',
  'public',
  'then',
]);

/**
 * The name paraglide gives a message: a safe identifier, which is the id
 * itself when it already is one, and otherwise its lowercase form with every
 * character other than a letter, a digit or `_` replaced, followed by the
 * number of capital letters of the id. Mirrors `toSafeModuleId` of
 * `@inlang/paraglide-js`, which names the compiled function.
 */
export function messageFunctionName(key: string): string {
  if (/^[a-z_][a-z0-9_]*$/.test(key) && !RESERVED_NAMES.has(key)) return key;
  const name = key.toLowerCase().replace(/[^a-z0-9_]/g, '_');
  if (/^[0-9]/.test(name) || RESERVED_NAMES.has(name)) return `_${name}`;
  let capitals = 0;
  for (const character of key) if (/[A-Z]/.test(character)) capitals += 1;
  return capitals > 0 ? `${name}${capitals}` : name;
}

/**
 * The escaped name paraglide gives a message whose generated name another
 * message already has: `$` and the id with every character other than a
 * lowercase letter, a digit or `_` written as its UTF-16 code in hex between
 * two `$`.
 */
function escapedFunctionName(key: string): string {
  return `$${key.replace(/[^a-z0-9_]/g, (character) => `$${character.charCodeAt(0).toString(16)}$`)}`;
}

/**
 * The generated name of every key. Keys keep the name `messageFunctionName`
 * gives them unless another key has the same one (`calendar.today` and
 * `calendar_today`); then each of those is escaped, and `_index` is escaped
 * too since paraglide keeps it for the module that lists every message.
 */
export function messageFunctionNames(keys: Iterable<string>): Map<string, string> {
  const keyList = [...keys];
  const names = new Map(keyList.map((key) => [key, messageFunctionName(key)]));
  const counts = new Map<string, number>();
  for (const name of names.values()) counts.set(name, (counts.get(name) ?? 0) + 1);
  for (const [key, name] of names) {
    const shared = key !== name && counts.get(name) !== 1;
    if (shared || name === '_index') names.set(key, escapedFunctionName(key));
  }
  return names;
}

/**
 * The base keys no source text refers to, either by the key itself or by the
 * name paraglide generates for it. These are messages nothing can show.
 */
export function unusedKeys(keys: Iterable<string>, referenced: Iterable<string>): string[] {
  const keyList = [...keys];
  const names = messageFunctionNames(keyList);
  const references = new Set(referenced);
  return keyList.filter((key) => !references.has(key) && !references.has(names.get(key) ?? key));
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
