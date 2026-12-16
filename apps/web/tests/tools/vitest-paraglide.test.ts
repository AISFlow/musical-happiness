/**
 * Vitest-only Paraglide barrel bundler (`tools/build/vitest-paraglide.ts`):
 * collapses `messages/_index.js` into one module with full export parity,
 * preserves literal text and ESM star-export ambiguity semantics on colliding
 * leaves, registers watch dependencies, and invalidates both `fsModuleCache`
 * and the in-memory cache when generated leaf files change.
 */
import { spawnSync } from 'node:child_process';
import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

import { afterEach, describe, expect, it } from 'vitest';

import {
  bundleParaglideIndex,
  paraglideMessagesDigest,
  vitestParaglideMessages,
} from '../../tools/build/vitest-paraglide.ts';
import { m } from '../../src/lib/i18n/paraglide/messages.js';
import { setLocale } from '../../src/lib/i18n/paraglide/runtime.js';

import { WEB_ROOT } from './link-pages.ts';

const EXPORTED_KEY = /^export\s+(?:const\s+(\w+)|\{\s*\w+\s+as\s+"([^"]+)"\s*\})/gm;

describe('vitestParaglideMessages', () => {
  const dirs: string[] = [];

  afterEach(() => {
    void setLocale('en', { reload: false });
    while (dirs.length > 0) {
      const dir = dirs.pop();
      if (dir) rmSync(dir, { recursive: true, force: true });
    }
  });

  const tempDir = (prefix: string): string => {
    const dir = mkdtempSync(path.join(tmpdir(), prefix));
    dirs.push(dir);
    return dir;
  };

  it('inlines every generated message file in the repo with exact export parity', () => {
    const messagesDir = path.join(WEB_ROOT, 'src/lib/i18n/paraglide/messages');
    const bundled = bundleParaglideIndex(messagesDir);

    // Every generated file should inline cleanly with zero `export * from` fallbacks.
    expect(bundled).not.toMatch(/^export\s+\*\s+from\b/m);
    expect(bundled).toMatch(
      /^import \{ experimentalStaticLocale, getLocale \} from '\.\.\/runtime\.js';/,
    );

    const diskKeys = new Set<string>();
    for (const name of readdirSync(messagesDir)) {
      if (!name.endsWith('.js') || name === '_index.js') continue;
      const text = readFileSync(path.join(messagesDir, name), 'utf8');
      for (const [, own, alias] of text.matchAll(EXPORTED_KEY)) {
        const key = own ?? alias;
        if (key) diskKeys.add(key);
      }
    }

    const runtimeKeys = new Set(Object.keys(m));
    expect(runtimeKeys.size).toBe(diskKeys.size);
    expect(runtimeKeys).toEqual(diskKeys);

    // Dotted and camelCase aliased keys execute identically in both locales.
    void setLocale('en', { reload: false });
    expect(m['BoardComponent.add-a-group']()).toBe('+ Add a group');
    void setLocale('ko', { reload: false });
    expect(m['BoardComponent.add-a-group']()).toBe('+ 그룹 추가');
  });

  it('preserves comment-like text inside string literals and keeps colliding or non-standard leaves as export *', () => {
    const dir = tempDir('vitest-paraglide-');
    writeFileSync(
      path.join(dir, '_index.js'),
      [
        '/* eslint-disable */',
        "export * from './simple.js'",
        "export * from './plain.js'",
        "export * from './comment_text.js'",
        "export * from './other_import.js'",
        "export * from './dup_decl.js'",
      ].join('\n'),
    );
    writeFileSync(
      path.join(dir, 'simple.js'),
      [
        '/* eslint-disable */',
        "import { getLocale } from '../runtime.js';",
        'export const simple = () => getLocale();',
      ].join('\n'),
    );
    writeFileSync(
      path.join(dir, 'plain.js'),
      [
        '/* eslint-disable */',
        "import { getLocale, experimentalStaticLocale } from '../runtime.js';",
        '/** @param {{}} inputs */',
        'export const plain = /** @type {any} */ ((inputs = {}, options = {}) => {',
        '  void inputs;',
        '  const locale = experimentalStaticLocale ?? options.locale ?? getLocale();',
        '  return /** @type {LocalizedString} */ (locale === "ko" ? "안녕" : "Hello");',
        '});',
      ].join('\n'),
    );
    writeFileSync(
      path.join(dir, 'comment_text.js'),
      [
        "import { getLocale } from '../runtime.js';",
        'const comment_text = /** @type {any} */ (() => {',
        '  void getLocale();',
        '  return /** @type {LocalizedString} */ ("use /* block */ and /** @type {LocalizedString} */ here");',
        '});',
        'export { comment_text as "Comment.text" }',
      ].join('\n'),
    );
    writeFileSync(
      path.join(dir, 'other_import.js'),
      ["import { helper } from './helper.js';", 'export const other = () => helper();'].join('\n'),
    );
    writeFileSync(
      path.join(dir, 'dup_decl.js'),
      [
        "import { getLocale } from '../runtime.js';",
        'export const plain = () => getLocale();',
      ].join('\n'),
    );

    const bundled = bundleParaglideIndex(dir);
    expect(bundled).toContain('export const simple = () => getLocale();');
    expect(bundled).toContain('"use /* block */ and /** @type {LocalizedString} */ here"');
    expect(bundled).toContain('export { comment_text as "Comment.text" }');
    expect(bundled).not.toContain("export * from './simple.js'");
    expect(bundled).not.toContain("export * from './comment_text.js'");
    expect(bundled).toContain("export * from './other_import.js'");
    // Both colliding leaves must stay `export * from` so ESM ambiguity resolution is unchanged.
    expect(bundled).toContain("export * from './plain.js'");
    expect(bundled).toContain("export * from './dup_decl.js'");
  });

  const compareNodeEsmNamespace = (
    messagesDir: string,
  ): {
    bundledCode: string;
    original: { keys: string[]; values: Record<string, string> };
    bundled: { keys: string[]; values: Record<string, string> };
  } => {
    const bundledCode = bundleParaglideIndex(messagesDir);
    const bundledPath = path.join(messagesDir, '_bundled.js');
    writeFileSync(bundledPath, bundledCode);

    // Evaluate under Node's real ESM loader (Vitest's SSR runner rewrites `export *`).
    const probe = [
      'const [origUrl, bundledUrl] = process.argv.slice(1);',
      'const inspect = async (url) => {',
      '  const ns = await import(url);',
      '  const keys = Object.keys(ns).sort();',
      '  return { keys, values: Object.fromEntries(keys.map((k) => [k, ns[k]()])) };',
      '};',
      'const [original, bundled] = await Promise.all([inspect(origUrl), inspect(bundledUrl)]);',
      'console.log(JSON.stringify({ original, bundled }));',
    ].join('\n');
    const result = spawnSync(
      process.execPath,
      [
        '--input-type=module',
        '-e',
        probe,
        pathToFileURL(path.join(messagesDir, '_index.js')).href,
        pathToFileURL(bundledPath).href,
      ],
      { encoding: 'utf8', timeout: 15_000 },
    );
    expect(result.error).toBeUndefined();
    expect(result.status, result.stderr).toBe(0);
    const parsed = JSON.parse(result.stdout) as {
      original: { keys: string[]; values: Record<string, string> };
      bundled: { keys: string[]; values: Record<string, string> };
    };
    return { bundledCode, ...parsed };
  };

  it('preserves exact ESM namespace resolution when leaves export colliding identifiers, aliases, or multi-binding declarations', () => {
    const root = tempDir('vitest-paraglide-esm-');
    const messagesDir = path.join(root, 'messages');
    mkdirSync(messagesDir, { recursive: true });

    writeFileSync(path.join(root, 'package.json'), '{"type":"module"}\n');
    writeFileSync(path.join(root, 'runtime.js'), "export const getLocale = () => 'en';\n");
    writeFileSync(
      path.join(messagesDir, 'helper.js'),
      "export const helper = () => 'from-helper';\n",
    );
    writeFileSync(
      path.join(messagesDir, '_index.js'),
      [
        "export * from './unique.js'",
        "export * from './clash_a.js'",
        "export * from './clash_b.js'",
        "export * from './alias_a.js'",
        "export * from './alias_b.js'",
        "export * from './fallback_clash_a.js'",
        "export * from './fallback_clash_b.js'",
      ].join('\n'),
    );
    writeFileSync(
      path.join(messagesDir, 'unique.js'),
      "import { getLocale } from '../runtime.js';\nexport const unique = () => `u:${getLocale()}`;\n",
    );
    writeFileSync(
      path.join(messagesDir, 'clash_a.js'),
      [
        "import { getLocale } from '../runtime.js';",
        'export const shared = () => `a:${getLocale()}`;',
        "export const onlyA = () => 'from-a';",
      ].join('\n'),
    );
    writeFileSync(
      path.join(messagesDir, 'clash_b.js'),
      [
        "import { getLocale } from '../runtime.js';",
        'export const shared = () => `b:${getLocale()}`;',
        "export const onlyB = () => 'from-b';",
      ].join('\n'),
    );
    writeFileSync(
      path.join(messagesDir, 'alias_a.js'),
      [
        "import { getLocale } from '../runtime.js';",
        'const alias_a = () => `aa:${getLocale()}`;',
        'export { alias_a as "Clash.key" };',
      ].join('\n'),
    );
    writeFileSync(
      path.join(messagesDir, 'alias_b.js'),
      [
        "import { getLocale } from '../runtime.js';",
        'const alias_b = () => `bb:${getLocale()}`;',
        'export { alias_b as "Clash.key" };',
      ].join('\n'),
    );
    writeFileSync(
      path.join(messagesDir, 'fallback_clash_a.js'),
      "import { getLocale } from '../runtime.js';\nexport const fallbackClash = () => getLocale();\n",
    );
    writeFileSync(
      path.join(messagesDir, 'fallback_clash_b.js'),
      [
        "import { helper } from './helper.js';",
        'export const fallbackClash = () => helper();',
        'export const onlyFallback = () => helper();',
      ].join('\n'),
    );

    const parsed = compareNodeEsmNamespace(messagesDir);
    expect(parsed.bundledCode).not.toContain("export * from './unique.js'");

    const expectedKeys = ['onlyA', 'onlyB', 'onlyFallback', 'unique'];
    expect(parsed.original.keys).toEqual(expectedKeys);
    expect(parsed.bundled.keys).toEqual(expectedKeys);
    expect(parsed.bundled.values).toEqual(parsed.original.values);

    // Multi-binding and destructuring fallback leaves must be treated as opaque so
    // an inlined leaf exporting `shared` never shadows a colliding binding from `export *`.
    for (const [label, importLine, fallbackBody] of [
      [
        'multi-binding',
        "import { helper } from './helper.js';",
        "export const unique = helper, shared = () => 'b';",
      ],
      [
        'multiline-multi-binding',
        "import { helper } from './helper.js';",
        "export const unique = (\n  helper\n), shared = () => 'b';",
      ],
      [
        'runtime-multi-binding',
        "import { getLocale } from '../runtime.js';",
        "export const unique = () => getLocale(), shared = () => 'b';",
      ],
      [
        'object-destructuring',
        "import { helper } from './helper.js';",
        "export const { unique, shared } = { unique: helper, shared: () => 'b' };",
      ],
      [
        'array-destructuring',
        "import { helper } from './helper.js';",
        "export const [unique, shared] = [helper, () => 'b'];",
      ],
    ] as const) {
      const subRoot = tempDir(`vitest-paraglide-${label}-`);
      const subDir = path.join(subRoot, 'messages');
      mkdirSync(subDir, { recursive: true });
      writeFileSync(path.join(subRoot, 'package.json'), '{"type":"module"}\n');
      writeFileSync(path.join(subRoot, 'runtime.js'), "export const getLocale = () => 'en';\n");
      writeFileSync(path.join(subDir, 'helper.js'), "export const helper = () => 'from-helper';\n");
      writeFileSync(
        path.join(subDir, '_index.js'),
        "export * from './inlined_shared.js'\nexport * from './fallback_multi.js'\n",
      );
      writeFileSync(
        path.join(subDir, 'inlined_shared.js'),
        "import { getLocale } from '../runtime.js';\nexport const shared = () => `a:${getLocale()}`;\n",
      );
      writeFileSync(path.join(subDir, 'fallback_multi.js'), `${importLine}\n${fallbackBody}\n`);

      const comparison = compareNodeEsmNamespace(subDir);
      expect(comparison.bundledCode, label).toContain("export * from './inlined_shared.js'");
      expect(comparison.original.keys, label).toEqual(['unique']);
      expect(comparison.bundled.keys, label).toEqual(['unique']);
      expect(comparison.bundled.values, label).toEqual(comparison.original.values);
    }
  });

  it('invalidates both fsModuleCache key and in-memory load cache on value-only leaf regeneration', () => {
    const root = tempDir('vitest-paraglide-digest-');
    const messagesDir = path.join(root, 'src/lib/i18n/paraglide/messages');
    expect(paraglideMessagesDigest(messagesDir)).toBe(false);

    // Simulate a user who edited source JSON before regenerating generated leaf files.
    mkdirSync(path.join(root, 'messages'), { recursive: true });
    writeFileSync(path.join(root, 'messages/en.json'), '{"hello":"Hello v2"}\n');

    mkdirSync(messagesDir, { recursive: true });
    const indexPath = path.join(messagesDir, '_index.js');
    const helloPath = path.join(messagesDir, 'hello.js');
    const fallbackPath = path.join(messagesDir, 'other_import.js');
    writeFileSync(indexPath, "export * from './hello.js'\nexport * from './other_import.js'\n");
    writeFileSync(
      helloPath,
      "import { getLocale } from '../runtime.js';\nexport const hello = () => `${getLocale()}:Hello v1`;\n",
    );
    writeFileSync(
      fallbackPath,
      "import { helper } from './helper.js';\nexport const other = () => helper();\n",
    );

    const indexBytesBefore = readFileSync(indexPath, 'utf8');
    const indexMtimeBefore = statSync(indexPath).mtimeMs;

    const firstDigest = paraglideMessagesDigest(messagesDir);
    expect(firstDigest).toMatch(/^[0-9a-f]{64}$/);
    expect(paraglideMessagesDigest(messagesDir)).toBe(firstDigest);

    const plugin = vitestParaglideMessages(root);
    const load = typeof plugin.load === 'function' ? plugin.load : plugin.load?.handler;
    if (!load) throw new Error('expected load hook');
    const configureVitest =
      typeof plugin.configureVitest === 'function'
        ? plugin.configureVitest
        : (plugin.configureVitest as { handler?: (ctx: unknown) => void } | undefined)?.handler;
    if (!configureVitest) throw new Error('expected configureVitest hook');

    type KeyGen = (ctx: { id: string }) => string | false | null | undefined;
    let generator: KeyGen | undefined;
    configureVitest({
      defineCacheKeyGenerator(cb: KeyGen) {
        generator = cb;
      },
    } as never);

    expect(generator?.({ id: helloPath })).toBeUndefined();
    expect(generator?.({ id: `${indexPath}?raw` })).toBeUndefined();
    expect(generator?.({ id: indexPath })).toBe(firstDigest);

    const watched: string[] = [];
    const loadAt = (id: string): { code: string } | undefined => {
      watched.length = 0;
      const ctx = {
        addWatchFile(file: string) {
          watched.push(file);
        },
      };
      return load.call(ctx as never, id, { rawId: id, attributes: {} }) as
        { code: string } | undefined;
    };

    expect(loadAt(`${indexPath}?raw`)).toBeUndefined();
    expect(loadAt(helloPath)).toBeUndefined();

    const firstLoad = loadAt(indexPath);
    expect(firstLoad?.code).toContain('Hello v1');
    expect(watched).toEqual([helloPath]);

    // Repeat load with no changes: still registers watched leaf files.
    const cachedLoad = loadAt(indexPath);
    expect(cachedLoad?.code).toBe(firstLoad?.code);
    expect(watched).toEqual([helloPath]);

    // Regenerate only the leaf value; `_index.js` bytes & mtime and `messages/en.json` stay untouched.
    writeFileSync(
      helloPath,
      "import { getLocale } from '../runtime.js';\nexport const hello = () => `${getLocale()}:Hello v2`;\n",
    );
    expect(readFileSync(indexPath, 'utf8')).toBe(indexBytesBefore);
    expect(statSync(indexPath).mtimeMs).toBe(indexMtimeBefore);

    const secondDigest = paraglideMessagesDigest(messagesDir);
    expect(secondDigest).toMatch(/^[0-9a-f]{64}$/);
    expect(secondDigest).not.toBe(firstDigest);
    expect(generator?.({ id: indexPath })).toBe(secondDigest);

    const secondLoad = loadAt(indexPath);
    expect(secondLoad?.code).toContain('Hello v2');
    expect(secondLoad?.code).not.toContain('Hello v1');
    expect(watched).toEqual([helloPath]);

    // Missing leaf disables fsModuleCache rather than caching a broken barrel.
    rmSync(helloPath);
    expect(paraglideMessagesDigest(messagesDir)).toBe(false);
    expect(generator?.({ id: indexPath })).toBe(false);
  });

  it('opts out of fsModuleCache in watch mode and shares the identical snapshot between key generator and load in non-watch mode', () => {
    const root = tempDir('vitest-paraglide-watch-and-snapshot-');
    const messagesDir = path.join(root, 'src/lib/i18n/paraglide/messages');
    mkdirSync(messagesDir, { recursive: true });
    const indexPath = path.join(messagesDir, '_index.js');
    const helloPath = path.join(messagesDir, 'hello.js');
    writeFileSync(indexPath, "export * from './hello.js'\n");
    writeFileSync(
      helloPath,
      "import { getLocale } from '../runtime.js';\nexport const hello = () => `${getLocale()}:Hello v1`;\n",
    );

    type KeyGen = (ctx: { environment?: object; id: string }) => string | false | null | undefined;
    const attach = (watch: boolean) => {
      const plugin = vitestParaglideMessages(root);
      const load = typeof plugin.load === 'function' ? plugin.load : plugin.load?.handler;
      if (!load) throw new Error('expected load hook');
      const configureVitest =
        typeof plugin.configureVitest === 'function'
          ? plugin.configureVitest
          : (plugin.configureVitest as { handler?: (ctx: unknown) => void } | undefined)?.handler;
      if (!configureVitest) throw new Error('expected configureVitest hook');

      let generator: KeyGen | undefined;
      configureVitest({
        vitest: { config: { watch } },
        defineCacheKeyGenerator(cb: KeyGen) {
          generator = cb;
        },
      } as never);
      if (!generator) throw new Error('expected cache key generator');

      const loadAt = (id: string, environment?: object): { code: string } | undefined => {
        const ctx = {
          environment,
          addWatchFile() {
            // noop
          },
        };
        return load.call(ctx as never, id, { rawId: id, attributes: {} }) as
          { code: string } | undefined;
      };
      return { generator, loadAt };
    };

    // (a) Watch mode must always return `false` for `_index.js` so watch reruns bypass fsModuleCache.
    const watchRun = attach(true);
    expect(watchRun.generator({ id: helloPath })).toBeUndefined();
    expect(watchRun.generator({ id: `${indexPath}?raw` })).toBeUndefined();
    expect(watchRun.generator({ id: indexPath })).toBe(false);
    expect(watchRun.loadAt(indexPath)?.code).toContain('Hello v1');

    // (b) Non-watch runs capture the snapshot in defineCacheKeyGenerator and reuse that exact
    // snapshot in load(), even if a leaf changes on disk between the two hooks or across environments.
    const nonWatchRun = attach(false);
    const envA = { name: 'logic' };
    const envB = { name: 'ui' };
    const v1Digest = paraglideMessagesDigest(messagesDir);
    expect(nonWatchRun.generator({ environment: envA, id: indexPath })).toBe(v1Digest);

    // Mutate the leaf on disk AFTER envA generated its key but BEFORE envA calls load().
    writeFileSync(
      helloPath,
      "import { getLocale } from '../runtime.js';\nexport const hello = () => `${getLocale()}:Hello v2`;\n",
    );
    const v2Digest = paraglideMessagesDigest(messagesDir);
    expect(v2Digest).not.toBe(v1Digest);
    expect(nonWatchRun.generator({ environment: envB, id: indexPath })).toBe(v2Digest);

    // envA's load() consumes the v1 snapshot matching v1Digest; envB's load() consumes v2 matching v2Digest.
    const loadA = nonWatchRun.loadAt(indexPath, envA);
    expect(loadA?.code).toContain('Hello v1');
    expect(loadA?.code).not.toContain('Hello v2');

    const loadB = nonWatchRun.loadAt(indexPath, envB);
    expect(loadB?.code).toContain('Hello v2');
    expect(loadB?.code).not.toContain('Hello v1');

    // Once consumed, a direct load() without defineCacheKeyGenerator falls back to live disk reads.
    const directLoadA = nonWatchRun.loadAt(indexPath, envA);
    expect(directLoadA?.code).toContain('Hello v2');

    // Watch mode still returns `false` and loads the updated leaf cleanly.
    expect(watchRun.generator({ id: indexPath })).toBe(false);
    expect(watchRun.loadAt(indexPath)?.code).toContain('Hello v2');
  });
});
