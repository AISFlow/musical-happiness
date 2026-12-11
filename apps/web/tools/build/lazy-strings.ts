/**
 * The strings only lazy code names: a lazy feature (`LAZY_FEATURES`: its folder and what it
 * keeps elsewhere, less the modules that open it) or a lazy-split module
 * (`LAZY_SPLIT_MODULES`), read from the sources as the key check reads them.
 *
 * Left to the strings after sign-in, a small set of them joins a neighbour, which can be a
 * chunk the board loads. So each goes in the chunk of its family instead: the lazy code that
 * names it, joined with all lazy code that shares a string with that code
 * (`i18n-lazy-<6 hex of the family>`). The build's gate fails a closure that leaves such code
 * out and holds one of its strings (`chunk-isolation.ts`).
 */
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

import type { Rolldown } from 'vite';

import { messageReferences } from '../i18n/keys.ts';
import { LAZY_FEATURES, LAZY_SPLIT_MODULES, LAZY_STRINGS_STEM } from './chunk-isolation-rules.ts';

/** Where paraglide writes, and its one module for each message, both from the web root. */
const GENERATED = 'src/lib/i18n/paraglide/';
export const MESSAGES = 'src/lib/i18n/paraglide/messages/';

/** The source files whose text names messages. */
const SOURCE_FILE = /\.(?:svelte|ts|js)$/;

/** The keys a message module exports: its own name, or the key it is exported as. */
const EXPORTED = /^export (?:const (\w+)|\{ \w+ as "([^"]+)" \})/gm;

/** The lazy code the strings are read for: features by folder, and lazy-split modules. */
export interface LazyCode {
  readonly features: readonly {
    directory: string;
    opens: readonly string[];
    elsewhere?: readonly string[];
  }[];
  readonly split: readonly string[];
}

const LAZY_CODE: LazyCode = { features: LAZY_FEATURES, split: LAZY_SPLIT_MODULES };

/** A string only lazy code names: its family's chunk, and the lazy code that names it. */
export interface LazyString {
  readonly chunk: string;
  /** A lazy feature's folder, or a lazy-split module, each by path from the web root. */
  readonly units: readonly string[];
}

/** The source files under `src`, by path from the web root, but what paraglide writes. */
function sourceFiles(webRoot: string): string[] {
  return readdirSync(path.join(webRoot, 'src'), { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile() && SOURCE_FILE.test(entry.name))
    .map((entry) =>
      path.relative(webRoot, path.join(entry.parentPath, entry.name)).replaceAll('\\', '/'),
    )
    .filter((file) => !file.startsWith(GENERATED));
}

/** The lazy code a source file is part of; none for the rest, and for a module that opens a feature. */
function lazyUnitOf(file: string, code: LazyCode): string | undefined {
  for (const { directory, opens, elsewhere = [] } of code.features) {
    if (file.startsWith(directory)) {
      return opens.includes(file.slice(directory.length)) ? undefined : directory;
    }
    if (elsewhere.includes(file)) return directory;
  }
  return code.split.includes(file) ? file : undefined;
}

/** The lazy code joined through the strings it shares: each unit with the sorted units of its family. */
function families(named: Iterable<ReadonlySet<string>>): Map<string, string[]> {
  const parent = new Map<string, string>();
  const find = (unit: string): string => {
    let root = unit;
    while (parent.get(root) !== root) root = parent.get(root) ?? root;
    parent.set(unit, root);
    return root;
  };
  for (const units of named) {
    const [first = '', ...rest] = units;
    if (!parent.has(first)) parent.set(first, first);
    for (const unit of rest) {
      if (!parent.has(unit)) parent.set(unit, unit);
      parent.set(find(unit), find(first));
    }
  }
  const members = new Map<string, string[]>();
  for (const unit of parent.keys())
    members.set(find(unit), [...(members.get(find(unit)) ?? []), unit]);
  return new Map([...parent.keys()].map((unit) => [unit, (members.get(find(unit)) ?? []).sort()]));
}

/** Each message module (by path from the web root) that only lazy code names. */
export function lazyStrings(webRoot: string, code = LAZY_CODE): Map<string, LazyString> {
  const unitsOfKey = new Map<string, Set<string | undefined>>();
  for (const file of sourceFiles(webRoot)) {
    const unit = lazyUnitOf(file, code);
    for (const key of messageReferences(readFileSync(path.join(webRoot, file), 'utf8'))) {
      unitsOfKey.set(key, (unitsOfKey.get(key) ?? new Set()).add(unit));
    }
  }
  const named = new Map<string, Set<string>>();
  for (const name of readdirSync(path.join(webRoot, MESSAGES))) {
    if (!name.endsWith('.js') || name === '_index.js') continue;
    const text = readFileSync(path.join(webRoot, MESSAGES, name), 'utf8');
    const units = new Set<string | undefined>();
    for (const [, own, alias] of text.matchAll(EXPORTED)) {
      for (const unit of unitsOfKey.get(own ?? alias ?? '') ?? []) units.add(unit);
    }
    if (units.size > 0 && !units.has(undefined))
      named.set(`${MESSAGES}${name}`, units as Set<string>);
  }
  const familyOf = families(named.values());
  const strings = new Map<string, LazyString>();
  for (const [message, units] of named) {
    const [first = ''] = units;
    const family = (familyOf.get(first) ?? []).join('\n');
    const chunk = `${LAZY_STRINGS_STEM}${createHash('sha256').update(family).digest('hex').slice(0, 6)}`;
    strings.set(message, { chunk, units: [...units].sort() });
  }
  return strings;
}

/** The `name` of a group that puts each string only lazy code names in its family's chunk, and leaves the rest (`null`). */
export function lazyStringChunks(
  webRoot: string,
  code = LAZY_CODE,
): Rolldown.CodeSplittingNameFunction {
  let strings: Map<string, LazyString> | undefined;
  return (moduleId) => {
    strings ??= lazyStrings(webRoot, code);
    const file = path.relative(webRoot, moduleId.split('?')[0] ?? '').replaceAll('\\', '/');
    return strings.get(file)?.chunk ?? null;
  };
}
