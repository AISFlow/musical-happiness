/**
 * Static check: a heavy imperative engine is not kept in deep reactive state.
 *
 * `$state(…)` makes what it holds reactive all the way down where it can, and
 * says so to whoever reads the line. A worker, a map with its WebGL context, a
 * document of pdf.js, the studio of rhwp or an editor is none of that: it is a
 * handle with a lifetime of its own, mounted and destroyed through
 * `createAsyncEngineLifecycle` (`src/lib/logic/async-engine.ts`) and kept, when
 * a template must see it change, in `$state.raw(…)`. The check reads the
 * scripts with TypeScript's parser (a component's found by Svelte's), so that a
 * string, a comment or a declaration over lines is read as the code it is: the
 * type a `$state` is given, the type its variable or field is declared with,
 * and what it is first made of.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

import { parse } from 'svelte/compiler';
import ts from 'typescript';

import { viewportFiles } from './viewport.ts';

/** The engines by the names their handles go by in this app, and what each holds. */
export const ENGINES: readonly { names: readonly string[]; holds: string }[] = [
  { names: ['Worker', 'SharedWorker', 'WorkerClient'], holds: 'a thread' },
  {
    names: ['maplibregl.Map', 'MapLibreMap', 'LoadedMapEngine', 'PMTiles'],
    holds: 'a map and its WebGL context',
  },
  {
    names: ['PDFDocumentProxy', 'PDFPageProxy', 'PDFDocumentLoadingTask'],
    holds: 'a document of pdf.js and its worker',
  },
  { names: ['RhwpHostHandle', 'HwpDocument'], holds: 'the studio of rhwp and its WASM memory' },
  { names: ['Editor', 'TiptapEditor', 'EditorView'], holds: 'an editor and its view' },
  { names: ['ECharts', 'EChartsType'], holds: 'a chart and its canvas' },
  { names: ['Mermaid'], holds: 'the diagram renderer' },
  {
    names: ['WebAssembly.Instance', 'WebAssembly.Module', 'WebAssembly.Memory'],
    holds: 'WASM memory',
  },
  {
    names: ['OffscreenCanvas', 'WebGL2RenderingContext', 'WebGLRenderingContext'],
    holds: 'a drawing context',
  },
];

const NAMES = new Set(ENGINES.flatMap((engine) => engine.names));

const holdsOf = (name: string): string =>
  ENGINES.find((engine) => engine.names.includes(name))?.holds ?? 'an engine';

/** Where a node the parser gave stands in its source, when it says. */
function spanOf(node: object): { start: number; end: number } | undefined {
  if (!('start' in node) || !('end' in node)) return undefined;
  const { start, end } = node;
  return typeof start === 'number' && typeof end === 'number' ? { start, end } : undefined;
}

/** The scripts of `file`, each with where it starts: a module whole, a component's blocks. */
export function scriptsOf(file: string, source: string): { text: string; at: number }[] {
  if (!file.endsWith('.svelte')) return [{ text: source, at: 0 }];
  const { module, instance } = parse(source, { modern: true });
  return [module, instance].flatMap((script) => {
    const span = script ? spanOf(script.content) : undefined;
    return span ? [{ text: source.slice(span.start, span.end), at: span.start }] : [];
  });
}

/** The first engine a type names, in it or in its arguments (`Map<string, Editor>`). */
function engineOfType(type: ts.Node | undefined, script: ts.SourceFile): string | undefined {
  if (!type) return undefined;
  if (ts.isTypeReferenceNode(type)) {
    const name = type.typeName.getText(script);
    if (NAMES.has(name)) return name;
  }
  return ts.forEachChild(type, (child) => engineOfType(child, script));
}

/**
 * What the first value is made of, under the parentheses, `as`, `satisfies` and `!`
 * around it, and the engine a type given there names (`undefined as Worker | undefined`).
 */
function engineOfValue(
  value: ts.Expression | undefined,
  script: ts.SourceFile,
): string | undefined {
  let made = value;
  while (
    made &&
    (ts.isParenthesizedExpression(made) ||
      ts.isAsExpression(made) ||
      ts.isSatisfiesExpression(made) ||
      ts.isTypeAssertionExpression(made) ||
      ts.isNonNullExpression(made))
  ) {
    const given = 'type' in made ? engineOfType(made.type, script) : undefined;
    if (given) return given;
    made = made.expression;
  }
  if (!made || !ts.isNewExpression(made)) return undefined;
  const name = made.expression.getText(script);
  return NAMES.has(name) ? name : undefined;
}

/** The engine a `$state(…)` call holds: by its type, its declaration's, or what makes it. */
function engineOf(call: ts.CallExpression, script: ts.SourceFile): string | undefined {
  const declared =
    (ts.isVariableDeclaration(call.parent) || ts.isPropertyDeclaration(call.parent)) &&
    call.parent.initializer === call
      ? call.parent.type
      : undefined;
  return (
    call.typeArguments?.map((type) => engineOfType(type, script)).find(Boolean) ??
    engineOfType(declared, script) ??
    engineOfValue(call.arguments[0], script)
  );
}

/** The engines `source` keeps in `$state`, one line each: `file:line: what`. */
export function findEngineState(file: string, source: string): string[] {
  if (!source.includes('$state')) return [];
  const found: string[] = [];
  for (const { text, at } of scriptsOf(file, source)) {
    const script = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
    const visit = (node: ts.Node): void => {
      // `$state(` itself: `$state.raw(` and `$state.snapshot(` are other calls.
      if (
        ts.isCallExpression(node) &&
        ts.isIdentifier(node.expression) &&
        node.expression.text === '$state'
      ) {
        const name = engineOf(node, script);
        if (name) {
          const line = source.slice(0, at + node.getStart(script)).split('\n').length;
          found.push(
            `${file}:${line}: \`$state\` holds \`${name}\` (${holdsOf(name)}); keep it in \`$state.raw\``,
          );
        }
      }
      ts.forEachChild(node, visit);
    };
    visit(script);
  }
  return found;
}

/** Every file of runes under `root`, and the engines found in deep state in them. */
export function checkEngines(root: string): { files: string[]; problems: string[] } {
  const files = viewportFiles(root).filter((file) => /\.svelte(?:\.ts)?$/.test(file));
  const problems = files.flatMap((file) =>
    findEngineState(file, readFileSync(path.join(root, file), 'utf8')),
  );
  return { files, problems };
}
