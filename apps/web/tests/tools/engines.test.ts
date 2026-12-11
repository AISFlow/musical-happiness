/** The engine gate (`tools/lint/engines.ts`): what it refuses in `$state`, and what it leaves. */
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { checkEngines, ENGINES, findEngineState } from '../../tools/lint/engines.ts';

const ROOT = path.resolve(import.meta.dirname, '../..');
const named = (source: string, file = 'src/a.svelte.ts'): string[] =>
  findEngineState(file, source).map((one) => one.split('`')[3] ?? '');

describe('an engine in deep reactive state', () => {
  it('is refused by the type the state is given, by the type it is declared with, and by what makes it', () => {
    const source = [
      'let map = $state<maplibregl.Map | undefined>(undefined);',
      'let host: RhwpHostHandle | undefined = $state();',
      'let worker = $state(new Worker(url));',
      'class Host {',
      '  #client: WorkerClient | undefined = $state(undefined);',
      '}',
      'let editors = $state<Map<string, TiptapEditor>>(new Map());',
      'const pdf = $state<PDFDocumentProxy | null>(null);',
      'let worker: Worker |',
      '  undefined = $state(undefined);',
      'let held: Record<string, { w: Worker }> = $state({});',
      'let cast = $state(new Worker(url) as Worker);',
      'let checked = $state((new WorkerClient(url)) satisfies WorkerClient);',
      'let given = $state(undefined as maplibregl.Map | undefined);',
    ].join('\n');
    expect(named(source)).toEqual([
      'maplibregl.Map',
      'RhwpHostHandle',
      'Worker',
      'WorkerClient',
      'TiptapEditor',
      'PDFDocumentProxy',
      'Worker',
      'Worker',
      'Worker',
      'WorkerClient',
      'maplibregl.Map',
    ]);
    expect(findEngineState('src/a.svelte.ts', source)[2]).toBe(
      'src/a.svelte.ts:3: `$state` holds `Worker` (a thread); keep it in `$state.raw`',
    );
    // A declaration over lines is told at the line of its `$state`.
    expect(findEngineState('src/a.svelte.ts', source)[6]).toMatch(/^src\/a\.svelte\.ts:10: /);
  });

  it('is read in the scripts of a component, and nowhere else in it', () => {
    const component = [
      '<script module lang="ts">',
      '  export const shared = $state<Worker | undefined>(undefined);',
      '</script>',
      '',
      '<script lang="ts">',
      '  let note = "Don\'t";',
      '  let host: RhwpHostHandle | undefined = $state();',
      '</script>',
      '',
      "<p>Don't keep $state(new Worker(url)) here, {note}</p>",
    ].join('\n');
    expect(findEngineState('src/a.svelte', component)).toEqual([
      'src/a.svelte:2: `$state` holds `Worker` (a thread); keep it in `$state.raw`',
      'src/a.svelte:7: `$state` holds `RhwpHostHandle` (the studio of rhwp and its WASM memory); keep it in `$state.raw`',
    ]);
  });

  it('is not refused in `$state.raw`, nor is what only resembles one', () => {
    const source = [
      'let map = $state.raw<maplibregl.Map | undefined>(undefined);',
      'let worker = $state.raw(new Worker(url));',
      'let mode = $state<EditorReviewMode>("off");',
      'let kinds = $state<Map<string, ChartKind>>(new Map());',
      'let busy = $state(false); const worker = new Worker(url);',
      'let name: string = $state(other.Worker.name);',
      '// let worker = $state(new Worker(url));',
      '/** `$state<Editor>()` would say the editor is reactive all the way down */',
      'const copy = $state.snapshot(editorState);',
      "export const help = '$state(new Worker(url))';",
      'let ready = $state(false); // $state(new Worker(url))',
      'const told = `$state(new Worker(url))`; /* $state<Editor>() */',
      'function open(editor: Editor) {',
      '  let opened = $state(0);',
      '}',
      'let raw: Worker |',
      '  undefined = $state.raw(undefined);',
    ].join('\n');
    expect(findEngineState('src/a.svelte.ts', source)).toEqual([]);
  });

  it('is nowhere in the app, and every engine says what it holds', () => {
    for (const engine of ENGINES) expect(engine.holds).not.toBe('');
    const { files, problems } = checkEngines(ROOT);
    expect(problems).toEqual([]);
    expect(files.length).toBeGreaterThan(500);
    expect(files.every((file) => /\.svelte(\.ts)?$/.test(file))).toBe(true);
  });
});
