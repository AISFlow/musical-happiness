/**
 * The build's compressed files and the choice between them.
 */
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { availableParallelism } from 'node:os';
import path from 'node:path';
import { brotliDecompressSync, constants, gunzipSync, zstdDecompressSync } from 'node:zlib';

import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { acceptsEncoding, chooseEncoding, ENCODINGS } from '../../tools/build/encodings.ts';
import {
  compressedForms,
  MAX_PRECOMPRESS_CONCURRENCY,
  MAX_ZSTD_WINDOW,
  missingAppChunkEncodings,
  outputSizes,
  precompressConcurrency,
  precompressDirectory,
  ZSTD_LEVEL,
  zstdWindowSize,
} from '../../tools/build/output.ts';

import { WEB_ROOT } from './link-pages.ts';

/** Text that compresses: a style sheet's worth of rules that repeat. */
const sheet = Array.from(
  { length: 400 },
  (_, index) => `.rule-${index} { color: var(--tone-${index % 7}); margin: ${index % 5}px; }`,
).join('\n');

describe('the compressed forms of a build', () => {
  let root = '';
  let written: string[] = [];

  beforeAll(async () => {
    const cache = path.join(WEB_ROOT, 'node_modules/.cache');
    mkdirSync(cache, { recursive: true });
    root = mkdtempSync(path.join(cache, 'build-precompress-'));
    mkdirSync(path.join(root, 'deeper'));
    writeFileSync(path.join(root, 'sheet-0123456789abcdef.css'), sheet);
    writeFileSync(path.join(root, 'deeper/script-0123456789abcdef.js'), `// ${sheet}`);
    writeFileSync(path.join(root, 'tiny.txt'), 'a');
    writeFileSync(path.join(root, 'font-0123456789abcdef.woff2'), sheet);
    written = await precompressDirectory(root);
  });

  afterAll(() => {
    if (root !== '') rmSync(root, { recursive: true, force: true });
  });

  it('are three files next to each text file', () => {
    for (const file of ['sheet-0123456789abcdef.css', 'deeper/script-0123456789abcdef.js']) {
      for (const extension of ['.br', '.zst', '.gz']) {
        expect(existsSync(path.join(root, file + extension)), file + extension).toBe(true);
      }
    }
    expect(written).toHaveLength(6);
  });

  it('give back the file, byte for byte, when read with each decoder', () => {
    for (const file of ['sheet-0123456789abcdef.css', 'deeper/script-0123456789abcdef.js']) {
      const source = readFileSync(path.join(root, file));
      const read = (extension: string): Buffer => readFileSync(path.join(root, file + extension));
      expect(brotliDecompressSync(read('.br')).equals(source), `${file}.br`).toBe(true);
      expect(zstdDecompressSync(read('.zst')).equals(source), `${file}.zst`).toBe(true);
      expect(gunzipSync(read('.gz')).equals(source), `${file}.gz`).toBe(true);
      for (const extension of ['.br', '.zst', '.gz']) {
        expect(read(extension).length, file + extension).toBeLessThan(source.length);
      }
    }
  });

  it('are not written where they would not be smaller, nor for a format that is compressed already', () => {
    for (const extension of ['.br', '.zst', '.gz']) {
      expect(existsSync(path.join(root, `tiny.txt${extension}`))).toBe(false);
      expect(existsSync(path.join(root, `font-0123456789abcdef.woff2${extension}`))).toBe(false);
    }
  });

  it('are the same bytes when the build runs again', async () => {
    const before = written.map((file) => readFileSync(file));
    expect(written).toEqual([...written].sort());
    expect(await precompressDirectory(root, 1)).toEqual(written);
    expect(written.map((file) => readFileSync(file))).toEqual(before);
    expect(await precompressDirectory(root, 4)).toEqual(written);
    expect(written.map((file) => readFileSync(file))).toEqual(before);
  });

  it('bounds precompress concurrency and reuses testCpus safely', () => {
    const fallback = Math.max(1, Math.min(availableParallelism(), MAX_PRECOMPRESS_CONCURRENCY));
    expect(MAX_PRECOMPRESS_CONCURRENCY).toBe(8);
    expect(precompressConcurrency({ FVOCI_TEST_CPUS: '1' })).toBe(1);
    expect(precompressConcurrency({ FVOCI_TEST_CPUS: ' 4 ' })).toBe(4);
    expect(precompressConcurrency({ FVOCI_TEST_CPUS: '8' })).toBe(8);
    expect(precompressConcurrency({ FVOCI_TEST_CPUS: '32' })).toBe(MAX_PRECOMPRESS_CONCURRENCY);
    for (const env of [
      {},
      { FVOCI_TEST_CPUS: '' },
      { FVOCI_TEST_CPUS: '0' },
      { FVOCI_TEST_CPUS: '-2' },
      { FVOCI_TEST_CPUS: 'invalid' },
    ]) {
      expect(precompressConcurrency(env)).toBe(fallback);
    }
  });

  it('clamps non-positive, non-finite, and oversized pool bounds cleanly', async () => {
    for (const bound of [0, -3, Number.NaN, 100]) {
      expect(await precompressDirectory(root, bound), String(bound)).toEqual(written);
    }
  });

  it('stops queuing new files and drains all in-flight writes and workers on failure with zero lingering writes', async () => {
    const cache = path.join(WEB_ROOT, 'node_modules/.cache');
    mkdirSync(cache, { recursive: true });
    const variedSheet = (rules: number): string =>
      Array.from(
        { length: rules },
        (_, i) =>
          `.r-${i}-${((i * 2654435761) >>> 0).toString(36)}{color:var(--t-${i % 97});padding:${i % 31}px ${(i * 7) % 29}px}`,
      ).join('\n');
    const snapshot = (dir: string): Record<string, number> =>
      Object.fromEntries(
        readdirSync(dir)
          .sort()
          .map((name) => {
            const st = statSync(path.join(dir, name));
            return [name, st.isDirectory() ? -1 : st.size];
          }),
      );

    // 1. Deterministic stop-queuing check: with concurrency = 1, the larger failing file always
    //    runs first and hits EISDIR before the smaller queued file can ever be picked up.
    const queueRoot = mkdtempSync(path.join(cache, 'build-precompress-queue-'));
    try {
      writeFileSync(path.join(queueRoot, 'fail.css'), variedSheet(200));
      writeFileSync(path.join(queueRoot, 'queued.css'), variedSheet(20));
      // A directory at the target `.br` path triggers EISDIR on every platform (including root).
      mkdirSync(path.join(queueRoot, 'fail.css.br'));

      await expect(precompressDirectory(queueRoot, 1)).rejects.toMatchObject({ code: 'EISDIR' });

      const afterQueueFail = snapshot(queueRoot);
      expect(existsSync(path.join(queueRoot, 'queued.css.br'))).toBe(false);
      expect(existsSync(path.join(queueRoot, 'queued.css.zst'))).toBe(false);
      expect(existsSync(path.join(queueRoot, 'queued.css.gz'))).toBe(false);

      await new Promise((resolve) => setTimeout(resolve, 250));
      expect(snapshot(queueRoot)).toEqual(afterQueueFail);
    } finally {
      rmSync(queueRoot, { recursive: true, force: true });
    }

    // 2. Deterministic concurrent-worker drain check: with concurrency = 2 and exactly 2 files,
    //    both start in batch 1 with no queued file to race; `fail.css` hits EISDIR while worker 1
    //    compresses `slow.css`, and zero disk writes may land after rejection.
    const drainRoot = mkdtempSync(path.join(cache, 'build-precompress-drain-'));
    try {
      writeFileSync(path.join(drainRoot, 'slow.css'), variedSheet(2000));
      writeFileSync(path.join(drainRoot, 'fail.css'), variedSheet(60));
      mkdirSync(path.join(drainRoot, 'fail.css.br'));

      await expect(precompressDirectory(drainRoot, 2)).rejects.toMatchObject({ code: 'EISDIR' });

      const immediatelyAfter = snapshot(drainRoot);
      // Give any leaked background compression/write plenty of time to land on disk.
      await new Promise((resolve) => setTimeout(resolve, 250));
      expect(snapshot(drainRoot)).toEqual(immediatelyAfter);
    } finally {
      rmSync(drainRoot, { recursive: true, force: true });
    }
  });

  it('are listed with their sizes, each file once', async () => {
    const sizes = await outputSizes(root);
    expect(sizes.map(({ file }) => file)).toEqual([
      'deeper/script-0123456789abcdef.js',
      'font-0123456789abcdef.woff2',
      'sheet-0123456789abcdef.css',
      'tiny.txt',
    ]);
    const css = sizes.find(({ file }) => file.endsWith('.css'));
    expect(css?.bytes).toBe(Buffer.byteLength(sheet));
    expect(Object.keys(css?.compressed ?? {}).sort()).toEqual(['br', 'gzip', 'zstd']);
    expect(sizes.find(({ file }) => file === 'tiny.txt')?.compressed).toEqual({});
  });
});

