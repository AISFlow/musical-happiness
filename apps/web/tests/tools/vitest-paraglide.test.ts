/**
 * Vitest-only Paraglide barrel bundler (`tools/build/vitest-paraglide.ts`):
 * collapses `messages/_index.js` into one module with full export parity,
 * preserves literal text, falls back on non-standard files, and invalidates
 * Vitest's persistent `fsModuleCache` when source translations change.
 */
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { afterEach, describe, expect, it } from 'vitest';

import {
  bundleParaglideIndex,
  paraglideSourceDigest,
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

  it('preserves comment-like text inside string literals and falls back on non-standard files', () => {
    const dir = tempDir('vitest-paraglide-');
    writeFileSync(
      path.join(dir, '_index.js'),
      [
        '/* eslint-disable */',
        "export * from './plain.js'",
        "export * from './comment_text.js'",
        "export * from './other_import.js'",
        "export * from './dup_decl.js'",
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
    expect(bundled).toContain('"use /* block */ and /** @type {LocalizedString} */ here"');
    expect(bundled).toContain('export { comment_text as "Comment.text" }');
    expect(bundled).toContain("export * from './other_import.js'");
    expect(bundled).toContain("export * from './dup_decl.js'");
    expect(bundled).not.toContain("export * from './plain.js'");
    expect(bundled).not.toContain("export * from './comment_text.js'");
  });

  it('hashes source message JSONs and invalidates when translations change', () => {
    const root = tempDir('vitest-paraglide-digest-');
    expect(paraglideSourceDigest(root)).toBe(false);

    mkdirSync(path.join(root, 'messages'), { recursive: true });
    mkdirSync(path.join(root, 'project.inlang'), { recursive: true });
    writeFileSync(path.join(root, 'messages/en.json'), '{"hello":"Hello"}\n');
    writeFileSync(path.join(root, 'messages/ko.json'), '{"hello":"안녕"}\n');
    writeFileSync(path.join(root, 'project.inlang/settings.json'), '{"baseLocale":"en"}\n');

    const first = paraglideSourceDigest(root);
    expect(first).toMatch(/^[0-9a-f]{64}$/);
    expect(paraglideSourceDigest(root)).toBe(first);

    writeFileSync(path.join(root, 'messages/ko.json'), '{"hello":"안녕하세요"}\n');
    const second = paraglideSourceDigest(root);
    expect(second).toMatch(/^[0-9a-f]{64}$/);
    expect(second).not.toBe(first);

    // Plugin only intercepts the bare `_index.js` path and wires cache key invalidation.
    const messagesDir = path.join(root, 'src/lib/i18n/paraglide/messages');
    mkdirSync(messagesDir, { recursive: true });
    const indexPath = path.join(messagesDir, '_index.js');
    writeFileSync(indexPath, "export * from './hello.js'\n");
    writeFileSync(
      path.join(messagesDir, 'hello.js'),
      "import { getLocale } from '../runtime.js';\nexport const hello = () => getLocale();\n",
    );

    const plugin = vitestParaglideMessages(root);
    const load = typeof plugin.load === 'function' ? plugin.load : plugin.load?.handler;
    if (!load) throw new Error('expected load hook');
    const loadAt = (id: string): unknown =>
      load.call({} as never, id, { rawId: id, attributes: {} });
    expect(loadAt(`${indexPath}?raw`)).toBeUndefined();
    expect(loadAt(path.join(messagesDir, 'hello.js'))).toBeUndefined();
    const loaded = loadAt(indexPath) as { code: string } | undefined;
    expect(loaded?.code).toContain('export const hello = () => getLocale();');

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
    expect(generator?.({ id: path.join(messagesDir, 'hello.js') })).toBeUndefined();
    expect(generator?.({ id: `${indexPath}?raw` })).toBeUndefined();
    expect(generator?.({ id: indexPath })).toBe(second);
  });
});
