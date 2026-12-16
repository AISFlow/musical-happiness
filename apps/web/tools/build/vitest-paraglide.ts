/**
 * Vitest-only loader for Paraglide's generated `messages/_index.js` barrel.
 *
 * Production builds keep the 6,000+ individual message files so Rolldown can
 * tree-shake and split strings by route (`i18n-boot`, `i18n-auth`, `i18n-open-*`,
 * `i18n-lazy-*`, `i18n`). Under Vitest, loading `messages.js` through Vite's
 * module runner otherwise resolves, transforms, and evaluates 6,000+ separate
 * modules on every isolated test file.
 *
 * This plugin collapses `messages/_index.js` into a single ESM module in memory
 * for Vitest only (`process.env.VITEST && command !== 'build'`), preserving every
 * message function and export alias verbatim and keeping colliding or non-standard
 * leaves as `export * from` so ESM star-export namespace resolution stays identical.
 */
import { createHash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';

import type { Plugin } from 'vitest/config';

const REEXPORT = /^export\s+\*\s+from\s+['"]\.\/([^'"]+\.js)['"]\s*;?$/;
const RUNTIME_IMPORT = /^import\s*\{([^}]+)\}\s*from\s*['"]\.\.\/runtime\.js['"]\s*;?$/;
const IDENT = /^[A-Za-z_$][A-Za-z0-9_$]*$/;
const TOP_LEVEL_DECL =
  /^(export\s+)?(?:async\s+)?(?:const|let|var|function|class)\s+([A-Za-z_$][A-Za-z0-9_$]*)/;
const NAMED_EXPORT_LIST = /^export\s*\{([^}]+)\}\s*;?$/;
const EXPORT_SPECIFIER =
  /^([A-Za-z_$][A-Za-z0-9_$]*)(?:\s+as\s+(?:([A-Za-z_$][A-Za-z0-9_$]*)|"([^"\\]+)"|'([^'\\]+)'))?$/;
