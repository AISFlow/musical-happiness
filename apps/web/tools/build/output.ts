/**
 * Build steps that shape the output directory for the server.
 *
 * The server sends `Cache-Control: immutable` for a file under `static/` whose
 * name carries a content hash, and it sends `<file>.br`, `<file>.zst` or
 * `<file>.gz` instead of `<file>` when one lies next to it and the client
 * accepts the encoding. `checkHashedNames` fails the build when a file would
 * miss the first rule, `precompress` writes the files for the second, and
 * holds the stylesheet every page loads first to its size.
 */
import { existsSync } from 'node:fs';
import { readdir, readFile, stat, writeFile } from 'node:fs/promises';
import { availableParallelism } from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import { brotliCompress, constants, gzip, zstdCompress } from 'node:zlib';

import type { AST } from 'svelte/compiler';
import type { Plugin } from 'vite';

import { testCpus } from '../test-cpus.ts';

import { ENCODINGS, type Encoding } from './encodings.ts';

const brotli = promisify(brotliCompress);
const gzipAsync = promisify(gzip);
const zstd = promisify(zstdCompress);

/**
 * The level the `.zst` files are written at: 19, the highest of the regular
 * levels.
 *
 * The files are compressed once, at build time, so time does not decide (all
 * text files of a build take about 0.1 s at this level). Above 19 are the
 * levels zstd calls "ultra". They gain nothing on files this small (the
 * totals at 19, 20 and 22 differ by four bytes), and for a large file they
 * ask for a window the `zstd` content coding does not allow
 * (`MAX_ZSTD_WINDOW`): measured on 17 MB of input, level 19 asks for 8 MB,
 * levels 20 to 22 for all 17.
 */
export const ZSTD_LEVEL = 19;

/**
 * The largest window a frame sent with `Content-Encoding: zstd` may ask a
 * client for: 8 MB (RFC 9659, section 3). A browser refuses a larger one.
 */
export const MAX_ZSTD_WINDOW = 8 * 1024 * 1024;

/**
 * The server's test for "this name contains a content hash": some part
 * between `-`, `.` and `_` is at least eight hexadecimal digits long and has
 * a decimal digit in it.
 */
export function hasContentHash(fileName: string): boolean {
  return fileName
    .split(/[-._]/)
    .some((part) => part.length >= 8 && /^[0-9a-fA-F]+$/.test(part) && /[0-9]/.test(part));
}

/**
 * Files that are meant to be revalidated on every request, by name: `favicon.svg` is linked by
 * its name, and `version.json` is what a tab asks for to learn of a newer build (`version.ts`).
 */
const UNHASHED_ON_PURPOSE = new Set([
  'THIRD_PARTY_NOTICES.txt',
  'favicon.svg',
  'viewer-frame.html',
  'editor-frame.html',
  'version.json',
]);

/** Already compressed formats; compressing them again gains nothing. */
const COMPRESSIBLE = new Set([
  '.wasm',
  '.css',
  '.html',
  '.js',
  '.json',
  '.map',
  '.mjs',
  '.svg',
  '.txt',
  '.webmanifest',
  '.xml',
]);

const COMPRESSED = new Set<string>(ENCODINGS.map((encoding) => encoding.extension));

/** Whether a file is the compressed form of the file next to it. */
const isCompressedForm = (file: string): boolean => COMPRESSED.has(path.extname(file));

async function walk(directory: string): Promise<string[]> {
  const entries = await readdir(directory, { withFileTypes: true });
  const files: string[] = [];
  for (const entry of entries) {
    const full = path.join(directory, entry.name);
    if (entry.isDirectory()) files.push(...(await walk(full)));
    else if (entry.isFile()) files.push(full);
  }
  return files.sort();
}

function outputDirectory(plugin: {
  environment: { config: { root: string; build: { outDir: string } } };
}): string {
  const { root, build } = plugin.environment.config;
  return path.resolve(root, build.outDir);
}