describe('a zstd frame of the build', () => {
  it('says how long its content is and asks for no more memory than that', async () => {
    const source = Buffer.from(sheet);
    const { '.zst': frame } = await compressedForms(source);
    // Bit 5 of the descriptor: the content is one segment, as long as the header says.
    expect(frame.readUInt8(4) & 0x20).toBe(0x20);
    expect(zstdWindowSize(frame)).toBe(source.length);
    expect(zstdWindowSize(frame)).toBeLessThanOrEqual(MAX_ZSTD_WINDOW);
  });

  it('is written at the highest level that is not an "ultra" one', () => {
    expect(ZSTD_LEVEL).toBe(19);
    expect(constants.ZSTD_c_compressionLevel).toBeTypeOf('number');
  });

  it('has its window read from the header, with and without a window descriptor', () => {
    const magic = [0x28, 0xb5, 0x2f, 0xfd];
    // One segment, content size in one byte: 200 bytes.
    expect(zstdWindowSize(Uint8Array.from([...magic, 0x20, 200]))).toBe(200);
    // One segment, content size in two bytes, stored less 256: 1000 bytes.
    expect(zstdWindowSize(Uint8Array.from([...magic, 0x60, 0xe8, 0x02]))).toBe(1000);
    // A window descriptor: exponent 13 (8 MB), mantissa 0.
    expect(zstdWindowSize(Uint8Array.from([...magic, 0x00, 13 << 3]))).toBe(MAX_ZSTD_WINDOW);
    // Exponent 13, mantissa 1: an eighth more than 8 MB.
    expect(zstdWindowSize(Uint8Array.from([...magic, 0x00, (13 << 3) | 1]))).toBe(
      MAX_ZSTD_WINDOW * 1.125,
    );
    expect(() => zstdWindowSize(Uint8Array.from([0x1f, 0x8b, 8, 0, 0, 0]))).toThrow(/not a zstd/);
  });
});