const DECL_JSDOC_CAST =
  /^((?:export\s+)?const\s+[A-Za-z_$][A-Za-z0-9_$]*\s*=\s*)\/\*\* @type \{[\s\S]*?\} \*\/\s*(\()/;
const RETURN_JSDOC_CAST =
  /^(\s*(?:if\s*\([^)]+\)\s*)?return\s+)\/\*\* @type \{LocalizedString\} \*\/\s*(\()/;

interface ParsedMessageFile {
  readonly imports: readonly string[];
  readonly decls: readonly string[];
  readonly exports: readonly string[];
  readonly body: string;
}

interface FallbackExportScan {
  readonly exports: readonly string[];
  readonly opaque: boolean;
}

interface ReexportEntry {
  readonly kind: 'reexport';
  readonly rawLine: string;
  readonly fileName: string;
  readonly filePath: string;
  readonly source: string | undefined;
}

interface RawEntry {
  readonly kind: 'raw';
  readonly rawLine: string;
}

type IndexEntry = ReexportEntry | RawEntry;

interface ParaglideSnapshot {
  readonly indexSource: string;
  readonly digest: string | false;
  readonly entries: readonly IndexEntry[];
}

interface BundledParaglide {
  readonly code: string;
  readonly inlinedFiles: readonly string[];
}

/**
 * Strips Paraglide's leading `@type` JSDoc casts on generated declaration and
 * return lines. Both patterns anchor before the opening parenthesis so message
 * string literals are never touched.
 */
function stripGeneratedTypeCast(line: string): string {
  if (DECL_JSDOC_CAST.test(line)) return line.replace(DECL_JSDOC_CAST, '$1$2');
  if (RETURN_JSDOC_CAST.test(line)) return line.replace(RETURN_JSDOC_CAST, '$1$2');
  return line;
}

/** Parses `export { a, b as c, d as "D.e" }` specifiers; returns `undefined` on unsupported forms. */
function parseExportSpecifiers(raw: string, allowDefault: boolean): string[] | undefined {
  const names: string[] = [];
  for (const part of raw.split(',')) {
    const trimmed = part.trim();
    if (!trimmed) continue;
    const match = EXPORT_SPECIFIER.exec(trimmed);
    if (!match?.[1]) return undefined;
    const exported = match[2] ?? match[3] ?? match[4] ?? match[1];
    if (exported === 'default') {
      if (!allowDefault) return undefined;
      continue;
    }
    names.push(exported);
  }
  return names;
}

const OPAQUE_FALLBACK: FallbackExportScan = { exports: [], opaque: true };
const EXPORT_KEYWORD = /\bexport\b/g;

interface TopLevelView {
  /** Top-level JS source with comments, strings, templates, and nested groups collapsed. */
  readonly text: string;
  /** Raw inner text of each top-level `{ ... }` block, referenced as `{0}`, `{1}`, ... */
  readonly braceBodies: readonly string[];
}

/**
 * Collapses comments, strings, template literals, and nested `(...)`/`[...]`/`{...}`
 * groups so only depth-0 tokens remain. Returns `undefined` on unterminated
 * literals/comments, unbalanced brackets, or bare `/` (regex ambiguity).
 */
function collapseToTopLevel(source: string): TopLevelView | undefined {
  const out: string[] = [];
  const braceBodies: string[] = [];
  const stack: string[] = [];
  const len = source.length;
  let i = 0;
  let topBraceStart = -1;

  const scanTemplate = (): boolean => {
    while (i < len) {
      const ch = source.charAt(i);
      if (ch === '\\') {
        i += 2;
        continue;
      }
      if (ch === '`') {
        i += 1;
        return true;
      }
      if (ch === '$' && source.charAt(i + 1) === '{') {
        i += 2;
        stack.push('t');
        return true;
      }
      i += 1;
    }
    return false;
  };

  while (i < len) {
    const ch = source.charAt(i);
    if (ch === '/' && source.charAt(i + 1) === '/') {
      i += 2;
      while (i < len && source.charAt(i) !== '\n' && source.charAt(i) !== '\r') i += 1;
      if (stack.length === 0) out.push(' ');
      continue;
    }
    if (ch === '/' && source.charAt(i + 1) === '*') {
      const end = source.indexOf('*/', i + 2);
      if (end === -1) return undefined;
      if (stack.length === 0) out.push(/[\r\n]/.test(source.slice(i + 2, end)) ? '\n' : ' ');
      i = end + 2;
      continue;
    }
    if (ch === "'" || ch === '"') {
      i += 1;
      while (i < len && source.charAt(i) !== ch) {
        const c = source.charAt(i);
        if (c === '\n' || c === '\r') return undefined;
        i += c === '\\' ? 2 : 1;
      }
      if (i >= len) return undefined;
      i += 1;
      if (stack.length === 0) out.push('""');
      continue;
    }
    if (ch === '`') {
      const atTop = stack.length === 0;
      i += 1;
      if (!scanTemplate()) return undefined;
      if (atTop) out.push('""');
      continue;
    }
    if (ch === '/') return undefined;
    if (ch === '(' || ch === '[' || ch === '{') {
      if (stack.length === 0) {
        if (ch === '{') {
          topBraceStart = i + 1;
          out.push(`{${braceBodies.length}}`);
        } else {
          out.push(ch);
        }
      }
      stack.push(ch === '(' ? ')' : ch === '[' ? ']' : '}');
      i += 1;
      continue;
    }
    if (ch === ')' || ch === ']' || ch === '}') {
      const expected = stack.pop();
      if (ch === '}' && expected === 't') {
        i += 1;
        if (!scanTemplate()) return undefined;
        continue;
      }
      if (expected !== ch) return undefined;
      if (stack.length === 0) {
        if (ch === '}') {
          if (topBraceStart === -1) return undefined;
          braceBodies.push(source.slice(topBraceStart, i));
          topBraceStart = -1;
        } else {
          out.push(ch);
        }
      }
      i += 1;
      continue;
    }
    if (stack.length === 0) out.push(ch);
    i += 1;
  }

  if (stack.length !== 0) return undefined;
  return { text: out.join(''), braceBodies };
}

/**
 * Extracts a generated Paraglide message file's runtime imports, declarations,
 * exported names, and body. Returns `undefined` when the file uses another import
 * or non-standard export/declaration shape so its `export * from` stays intact.
 */
function parseMessageFile(source: string): ParsedMessageFile | undefined {
  const imports: string[] = [];
  const decls: string[] = [];
  const exports: string[] = [];
  const kept: string[] = [];
  let inLeadBlock = false;
  let startedCode = false;
  let exportStmts = 0;

  for (const line of source.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!startedCode) {
      if (inLeadBlock) {
        if (trimmed.includes('*/')) inLeadBlock = false;
        continue;
      }
      if (!trimmed || trimmed.startsWith('//')) continue;
      if (trimmed.startsWith('/*')) {
        if (!trimmed.includes('*/')) inLeadBlock = true;
        continue;
      }
      if (trimmed.startsWith('import ')) {
        const match = RUNTIME_IMPORT.exec(trimmed);
        if (!match?.[1]) return undefined;
        for (const specifier of match[1].split(',')) {
          const clean = specifier.trim();
          if (!clean) continue;
          if (!IDENT.test(clean)) return undefined;
          imports.push(clean);
        }
        continue;
      }
      startedCode = true;
    }
    if (/^\s*import\b/.test(line)) return undefined;
    const decl = TOP_LEVEL_DECL.exec(line);
    if (decl?.[2]) {
      decls.push(decl[2]);
      if (decl[1]) {
        exports.push(decl[2]);
        exportStmts += 1;
      }
    } else if (/^\s*export\b/.test(line)) {
      const named = NAMED_EXPORT_LIST.exec(line);
      const specifiers = named?.[1] ? parseExportSpecifiers(named[1], false) : undefined;
      if (!specifiers || specifiers.length === 0) return undefined;
      exports.push(...specifiers);
      exportStmts += 1;
    }
    kept.push(stripGeneratedTypeCast(line));
  }

  if (decls.length === 0 || exports.length === 0) return undefined;
  const body = kept.join('\n');
  const view = collapseToTopLevel(body);
  // Reject multi-binding declarations (top-level `,`) or extra statements sharing a line.
  if (!view || view.text.includes(',')) return undefined;
  const topDecls = view.text.match(/\b(?:const|let|var|function|class)\b/g);
  const topExports = view.text.match(/\bexport\b/g);
  if ((topDecls?.length ?? 0) !== decls.length || (topExports?.length ?? 0) !== exportStmts) {
    return undefined;
  }
  return { imports, decls, exports, body };
}