/** Fails the build when a file under `static/` has no content hash in its name. */
export function checkHashedNames(): Plugin {
  return {
    name: 'fvoci:check-hashed-names',
    apply: 'build',
    async closeBundle() {
      const staticDirectory = path.join(outputDirectory(this), 'static');
      // This hook also runs after a build that stopped before it wrote
      // anything. Failing here then would hide the error that stopped it.
      if (!existsSync(staticDirectory)) return;
      const unhashed = (await walk(staticDirectory))
        .map((file) => path.relative(staticDirectory, file))
        .filter((file) => !isCompressedForm(file))
        .filter((file) => !UNHASHED_ON_PURPOSE.has(file) && !hasContentHash(path.basename(file)));
      if (unhashed.length > 0) {
        this.error(
          `files under static/ without a content hash in the name (the server would not cache them):\n  ${unhashed.join('\n  ')}`,
        );
      }
    },
  };
}

/**
 * The window a zstd frame asks its reader to hold, in bytes, read from the
 * frame header (RFC 8878, section 3.1.1.1). A frame that says how long its
 * content is and fits it in one segment needs exactly that much.
 */
export function zstdWindowSize(frame: Uint8Array): number {
  const view = Buffer.from(frame.buffer, frame.byteOffset, frame.byteLength);
  if (view.length < 6 || view.readUInt32LE(0) !== 0xfd2fb528) throw new Error('not a zstd frame');
  const descriptor = view.readUInt8(4);
  const singleSegment = (descriptor & 0x20) !== 0;
  if (!singleSegment) {
    const window = view.readUInt8(5);
    const base = 2 ** (10 + (window >> 3));
    return base + (base / 8) * (window & 7);
  }
  // No window descriptor: the content size follows the dictionary id.
  const at = 5 + ([0, 1, 2, 4][descriptor & 3] ?? 0);
  switch (descriptor >> 6) {
    case 0:
      return view.readUInt8(at);
    case 1:
      return view.readUInt16LE(at) + 256;
    case 2:
      return view.readUInt32LE(at);
    default:
      return Number(view.readBigUInt64LE(at));
  }
}

const toError = (reason: unknown): Error =>
  reason instanceof Error ? reason : new Error(String(reason));

/** The compressed forms of one file's bytes, by the extension each is written with. */
export async function compressedForms(
  source: Buffer,
): Promise<Record<Encoding['extension'], Buffer>> {
  const [brResult, zstResult, gzResult] = await Promise.allSettled([
    brotli(source, {
      params: {
        [constants.BROTLI_PARAM_QUALITY]: constants.BROTLI_MAX_QUALITY,
        [constants.BROTLI_PARAM_SIZE_HINT]: source.length,
      },
    }),
    // The pledged size puts the length of the content into the frame header
    // and keeps the window no larger than the content.
    zstd(source, {
      params: { [constants.ZSTD_c_compressionLevel]: ZSTD_LEVEL },
      pledgedSrcSize: source.length,
    }),
    gzipAsync(source, { level: constants.Z_BEST_COMPRESSION }),
  ]);
  if (brResult.status === 'rejected') throw toError(brResult.reason);
  if (zstResult.status === 'rejected') throw toError(zstResult.reason);
  if (gzResult.status === 'rejected') throw toError(gzResult.reason);
  const br = brResult.value;
  const zst = zstResult.value;
  const gz = gzResult.value;
  if (zstdWindowSize(zst) > MAX_ZSTD_WINDOW) {
    throw new Error(
      `the zstd frame asks for a window of ${zstdWindowSize(zst)} bytes; a browser accepts ${MAX_ZSTD_WINDOW} at most`,
    );
  }
  return { '.br': br, '.zst': zst, '.gz': gz };
}

export const MAX_PRECOMPRESS_CONCURRENCY = 8;

/**
 * Bounded file concurrency for `precompressDirectory`: respects `FVOCI_TEST_CPUS`
 * via `testCpus()` when valid (falling back to `os.availableParallelism()` on
 * unset or invalid values so a bad test variable never stops a build), capped at
 * `MAX_PRECOMPRESS_CONCURRENCY` so large builds saturate compression workers
 * without unbounded memory growth.
 */
