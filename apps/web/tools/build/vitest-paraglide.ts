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
 * message function and export alias verbatim and falling back to `export * from`
 * for any file whose imports or declarations do not match the generated shape.
 */
import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import path from 'node:path';

import type { Plugin } from 'vitest/config';

const REEXPORT = /^export\s+\*\s+from\s+['"]\.\/([^'"]+\.js)['"]\s*;?$/;
const RUNTIME_IMPORT = /^import\s*\{([^}]+)\}\s*from\s*['"]\.\.\/runtime\.js['"]\s*;?$/;
const TOP_LEVEL_DECL = /^(?:export\s+)?(?:const|let|var|function)\s+([A-Za-z_$][A-Za-z0-9_$]*)/;
const DECL_JSDOC_CAST =
  /^((?:export\s+)?const\s+[A-Za-z_$][A-Za-z0-9_$]*\s*=\s*)\/\*\* @type \{[\s\S]*?\} \*\/\s*(\()/;
const RETURN_JSDOC_CAST =
  /^(\s*(?:if\s*\([^)]+\)\s*)?return\s+)\/\*\* @type \{LocalizedString\} \*\/\s*(\()/;

interface ParsedMessageFile {
  readonly imports: readonly string[];
  readonly decls: readonly string[];
  readonly body: string;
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

/**
 * Extracts a generated Paraglide message file's runtime imports and body.
 * Returns `undefined` when the file uses another import or non-standard shape so
 * the caller keeps its `export * from` line intact.
 */
function parseMessageFile(source: string): ParsedMessageFile | undefined {
  const imports: string[] = [];
  const decls: string[] = [];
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
          if (clean) imports.push(clean);
        }
        continue;
      }
      startedCode = true;
    }
    if (/^\s*import\b/.test(line)) return undefined;
    const decl = TOP_LEVEL_DECL.exec(line);
    if (decl?.[1]) decls.push(decl[1]);
    kept.push(stripGeneratedTypeCast(line));
  }

  if (decls.length === 0) return undefined;
  return { imports, decls, body: kept.join('\n') };
}

/**
 * Builds a single ESM module equivalent to `messages/_index.js` by inlining every
 * generated message file that only imports from `../runtime.js` and has unique
 * top-level declarations.
 */
export function bundleParaglideIndex(messagesDirectory: string): string {
  const indexSource = readFileSync(path.join(messagesDirectory, '_index.js'), 'utf8');
  const runtimeImports = new Set<string>();
  const seenDecls = new Set<string>();
  const bodies: string[] = [];
  const fallbacks: string[] = [];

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
      fallbacks.push(rawLine);
      continue;
    }
    const parsed = parseMessageFile(readFileSync(path.join(messagesDirectory, fileName), 'utf8'));
    if (!parsed || parsed.decls.some((name) => seenDecls.has(name))) {
      fallbacks.push(rawLine);
      continue;
    }
    for (const specifier of parsed.imports) runtimeImports.add(specifier);
    for (const name of parsed.decls) seenDecls.add(name);
    bodies.push(parsed.body);
  }

  const parts: string[] = [];
  if (runtimeImports.size > 0) {
    parts.push(`import { ${[...runtimeImports].sort().join(', ')} } from '../runtime.js';`);
  }
  parts.push(...bodies, ...fallbacks);
  return `${parts.join('\n')}\n`;
}

/**
 * SHA-256 of the source message JSONs and Paraglide settings under `webRoot`, so
 * Vitest's persistent `fsModuleCache` invalidates `_index.js` whenever any
 * translation value changes even if the list of keys in `_index.js` stays identical.
 */
export function paraglideSourceDigest(webRoot: string): string | false {
  const sourceDir = path.resolve(webRoot, 'messages');
  if (!existsSync(sourceDir)) return false;
  const files = readdirSync(sourceDir)
    .filter((name) => name.endsWith('.json'))
    .sort();
  if (files.length === 0) return false;
  const hash = createHash('sha256');
  for (const file of files) {
    hash.update(file);
    hash.update('\0');
    hash.update(readFileSync(path.join(sourceDir, file)));
    hash.update('\0');
  }
  const settings = path.resolve(webRoot, 'project.inlang/settings.json');
  if (existsSync(settings)) {
    hash.update('settings.json\0');
    hash.update(readFileSync(settings));
  }
  return hash.digest('hex');
}

/** Vite plugin that collapses Paraglide's message barrel into one module during Vitest runs. */
export function vitestParaglideMessages(webRoot: string): Plugin {
  const messagesDirectory = path.resolve(webRoot, 'src/lib/i18n/paraglide/messages');
  const indexFile = path.join(messagesDirectory, '_index.js');
  let cachedMtime: number | undefined;
  let cachedCode: string | undefined;

  return {
    name: 'fvoci:vitest-paraglide-messages',
    enforce: 'pre',
    configureVitest({ defineCacheKeyGenerator }) {
      defineCacheKeyGenerator(({ id }) => {
        if (id.includes('?') || path.resolve(id) !== indexFile) return undefined;
        return paraglideSourceDigest(webRoot);
      });
    },
    load(id) {
      if (id.includes('?') || path.resolve(id) !== indexFile) return undefined;
      const mtime = statSync(indexFile).mtimeMs;
      if (cachedCode === undefined || cachedMtime !== mtime) {
        cachedCode = bundleParaglideIndex(messagesDirectory);
        cachedMtime = mtime;
      }
      return { code: cachedCode, map: null };
    },
  };
}