/**
 * Extracts direct exported names from a non-inlined leaf when every export is a
 * simple single-binding declaration or local `export { ... }` list. Marks the
 * leaf opaque on re-exports, destructuring, multi-binding declarations, or any
 * syntax whose exported bindings could be ambiguous so ESM star-export
 * resolution never diverges.
 */
function scanFallbackExports(source: string): FallbackExportScan {
  const view = collapseToTopLevel(source);
  if (!view) return OPAQUE_FALLBACK;
  const { text, braceBodies } = view;
  const exports: string[] = [];

  EXPORT_KEYWORD.lastIndex = 0;
  for (let match = EXPORT_KEYWORD.exec(text); match !== null; match = EXPORT_KEYWORD.exec(text)) {
    const before = text.slice(0, match.index).trimEnd();
    if (before.endsWith('.')) continue;

    const rest = text.slice(match.index + match[0].length);
    if (/^\s*\*/.test(rest)) return OPAQUE_FALLBACK;
    if (/^\s+default\b/.test(rest)) continue;

    const listMatch = /^\s*\{(\d+)\}/.exec(rest);
    if (listMatch?.[1]) {
      if (/^\s*from\b/.test(rest.slice(listMatch[0].length))) return OPAQUE_FALLBACK;
      const body = braceBodies[Number(listMatch[1])];
      const specifiers = body !== undefined ? parseExportSpecifiers(body, true) : undefined;
      if (!specifiers) return OPAQUE_FALLBACK;
      exports.push(...specifiers);
      continue;
    }

    const fnOrClass =
      /^\s+(?:async[ \t]+function|function|class)\s+([A-Za-z_$][A-Za-z0-9_$]*)\b/.exec(rest);
    if (fnOrClass?.[1]) {
      exports.push(fnOrClass[1]);
      continue;
    }

    const varDecl = /^\s+(const|let|var)\s+([A-Za-z_$][A-Za-z0-9_$]*)\b/.exec(rest);
    if (!varDecl?.[1] || !varDecl[2]) return OPAQUE_FALLBACK;

    const afterIdent = rest.slice(varDecl[0].length);
    const stmtEnd = afterIdent.search(/;|[\r\n][ \t]*export\b/);
    const tail = stmtEnd === -1 ? afterIdent : afterIdent.slice(0, stmtEnd);
    if (tail.includes(',')) return OPAQUE_FALLBACK;
    if (varDecl[1] === 'const') {
      if (!/^\s*=\s*\S/.test(tail)) return OPAQUE_FALLBACK;
    } else if (!/^\s*(?:=\s*\S[\s\S]*)?$/.test(tail)) {
      return OPAQUE_FALLBACK;
    }
    exports.push(varDecl[2]);
  }

  return { exports, opaque: false };
}