export function precompressConcurrency(env: NodeJS.ProcessEnv = process.env): number {
  let cpus: number | undefined;
  try {
    cpus = testCpus(env);
  } catch {
    cpus = undefined;
  }
  return Math.max(1, Math.min(cpus ?? availableParallelism(), MAX_PRECOMPRESS_CONCURRENCY));
}

/**
 * Writes `<file>.br`, `<file>.zst` and `<file>.gz` next to every compressible
 * file under a directory, each unless the compressed form is not smaller.
 * Compresses largest files first across a bounded worker pool and returns the
 * written paths in deterministic sorted order. On any read/compression/write
 * error, stops queuing new files and drains all already-started writes and
 * active workers before rethrowing the first error.
 */
export async function precompressDirectory(
  directory: string,
  concurrency = precompressConcurrency(),
): Promise<string[]> {
  const candidates = (await walk(directory)).filter((file) => COMPRESSIBLE.has(path.extname(file)));
  if (candidates.length === 0) return [];

  // Longest-processing-time-first ordering starts large WASM/JS assets immediately
  // so they compress in parallel with smaller chunks instead of creating a long tail.
  const statResults = await Promise.allSettled(
    candidates.map(async (file) => ({ file, size: (await stat(file)).size })),
  );
  const sized: { file: string; size: number }[] = [];
  for (const result of statResults) {
    if (result.status === 'rejected') throw toError(result.reason);
    sized.push(result.value);
  }
  sized.sort((a, b) => b.size - a.size || (a.file < b.file ? -1 : a.file > b.file ? 1 : 0));

  const written: string[] = [];
  let next = 0;
  let firstError: Error | undefined;
  const hasFailed = (): boolean => firstError !== undefined;
  const recordError = (error: unknown): void => {
    firstError ??= toError(error);
  };
  const limit = Number.isFinite(concurrency) ? Math.max(1, Math.floor(concurrency)) : 1;

  const worker = async (): Promise<void> => {
    while (!hasFailed() && next < sized.length) {
      const entry = sized[next];
      next += 1;
      if (!entry) break;
      try {
        const source = await readFile(entry.file);
        if (hasFailed()) break;
        const forms = await compressedForms(source);
        if (hasFailed()) break;
        const writes: Promise<void>[] = [];
        for (const { extension } of ENCODINGS) {
          if (forms[extension].length >= source.length) continue;
          const target = entry.file + extension;
          writes.push(
            writeFile(target, forms[extension]).then(
              () => {
                written.push(target);
              },
              (error: unknown) => {
                recordError(error);
              },
            ),
          );
        }
        await Promise.allSettled(writes);
      } catch (error) {
        recordError(error);
      }
    }
  };

  await Promise.allSettled(Array.from({ length: Math.min(limit, sized.length) }, () => worker()));
  if (firstError !== undefined) throw firstError;
  return written.sort();
}

export interface AppChunkRecord {
  /** Output path relative to `outDir`, e.g. `static/foo-0123456789abcdef.js`. */
  fileName: string;
  /** Module IDs bundled into the chunk. */
  moduleIds: readonly string[];
}

/**
 * Reports any JS chunk built from `src/` (excluding `\0` virtual and `?worker`
 * wrapper shims) that failed to produce every compressed form (`.br`, `.zst`,
 * `.gz`). WebKit over plain HTTP asks for `gzip`, and a tiny shared module
 * whose output is smaller than gzip's 18-byte framing has no `.gz` written.
 */
