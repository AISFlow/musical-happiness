/** `static/version.json`: the content hash of the entry script (`tools/build/version.ts`). */
import { describe, expect, it } from 'vitest';

import { hasContentHash } from '../../tools/build/output.ts';
import { buildVersion, VERSION_FILE, versionOfScript } from '../../tools/build/version.ts';

type Emitted = { type: string; fileName: string; source: string };

/** What the plugin writes for a bundle of these files. */
function written(bundle: Record<string, object>): { files: Emitted[]; errors: string[] } {
  const files: Emitted[] = [];
  const errors: string[] = [];
  const hook = buildVersion().generateBundle as unknown as (
    this: { emitFile: (file: Emitted) => void; error: (message: string) => never },
    options: object,
    bundle: Record<string, object>,
  ) => void;
  try {
    hook.call(
      {
        emitFile: (file) => files.push(file),
        error: (message) => {
          errors.push(message);
          throw new Error(message);
        },
      },
      {},
      bundle,
    );
  } catch (error) {
    if (errors.length === 0) throw error;
  }
  return { files, errors };
}

const chunk = (name: string, fileName: string, isEntry: boolean): object => ({
  type: 'chunk',
  name,
  fileName,
  isEntry,
});

describe('the version of a build', () => {
  it('is the content hash the entry script is named by', () => {
    expect(versionOfScript('static/index-0123456789abcdef.js')).toBe('0123456789abcdef');
    expect(versionOfScript('/base/static/index-0123456789abcdef.js')).toBe('0123456789abcdef');
    expect(versionOfScript('static/viewer-frame-0123456789abcdef.js')).toBeUndefined();
    expect(versionOfScript('/src/app/main.ts')).toBeUndefined();
  });

  it('is written for the entry of the page, not for a frame’s or a chunk named alike', () => {
    const { files } = written({
      a: chunk('viewer-frame', 'static/viewer-frame-aaaaaaaaaaaaaaa1.js', true),
      b: chunk('index', 'static/index-bbbbbbbbbbbbbbb2.js', false),
      c: chunk('index', 'static/index-0123456789abcdef.js', true),
      d: { type: 'asset', fileName: 'static/index-ccccccccccccccc3.css' },
    });
    expect(files).toEqual([
      { type: 'asset', fileName: VERSION_FILE, source: '{"version":"0123456789abcdef"}\n' },
    ]);
  });

  it('is in a file the server has revalidated on every request', () => {
    expect(hasContentHash(VERSION_FILE.replace('static/', ''))).toBe(false);
  });

  it('is not written by a build without the page (a worker’s), and fails one whose entry has no hash', () => {
    expect(
      written({ a: chunk('pdf-worker', 'static/pdf-worker-aaaaaaaaaaaaaaa1.js', true) }),
    ).toEqual({ files: [], errors: [] });
    const { files, errors } = written({ a: chunk('index', 'static/index.js', true) });
    expect(files).toEqual([]);
    expect(errors).toEqual(['the entry script static/index.js has no content hash in its name']);
  });
});