function incrementCount(counts: Map<string, number>, key: string): void {
  counts.set(key, (counts.get(key) ?? 0) + 1);
}

/**
 * Reads `_index.js` and every leaf `.js` file referenced by `export * from`
 * under `messagesDirectory`, computing a single SHA-256 digest over all bytes read.
 */
function readParaglideSnapshot(messagesDirectory: string): ParaglideSnapshot | undefined {
  const indexPath = path.join(messagesDirectory, '_index.js');
  if (!existsSync(indexPath)) return undefined;
  const indexSource = readFileSync(indexPath, 'utf8');
  const hash = createHash('sha256');
  hash.update('_index.js\0');
  hash.update(indexSource);

  let missingLeaf = false;
  const entries: IndexEntry[] = [];
  for (const rawLine of indexSource.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (
      !trimmed ||
      trimmed.startsWith('/*') ||
      trimmed.startsWith('*') ||
      trimmed.startsWith('//')
    ) {
      continue;
    }
    const match = REEXPORT.exec(trimmed);
    const fileName = match?.[1];
    if (!fileName) {
      entries.push({ kind: 'raw', rawLine });
      continue;
    }
    const filePath = path.join(messagesDirectory, fileName);
    if (!existsSync(filePath)) {
      missingLeaf = true;
      entries.push({ kind: 'reexport', rawLine, fileName, filePath, source: undefined });
      continue;
    }
    const source = readFileSync(filePath, 'utf8');
    hash.update('\0');
    hash.update(fileName);
    hash.update('\0');
    hash.update(source);
    entries.push({ kind: 'reexport', rawLine, fileName, filePath, source });
  }

  return {
    indexSource,
    digest: missingLeaf ? false : hash.digest('hex'),
    entries,
  };
}

/**
 * Two-pass bundler over a read snapshot: scans every leaf's exported names and
 * top-level declarations first so any colliding leaves ALL remain `export * from`,
 * preserving ESM star-export ambiguity semantics verbatim.
 */
function bundleFromSnapshot(snapshot: ParaglideSnapshot): BundledParaglide {
  const fileCounts = new Map<string, number>();
  const exportCounts = new Map<string, number>();
  const declCounts = new Map<string, number>();
  const runtimeNames = new Set<string>();
  const analyzed: { readonly entry: IndexEntry; readonly parsed?: ParsedMessageFile }[] = [];
  let opaqueFallback = false;

  for (const entry of snapshot.entries) {
    if (entry.kind === 'raw') {
      const scan = scanFallbackExports(entry.rawLine);
      if (scan.opaque) opaqueFallback = true;
      for (const name of scan.exports) incrementCount(exportCounts, name);
      const decl = TOP_LEVEL_DECL.exec(entry.rawLine);
      if (decl?.[2]) incrementCount(declCounts, decl[2]);
      analyzed.push({ entry });
      continue;
    }
    incrementCount(fileCounts, entry.fileName);
    if (entry.source === undefined) {
      opaqueFallback = true;
      analyzed.push({ entry });
      continue;
    }
    const parsed = parseMessageFile(entry.source);
    if (parsed) {
      for (const name of parsed.exports) incrementCount(exportCounts, name);
      for (const name of parsed.decls) incrementCount(declCounts, name);
      for (const specifier of parsed.imports) runtimeNames.add(specifier);
      analyzed.push({ entry, parsed });
      continue;
    }
    const scan = scanFallbackExports(entry.source);
    if (scan.opaque) opaqueFallback = true;
    for (const name of scan.exports) incrementCount(exportCounts, name);
    analyzed.push({ entry });
  }

  if (opaqueFallback) return { code: snapshot.indexSource, inlinedFiles: [] };

  const runtimeImports = new Set<string>();
  const bodies: string[] = [];
  const fallbacks: string[] = [];
  const inlinedFiles: string[] = [];

  for (const { entry, parsed } of analyzed) {
    if (entry.kind === 'raw') {
      fallbacks.push(entry.rawLine);
      continue;
    }
    const collides =
      !parsed ||
      (fileCounts.get(entry.fileName) ?? 0) > 1 ||
      parsed.exports.some((name) => (exportCounts.get(name) ?? 0) > 1) ||
      parsed.decls.some((name) => (declCounts.get(name) ?? 0) > 1 || runtimeNames.has(name));
    if (collides) {
      fallbacks.push(entry.rawLine);
      continue;
    }
    for (const specifier of parsed.imports) runtimeImports.add(specifier);
    bodies.push(parsed.body);
    inlinedFiles.push(entry.filePath);
  }

  const parts: string[] = [];
  if (runtimeImports.size > 0) {
    parts.push(`import { ${[...runtimeImports].sort().join(', ')} } from '../runtime.js';`);
  }
  parts.push(...bodies, ...fallbacks);
  return { code: `${parts.join('\n')}\n`, inlinedFiles };
}