export function missingAppChunkEncodings(
  chunks: Iterable<AppChunkRecord>,
  srcDirectory: string,
  outputDir: string,
  emittedFiles: ReadonlySet<string>,
  written: ReadonlySet<string>,
): string[] {
  const normalizedSrc = srcDirectory.replaceAll('\\', '/');
  const srcPrefix = normalizedSrc.endsWith('/') ? normalizedSrc : `${normalizedSrc}/`;
  const problems: string[] = [];
  for (const chunk of chunks) {
    if (!chunk.fileName.endsWith('.js')) continue;
    const fullPath = path.join(outputDir, chunk.fileName);
    // Vite removes empty CSS-only `.js` chunks (e.g. dynamic `.css` imports) before writing files.
    if (!emittedFiles.has(fullPath)) continue;
    const fromAppSrc = chunk.moduleIds.some((rawId) => {
      if (rawId.startsWith('\0') || rawId.includes('?')) return false;
      return rawId.replaceAll('\\', '/').startsWith(srcPrefix);
    });
    if (!fromAppSrc) continue;
    const missing = ENCODINGS.map((encoding) => encoding.extension).filter(
      (extension) => !written.has(fullPath + extension),
    );
    if (missing.length > 0) {
      problems.push(`${chunk.fileName} (missing ${missing.join(', ')})`);
    }
  }
  return problems.sort();
}

/**
 * Reports every stylesheet under `static/` that lacks one of its compressed
 * forms, by its path relative to `outDir`. The server answers WebKit's
 * `Accept-Encoding: gzip` with the plain file when `.gz` is missing, and a
 * few dozen bytes of CSS (a component's lone scoped `<style>`) come out of
 * gzip no smaller than they went in, so it is not written.
 */
export function missingStylesheetEncodings(
  outputDir: string,
  emittedFiles: Iterable<string>,
  written: ReadonlySet<string>,
): string[] {
  const problems: string[] = [];
  for (const file of emittedFiles) {
    if (path.extname(file) !== '.css') continue;
    const missing = ENCODINGS.map((encoding) => encoding.extension).filter(
      (extension) => !written.has(file + extension),
    );
    if (missing.length > 0) {
      const name = path.relative(outputDir, file).replaceAll('\\', '/');
      problems.push(`${name} (missing ${missing.join(', ')})`);
    }
  }
  return problems.sort();
}

/**
 * The most bytes the stylesheet every page waits for (`static/index-*.css`) may have, before
 * compression. It was 181,966 when this was set; it is only ever lowered.
 */
export const BOOT_CSS_MAX_BYTES = 186_000;

const AUTOFILL = ':-webkit-autofill';

/**
 * Where a sheet has more than one rule for the vendor's autofill name, by at-rule and by what
 * a selector has before the field (`.dark`). One rule is written for every field there: a list
 * with a vendor's name in it is built as a rule for each of its selectors, which once was 72.
 */
function repeatedAutofill(css: string, sheet: Pick<AST.CSS.StyleSheet, 'children'>): string[] {
  const rules = new Map<string, number>();
  const read = (nodes: readonly AST.CSS.Node[], within: string): void => {
    for (const node of nodes) {
      if (node.type === 'Atrule') {
        read(node.block?.children ?? [], `${within}@${node.name} ${node.prelude} `);
      } else if (node.type === 'Rule') {
        const places = node.prelude.children
          .filter(({ start, end }) => css.slice(start, end).includes(AUTOFILL))
          .map(({ start, children }) => css.slice(start, children.at(-1)?.start).trim());
        for (const place of new Set(places)) {
          const key = `${within}${place} ${AUTOFILL}`.replace(/\s+/g, ' ').trim();
          rules.set(key, (rules.get(key) ?? 0) + 1);
        }
        read(node.block.children, `${within}${css.slice(node.prelude.start, node.prelude.end)} `);
      }
    }
  };
  read(sheet.children, '');
  return [...rules].filter(([, count]) => count > 1).map(([key, count]) => `${count} × ${key}`);
}

