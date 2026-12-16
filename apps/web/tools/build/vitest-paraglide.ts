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
      if (decl[1]) exports.push(decl[2]);
    } else if (/^\s*export\b/.test(line)) {
      const named = NAMED_EXPORT_LIST.exec(line);
      const specifiers = named?.[1] ? parseExportSpecifiers(named[1], false) : undefined;
      if (!specifiers || specifiers.length === 0) return undefined;
      exports.push(...specifiers);
    }
    kept.push(stripGeneratedTypeCast(line));
  }

  if (decls.length === 0 || exports.length === 0) return undefined;
  return { imports, decls, exports, body: kept.join('\n') };
}

/** Extracts direct exported names from a non-inlined leaf or marks it opaque if it re-exports. */
function scanFallbackExports(source: string): FallbackExportScan {
  const exports: string[] = [];
  for (const line of source.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!/^export\b/.test(trimmed)) continue;
    if (/^export\s+default\b/.test(trimmed)) continue;
    if (/^export\s+\*/.test(trimmed) || /^export\s*\{[^}]*\}\s*from\b/.test(trimmed)) {
      return { exports: [], opaque: true };
    }
    const decl =
      /^export\s+(?:async\s+)?(?:const|let|var|function|class)\s+([A-Za-z_$][A-Za-z0-9_$]*)/.exec(
        trimmed,
      );
    if (decl?.[1]) {
      exports.push(decl[1]);
      continue;
    }
    const named = NAMED_EXPORT_LIST.exec(trimmed);
    const specifiers = named?.[1] ? parseExportSpecifiers(named[1], true) : undefined;
    if (!specifiers) return { exports: [], opaque: true };
    exports.push(...specifiers);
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

/** Vite plugin that collapses Paraglide's message barrel into one module during Vitest runs. */
export function vitestParaglideMessages(webRoot: string): Plugin {
  const messagesDirectory = path.resolve(webRoot, 'src/lib/i18n/paraglide/messages');
  const indexFile = path.join(messagesDirectory, '_index.js');
  let cachedDigest: string | undefined;
  let cachedCode: string | undefined;
  let cachedInlinedFiles: readonly string[] = [];

  return {
    name: 'fvoci:vitest-paraglide-messages',
    enforce: 'pre',
    configureVitest({ defineCacheKeyGenerator }) {
      defineCacheKeyGenerator(({ id }) => {
        if (id.includes('?') || path.resolve(id) !== indexFile) return undefined;
        return paraglideMessagesDigest(messagesDirectory);
      });
    },
    load(id) {
      if (id.includes('?') || path.resolve(id) !== indexFile) return undefined;
      const snapshot = readParaglideSnapshot(messagesDirectory);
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