describe('the encoding a client is sent', () => {
  const all = (): boolean => true;

  it('is one the header accepts', () => {
    expect(acceptsEncoding('gzip, deflate, br, zstd', 'zstd')).toBe(true);
    expect(acceptsEncoding('gzip, deflate', 'zstd')).toBe(false);
    expect(acceptsEncoding(undefined, 'gzip')).toBe(false);
    expect(acceptsEncoding('', 'gzip')).toBe(false);
    expect(acceptsEncoding('GZIP', 'gzip')).toBe(true);
    expect(acceptsEncoding(['gzip', 'zstd'], 'zstd')).toBe(true);
    // `br` is not a part of another name.
    expect(acceptsEncoding('brotli-x, x-br', 'br')).toBe(false);
  });

  it('is not one the header refuses with a weight of zero', () => {
    expect(acceptsEncoding('zstd;q=0, gzip', 'zstd')).toBe(false);
    expect(acceptsEncoding('zstd; q=0.0, gzip', 'zstd')).toBe(false);
    expect(acceptsEncoding('zstd;q=0.5', 'zstd')).toBe(true);
    expect(acceptsEncoding('*', 'zstd')).toBe(true);
    expect(acceptsEncoding('*;q=0', 'zstd')).toBe(false);
    expect(acceptsEncoding('*, zstd;q=0', 'zstd')).toBe(false);
    expect(acceptsEncoding('*;q=0, zstd', 'zstd')).toBe(true);
  });

  it('is zstd for a client that accepts zstd and not brotli', () => {
    expect(chooseEncoding('gzip, zstd', all)).toEqual({ name: 'zstd', extension: '.zst' });
    expect(chooseEncoding('zstd', all)?.extension).toBe('.zst');
  });

  it('is brotli before zstd, and zstd before gzip, when the client accepts several', () => {
    expect(ENCODINGS.map((encoding) => encoding.name)).toEqual(['br', 'zstd', 'gzip']);
    expect(chooseEncoding('gzip, deflate, br, zstd', all)?.name).toBe('br');
    expect(chooseEncoding('gzip, deflate, br;q=0, zstd', all)?.name).toBe('zstd');
    expect(chooseEncoding('gzip, deflate', all)?.name).toBe('gzip');
  });

  it('is only one the build wrote a file for', () => {
    const only =
      (...extensions: string[]) =>
      (extension: string): boolean =>
        extensions.includes(extension);
    expect(chooseEncoding('gzip, br, zstd', only('.zst', '.gz'))?.name).toBe('zstd');
    expect(chooseEncoding('gzip, br, zstd', only('.gz'))?.name).toBe('gzip');
    expect(chooseEncoding('gzip, br, zstd', only())).toBeUndefined();
    expect(chooseEncoding('identity', all)).toBeUndefined();
    expect(chooseEncoding(undefined, all)).toBeUndefined();
  });
});