/** The size of the boot stylesheet of a build, and what is wrong with it. */
export async function bootStylesheet(
  staticDirectory: string,
): Promise<{ bytes: number; problems: string[] }> {
  const { parseCss } = await import('svelte/compiler');
  const names = (await readdir(staticDirectory)).filter((name) => /^index-.*\.css$/.test(name));
  const sheets = await Promise.all(names.map((name) => readFile(path.join(staticDirectory, name))));
  const bytes = sheets.reduce((sum, sheet) => sum + sheet.length, 0);
  const problems: string[] = [];
  if (names.length === 0) problems.push('no boot stylesheet static/index-*.css to measure');
  if (bytes > BOOT_CSS_MAX_BYTES) {
    problems.push(
      `the boot stylesheet (${names.join(', ')}) has ${bytes} bytes, ${bytes - BOOT_CSS_MAX_BYTES} more than the ${BOOT_CSS_MAX_BYTES} it may have (BOOT_CSS_MAX_BYTES); rules only a lazy feature needs go into a sheet that feature imports`,
    );
  }
  const repeated = sheets.map(String).flatMap((css) => repeatedAutofill(css, parseCss(css)));
  if (repeated.length > 0) {
    problems.push(
      `the boot stylesheet repeats rules for ${AUTOFILL}; write one for every field:\n  ${repeated.join('\n  ')}`,
    );
  }
  return { bytes, problems };
}

/**
 * Writes the compressed forms of the files under `static/` (see
 * `precompressDirectory`), and fails the build if any `src/` JS chunk or any
 * stylesheet was too small to produce all three compressed forms, or if the
 * boot stylesheet is past its size (see `bootStylesheet`).
 *
 * `index.html` is left alone: the server fills the base URL into it on every
 * request and never sends a file from disk for it.
 */
export function precompress(): Plugin {
  const chunks: AppChunkRecord[] = [];
  return {
    name: 'fvoci:precompress',
    apply: 'build',
    generateBundle(_options, bundle) {
      chunks.length = 0;
      for (const item of Object.values(bundle)) {
        if (item.type === 'chunk') {
          chunks.push({ fileName: item.fileName, moduleIds: item.moduleIds });
        }
      }
    },
    async closeBundle() {
      const started = performance.now();
      const outDir = outputDirectory(this);
      const staticDirectory = path.join(outDir, 'static');
      // As above: nothing to do after a build that wrote nothing.
      if (!existsSync(staticDirectory)) return;
      const emitted = new Set(await walk(staticDirectory));
      const written = new Set(await precompressDirectory(staticDirectory));
      const extensions = ENCODINGS.map((encoding) => encoding.extension).join('/');
      this.info(
        `precompress: wrote ${written.size} ${extensions} files in ${Math.round(performance.now() - started)} ms`,
      );
      const srcDirectory = path.resolve(this.environment.config.root, 'src');
      const { bytes, problems } = await bootStylesheet(staticDirectory);
      this.info(`boot CSS: ${bytes} of ${BOOT_CSS_MAX_BYTES} bytes`);
      const chunksBare = missingAppChunkEncodings(chunks, srcDirectory, outDir, emitted, written);
      if (chunksBare.length > 0) {
        problems.push(
          `app JS chunks too small to produce all compressed forms (${extensions}); merge tiny shared leaf modules in vite.config.ts:\n  ${chunksBare.join('\n  ')}`,
        );
      }
      const stylesheetsBare = missingStylesheetEncodings(outDir, emitted, written);
      if (stylesheetsBare.length > 0) {
        problems.push(
          `stylesheets too small to produce all compressed forms (${extensions}); a component's tiny <style> becomes a file of its own, so write it with utility classes instead:\n  ${stylesheetsBare.join('\n  ')}`,
        );
      }
      if (problems.length > 0) this.error(problems.join('\n'));
    },
  };
}

export interface FileSizes {
  /** Path under the directory. */
  file: string;
  bytes: number;
  /** The size of each compressed form that lies next to the file. */
  compressed: Partial<Record<Encoding['name'], number>>;
}

/** The sizes of the files of a build and of their compressed forms, for the report. */
export async function outputSizes(directory: string): Promise<FileSizes[]> {
  const files = await walk(directory);
  const sizes: FileSizes[] = [];
  for (const file of files.filter((candidate) => !isCompressedForm(candidate))) {
    const compressed: FileSizes['compressed'] = {};
    for (const { name, extension } of ENCODINGS) {
      if (files.includes(file + extension)) compressed[name] = (await stat(file + extension)).size;
    }
    sizes.push({
      file: path.relative(directory, file),
      bytes: (await stat(file)).size,
      compressed,
    });
  }
  return sizes;
}
