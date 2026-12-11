/** The engine gate (`tools/lint/engines.ts`): what it refuses in `$state`, and what it leaves. */
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { checkEngines, ENGINES, findEngineState } from '../../tools/lint/engines.ts';

const ROOT = path.resolve(import.meta.dirname, '../..');
const named = (source: string): string[] =>
  findEngineState('src/a.svelte', source).map((one) => one.split('`')[3] ?? '');

describe('an engine in deep reactive state', () => {
  it('is refused by the type the state is given, by the type it is declared with, and by what makes it', () => {
    const source = [
      'let map = $state<maplibregl.Map | undefined>(undefined);',
      'let host: RhwpHostHandle | undefined = $state();',
      'let worker = $state(new Worker(url));',
      '  #client: WorkerClient | undefined = $state(undefined);',
      'let editors = $state<Map<string, TiptapEditor>>(new Map());',
      'const pdf = $state<PDFDocumentProxy | null>(null);',
    ].join('\n');
    expect(named(source)).toEqual([
      'maplibregl.Map',
      'RhwpHostHandle',
      'Worker',
      'WorkerClient',
      'TiptapEditor',
      'PDFDocumentProxy',
    ]);
    expect(findEngineState('src/a.svelte', source)[2]).toBe(
      'src/a.svelte:3: `$state` holds `Worker` (a thread); keep it in `$state.raw`',
    );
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
      ' * `$state<Editor>()` would say the editor is reactive all the way down',
      'const copy = $state.snapshot(editorState);',
    ].join('\n');
    expect(findEngineState('src/a.svelte', source)).toEqual([]);
  });

  it('is nowhere in the app, and every engine says what it holds', () => {
    for (const engine of ENGINES) expect(engine.holds).not.toBe('');
    const { files, problems } = checkEngines(ROOT);
    expect(problems).toEqual([]);
    expect(files.length).toBeGreaterThan(500);
    expect(files.every((file) => /\.svelte(\.ts)?$/.test(file))).toBe(true);
  });
});