describe('missingAppChunkEncodings', () => {
  const outDir = '/repo/apps/web/dist';
  const srcDir = '/repo/apps/web/src';

  it('flags a src/ JS chunk missing .gz while ignoring vendor, pruned CSS, virtual, and query-shim chunks', () => {
    const emitted = new Set([
      `${outDir}/static/App-0123456789abcdef.js`,
      `${outDir}/static/tiny-leaf-0123456789abcdef.js`,
      `${outDir}/static/vendor-stub-0123456789abcdef.js`,
      `${outDir}/static/virtual-helper-0123456789abcdef.js`,
      `${outDir}/static/diff-worker-0123456789abcdef.js`,
    ]);
    const written = new Set([
      `${outDir}/static/App-0123456789abcdef.js.br`,
      `${outDir}/static/App-0123456789abcdef.js.zst`,
      `${outDir}/static/App-0123456789abcdef.js.gz`,
      `${outDir}/static/tiny-leaf-0123456789abcdef.js.br`,
      `${outDir}/static/tiny-leaf-0123456789abcdef.js.zst`,
      `${outDir}/static/vendor-stub-0123456789abcdef.js.br`,
      `${outDir}/static/virtual-helper-0123456789abcdef.js.br`,
      `${outDir}/static/diff-worker-0123456789abcdef.js.br`,
    ]);
    const chunks = [
      {
        fileName: 'static/App-0123456789abcdef.js',
        moduleIds: [`${srcDir}/app/App.svelte`],
      },
      {
        fileName: 'static/tiny-leaf-0123456789abcdef.js',
        moduleIds: [`${srcDir}/lib/state/course-types.ts`],
      },
      {
        fileName: 'static/katex-0123456789abcdef.js',
        moduleIds: [`${srcDir}/styles/katex.css`],
      },
      {
        fileName: 'static/vendor-stub-0123456789abcdef.js',
        moduleIds: ['/repo/node_modules/mermaid/dist/diagram.js'],
      },
      {
        // `\0` virtual module with no `?` query suffix.
        fileName: 'static/virtual-helper-0123456789abcdef.js',
        moduleIds: [`\0${srcDir}/lib/virtual-helper.ts`],
      },
      {
        // `?worker_file` query shim with no leading `\0`.
        fileName: 'static/diff-worker-0123456789abcdef.js',
        moduleIds: [`${srcDir}/lib/editor/diff-worker.ts?worker_file&type=module`],
      },
    ];
    expect(missingAppChunkEncodings(chunks, srcDir, outDir, emitted, written)).toEqual([
      'static/tiny-leaf-0123456789abcdef.js (missing .gz)',
    ]);
  });

  it('normalizes Windows backslashes in srcDirectory and moduleIds', () => {
    const winSrc = 'C:\\repo\\apps\\web\\src';
    const emitted = new Set([
      `${outDir}/static/backslash-id-0123456789abcdef.js`,
      `${outDir}/static/posix-id-0123456789abcdef.js`,
    ]);
    const written = new Set([
      `${outDir}/static/backslash-id-0123456789abcdef.js.br`,
      `${outDir}/static/backslash-id-0123456789abcdef.js.zst`,
      `${outDir}/static/posix-id-0123456789abcdef.js.br`,
      `${outDir}/static/posix-id-0123456789abcdef.js.zst`,
    ]);
    const chunks = [
      {
        fileName: 'static/backslash-id-0123456789abcdef.js',
        moduleIds: ['C:\\repo\\apps\\web\\src\\lib\\state\\course-types.ts'],
      },
      {
        fileName: 'static/posix-id-0123456789abcdef.js',
        moduleIds: ['C:/repo/apps/web/src/lib/state/file-versions.ts'],
      },
    ];
    expect(missingAppChunkEncodings(chunks, winSrc, outDir, emitted, written)).toEqual([
      'static/backslash-id-0123456789abcdef.js (missing .gz)',
      'static/posix-id-0123456789abcdef.js (missing .gz)',
    ]);
    expect(missingAppChunkEncodings(chunks, `${winSrc}\\`, outDir, emitted, written)).toEqual([
      'static/backslash-id-0123456789abcdef.js (missing .gz)',
      'static/posix-id-0123456789abcdef.js (missing .gz)',
    ]);
  });
});
