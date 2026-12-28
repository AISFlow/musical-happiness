/**
 * Static check: a heavy library stays in the chunks of what draws with it.
 *
 * `LAZY_LIBRARIES` says where each may be imported statically; anywhere else it is loaded
 * with `import()`, or only its types are named (`import type`, which leaves nothing in the
 * bundle). Nor may a library be reached from the boot, a page read signed out or the
 * shell (`BOOT`) along static imports, however many modules lie between: the way there is
 * said. The build finds the same in its chunks (`tools/build/chunk-isolation.ts`), after
 * minutes; here it is read from the imports of the sources, in about a second.
 */
import { existsSync, readFileSync, statSync } from 'node:fs';
import path from 'node:path';

import ts from 'typescript';

import { SESSIONLESS_PAGES } from '../build/chunk-isolation-rules.ts';

import { scriptsOf } from './engines.ts';
import { viewportFiles } from './viewport.ts';

const VIEWERS = ['src/viewer-frame/', 'src/lib/file-viewer/'];
const EDITOR = ['src/lib/editor/', 'src/lib/components/math/'];

/** The heavy libraries, and the folders whose modules may import each statically. */
export const LAZY_LIBRARIES: Readonly<Record<string, readonly string[]>> = {
  '@xyflow/svelte': ['src/lib/features/canvas/'],
  '@dagrejs/dagre': ['src/lib/features/canvas/'],
  'maplibre-gl': ['src/lib/components/vector-map/'],
  pmtiles: ['src/lib/components/vector-map/'],
  mermaid: EDITOR,
  katex: EDITOR,
  'pdfjs-dist': VIEWERS,
  'docx-preview': VIEWERS,
  '@aiden0z/pptx-renderer': VIEWERS,
  '@rhwp/core': [...VIEWERS, 'src/editor-frame/'],
  idb: ['src/lib/offline/'],
};

/** What is loaded before anything is asked for: the boot, every page read signed out, the shell. */
export const BOOT = [
  ...SESSIONLESS_PAGES.map((page) => page.source),
  'src/app/WorkspaceShellHost.svelte',
];

export interface StaticImport {
  specifier: string;
  line: number;
}

/** The library an import names, itself or a file of it (`pdfjs-dist/build/…`). */
function libraryOf(specifier: string): string | undefined {
  return Object.keys(LAZY_LIBRARIES).find(
    (name) => specifier === name || specifier.startsWith(`${name}/`),
  );
}

/** What `source` imports or exports from elsewhere, but what only names types. */
export function staticImports(file: string, source: string): StaticImport[] {
  return scriptsOf(file, source).flatMap(({ text, at }) => {
    const script = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, false, ts.ScriptKind.TS);
    return script.statements.flatMap((statement) => {
      if (!ts.isImportDeclaration(statement) && !ts.isExportDeclaration(statement)) return [];
      const from = statement.moduleSpecifier;
      const typesOnly = ts.isImportDeclaration(statement)
        ? statement.importClause?.phaseModifier === ts.SyntaxKind.TypeKeyword
        : statement.isTypeOnly;
      if (typesOnly || !from || !ts.isStringLiteral(from)) return [];
      const before = source.slice(0, at + statement.getStart(script));
      return [{ specifier: from.text, line: before.split('\n').length }];
    });
  });
}

/**
 * The source under `root` whose code an import of `file` brings along; undefined for a
 * package, a style, and what Vite makes a text or a file of its own of (`?raw`, `?url`,
 * `?worker`). An inline worker's code is in the chunk of what imports it.
 */
function resolve(root: string, file: string, specifier: string): string | undefined {
  const [bare = '', query] = specifier.split('?');
  if (query !== undefined && !/\binline\b/.test(query)) return undefined;
  const local = /^\$lib(?=\/|$)/.test(bare);
  if (!local && !bare.startsWith('.')) return undefined;
  const to = local
    ? bare.replace('$lib', 'src/lib')
    : path.posix.join(path.posix.dirname(file), bare);
  const names = [to, to.replace(/\.js$/, '.ts'), `${to}.js`, `${to}.ts`];
  return [...names, `${to}/index.js`, `${to}/index.ts`].find((candidate) => {
    const found = path.join(root, candidate);
    return /\.(?:ts|js|svelte)$/.test(candidate) && existsSync(found) && statSync(found).isFile();
  });
}

/** Every static import of a heavy library, in `files`, out of the folders it may be in. */
function misplaced(files: readonly string[], read: (file: string) => string): string[] {
  const names = Object.keys(LAZY_LIBRARIES);
  return files.flatMap((file) => {
    const source = read(file);
    if (!names.some((name) => source.includes(name))) return [];
    return staticImports(file, source).flatMap(({ specifier, line }) => {
      const library = libraryOf(specifier);
      const folders = library === undefined ? [] : (LAZY_LIBRARIES[library] ?? []);
      if (library === undefined || folders.some((folder) => file.startsWith(folder))) return [];
      return [
        `${file}:${line}: imports \`${library}\` statically; only ${folders.join(', ')} may: ` +
          'load it with `import()`',
      ];
    });
  });
}

/** Every heavy library the modules of `boot` reach along static imports, by the first way there. */
function reached(root: string, boot: readonly string[], read: (file: string) => string): string[] {
  const problems = new Map<string, string>();
  const ways = new Map<string, string[]>();
  for (const file of boot) {
    if (existsSync(path.join(root, file))) ways.set(file, [file]);
    else problems.set(file, `${file}: is loaded first by \`BOOT\`, and is not there`);
  }
  // A Map is walked in the order it is filled, what is added on the way included.
  for (const [file, way] of ways) {
    for (const { specifier, line } of staticImports(file, read(file))) {
      const library = libraryOf(specifier);
      if (library !== undefined && !problems.has(library)) {
        problems.set(
          library,
          `${file}:${line}: \`${library}\` is loaded with ${way[0] ?? file}: ` +
            `${[...way, library].join(' → ')}; load one of them with \`import()\``,
        );
      }
      const next = resolve(root, file, specifier);
      if (next !== undefined && !ways.has(next)) ways.set(next, [...way, next]);
    }
  }
  return [...problems.values()];
}

export function checkLazyChunks(
  root: string,
  boot: readonly string[] = BOOT,
): { files: string[]; problems: string[] } {
  const files = viewportFiles(root).filter((file) => /\.(?:ts|js|svelte)$/.test(file));
  const texts = new Map<string, string>();
  const read = (file: string): string => {
    const text = texts.get(file) ?? readFileSync(path.join(root, file), 'utf8');
    texts.set(file, text);
    return text;
  };
  return { files, problems: [...misplaced(files, read), ...reached(root, boot, read)] };
}