/**
 * Builds a single ESM module equivalent to `messages/_index.js` by inlining every
 * non-colliding generated message file that only imports from `../runtime.js`.
 */
export function bundleParaglideIndex(messagesDirectory: string): string {
  const snapshot = readParaglideSnapshot(messagesDirectory);
  if (!snapshot) {
    throw new Error(`Paraglide barrel not found: ${path.join(messagesDirectory, '_index.js')}`);
  }
  return bundleFromSnapshot(snapshot).code;
}

/**
 * SHA-256 of the actual generated `_index.js` and every leaf `.js` file it
 * re-exports under `messagesDirectory`, so both Vitest's `fsModuleCache` and the
 * plugin's in-memory cache invalidate whenever any generated message changes.
 */
export function paraglideMessagesDigest(messagesDirectory: string): string | false {
  return readParaglideSnapshot(messagesDirectory)?.digest ?? false;
}

const isWatchMode = (vitest: { config?: { watch?: boolean } } | undefined): boolean =>
  Boolean(vitest?.config?.watch);

/** Vite plugin that collapses Paraglide's message barrel into one module during Vitest runs. */
export function vitestParaglideMessages(webRoot: string): Plugin {
  const messagesDirectory = path.resolve(webRoot, 'src/lib/i18n/paraglide/messages');
  const indexFile = path.join(messagesDirectory, '_index.js');
  const defaultEnvironmentKey = {};
  const keyedSnapshots = new WeakMap<object, ParaglideSnapshot>();
  const snapshotKey = (environment?: object): object => environment ?? defaultEnvironmentKey;
  let cachedDigest: string | undefined;
  let cachedCode: string | undefined;
  let cachedInlinedFiles: readonly string[] = [];

  return {
    name: 'fvoci:vitest-paraglide-messages',
    enforce: 'pre',
    configureVitest({ vitest, defineCacheKeyGenerator }) {
      defineCacheKeyGenerator(({ environment, id }) => {
        if (id.includes('?') || path.resolve(id) !== indexFile) return undefined;
        const envKey = snapshotKey(environment);
        if (isWatchMode(vitest)) {
          keyedSnapshots.delete(envKey);
          return false;
        }
        const snapshot = readParaglideSnapshot(messagesDirectory);
        if (!snapshot || snapshot.digest === false) {
          keyedSnapshots.delete(envKey);
          return false;
        }
        keyedSnapshots.set(envKey, snapshot);
        return snapshot.digest;
      });
    },
    load(id) {
      if (id.includes('?') || path.resolve(id) !== indexFile) return undefined;
      const envKey = snapshotKey((this as { environment?: object }).environment);
      const captured = keyedSnapshots.get(envKey);
      if (captured) keyedSnapshots.delete(envKey);
      const snapshot = captured ?? readParaglideSnapshot(messagesDirectory);
      if (!snapshot) return undefined;
      const addWatchFile = (this as { addWatchFile?: (file: string) => void }).addWatchFile;
      if (
        snapshot.digest !== false &&
        cachedDigest === snapshot.digest &&
        cachedCode !== undefined
      ) {
        if (typeof addWatchFile === 'function') {
          for (const file of cachedInlinedFiles) addWatchFile.call(this, file);
        }
        return { code: cachedCode, map: null };
      }
      const bundled = bundleFromSnapshot(snapshot);
      if (typeof addWatchFile === 'function') {
        for (const file of bundled.inlinedFiles) addWatchFile.call(this, file);
      }
      if (snapshot.digest !== false) {
        cachedDigest = snapshot.digest;
        cachedCode = bundled.code;
        cachedInlinedFiles = bundled.inlinedFiles;
      } else {
        cachedDigest = undefined;
        cachedCode = undefined;
        cachedInlinedFiles = [];
      }
      return { code: bundled.code, map: null };
    },
  };
}
