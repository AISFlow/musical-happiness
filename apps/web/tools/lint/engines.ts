/**
 * Static check: a heavy imperative engine is not kept in deep reactive state.
 *
 * `$state(…)` makes what it holds reactive all the way down where it can, and
 * says so to whoever reads the line. A worker, a map with its WebGL context, a
 * document of pdf.js, the studio of rhwp or an editor is none of that: it is a
 * handle with a lifetime of its own, mounted and destroyed through
 * `createAsyncEngineLifecycle` (`src/lib/logic/async-engine.ts`) and kept, when
 * a template must see it change, in `$state.raw(…)`. The check reads the type a
 * `$state` is given and what it is first made of; it runs in a blink, on text.
 */
import { readFileSync } from 'node:fs';
import path from 'node:path';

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

/** A name as a pattern that matches it and nothing else: every character a pattern reads otherwise, the backslash too. */
const escaped = (name: string): string => name.replace(/[\\^$.*+?()[\]{}|]/g, '\\$&');
const NAMES = ENGINES.flatMap((engine) => engine.names)
  .map(escaped)
  .join('|');
/** An engine's name standing as a whole one: not `EditorReviewMode`, not `other.Worker`. */
const NAMED = new RegExp(`(?<![\\w$.])(?:${NAMES})(?![\\w$])`);
/** `$state(`, with the type it is given; `$state.raw(` and `$state.snapshot(` are other calls. */
const STATE = /\$state(?:<((?:[^<>()]|<[^<>]*>)*)>)?\(/g;
/** The type a declaration gives the variable or field the state is assigned to. */
const ANNOTATION = /:\s*([^=;]+?)\s*=\s*$/;
/** What a state is first made of, where that is an engine constructed in place. */
const CONSTRUCTED = new RegExp(`^\\s*new\\s+((?:${NAMES}))(?![\\w$])`);

const holdsOf = (name: string): string =>
  ENGINES.find((engine) => engine.names.includes(name))?.holds ?? 'an engine';

/** The engines `source` keeps in `$state`, one line each: `file:line: what`. */
export function findEngineState(file: string, source: string): string[] {
  const found: string[] = [];
  for (const match of source.matchAll(STATE)) {
    const before = source.slice(source.lastIndexOf('\n', match.index) + 1, match.index);
    if (/^\s*(?:\/\/|\/?\*)/.test(before)) continue;
    const after = source.slice(match.index + match[0].length, match.index + match[0].length + 80);
    const name =
      NAMED.exec(match[1] ?? '')?.[0] ??
      NAMED.exec(ANNOTATION.exec(before)?.[1] ?? '')?.[0] ??
      CONSTRUCTED.exec(after)?.[1];
    if (!name) continue;
    const line = source.slice(0, match.index).split('\n').length;
    found.push(
      `${file}:${line}: \`$state\` holds \`${name}\` (${holdsOf(name)}); keep it in \`$state.raw\``,
    );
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
