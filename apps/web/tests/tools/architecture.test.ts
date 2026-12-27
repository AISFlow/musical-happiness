/** What the sources may import and read (`wire-boundary.ts`, `lazy-chunks.ts` of `tools/lint`). */
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { checkLazyChunks, staticImports } from '../../tools/lint/lazy-chunks.ts';
import { checkWireBoundary } from '../../tools/lint/wire-boundary.ts';

let root = '';
beforeEach(() => {
  root = mkdtempSync(path.join(tmpdir(), 'fvoci-architecture-'));
});
afterEach(() => {
  rmSync(root, { recursive: true, force: true });
});
function write(files: Record<string, string>): void {
  for (const [name, text] of Object.entries(files)) {
    mkdirSync(path.dirname(path.join(root, name)), { recursive: true });
    writeFileSync(path.join(root, name), text);
  }
}
/** Each problem's `file:line`. */
const places = ({ problems }: { problems: string[] }): string[] =>
  problems.map((problem) => problem.split(':').slice(0, 2).join(':'));

describe('the wire shapes', () => {
  it('are read by wire*.ts alone', () => {
    const reads = 'const a = block.fields;\nJSON.parse(a);\n';
    write({
      'src/lib/logic/wire-blocks.ts': reads,
      'src/lib/logic/cards.ts': reads,
      'src/lib/logic/deep/wired.ts': 'JSON.stringify(1);\n',
      'src/lib/state/cards.ts': reads,
      'tests/logic/wire.test.ts': reads,
      'tests/logic/cards.test.ts': reads,
      'tests/logic/support/cards.ts': reads,
    });
    expect(places(checkWireBoundary(root)).sort()).toEqual([
      'src/lib/logic/cards.ts:1',
      'src/lib/logic/cards.ts:2',
      'src/lib/logic/deep/wired.ts:1',
      'tests/logic/cards.test.ts:1',
    ]);
  });
});

describe('a heavy library', () => {
  it('is imported by a statement that leaves it in the bundle', () => {
    const module = [
      "import type * as map from 'maplibre-gl';",
      "export type { A } from 'katex';",
      "const lazy = import('mermaid'); // import 'mermaid';",
      "import {\n  a,\n} from 'pdfjs-dist';",
      "import 'pdfjs-dist/build/pdf.worker.mjs';",
      "export * from '@rhwp/core';",
      "import { type B } from 'katex';",
    ].join('\n');
    const script = `<p>import 'a';</p>\n<script lang="ts">\n${module}\n</script>\n`;
    const found = ['pdfjs-dist', 'pdfjs-dist/build/pdf.worker.mjs', '@rhwp/core', 'katex'];
    for (const [file, text, first] of [
      ['a.ts', module, 4],
      ['A.svelte', script, 6],
    ] as const) {
      const imports = staticImports(file, text);
      expect(imports.map(({ specifier }) => specifier)).toEqual(found);
      expect(imports[0]?.line).toBe(first);
    }
  });

  it('stays in its folders and out of what the boot reaches', () => {
    write({
      'src/app/main.ts': "import App from './App.svelte';\nimport './app.css';\n",
      'src/app/App.svelte': "<script>\n  import { draw } from '$lib';\n</script>\n",
      'src/lib/index.js': "export * from './editor';\nvoid import('./map');\n",
      'src/lib/editor/index.ts':
        "import './view.ts?raw';\nimport './a.ts?worker';\nimport './b.ts?worker&inline';\n",
      'src/lib/editor/a.ts': "import 'mermaid';\n",
      'src/lib/editor/b.ts': "import 'katex';\n",
      'src/lib/editor/view.ts': "import 'mermaid';\n",
      'src/lib/map.ts': "import 'pmtiles';\n",
      'src/viewer-frame/pdf.ts': "import 'pdfjs-dist';\n",
      'src/lib/katexed.ts': "import 'katexed';\n",
    });
    const { problems } = checkLazyChunks(root, ['src/app/main.ts', 'src/app/gone.ts']);
    expect(places({ problems })).toEqual([
      'src/lib/map.ts:1',
      'src/app/gone.ts: is loaded first by `BOOT`, and is not there',
      'src/lib/editor/b.ts:1',
    ]);
    expect(problems[2]).toContain(
      'src/app/App.svelte → src/lib/index.js → src/lib/editor/index.ts → src/lib/editor/b.ts → katex',
    );
  });
});
