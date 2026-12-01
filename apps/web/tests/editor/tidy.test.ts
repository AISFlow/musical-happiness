/**
 * Code block and whole-document tidying (`code-tidy-worker.ts`, `code-tidy.ts`,
 * `body-tidy.ts`), exercised directly in Node against the real `tidyrs-wasm`
 * binary and real ProseMirror schema + history:
 * - language mapping (supported aliases vs unsupported languages),
 * - formatting JSON, TypeScript, YAML, TOML, CSS, HTML, SCSS, GraphQL, XML,
 *   INI, Dockerfile, and Markdown cleanly and idempotently,
 * - preserving original source and reporting line/column on syntax errors,
 * - worker timeout termination, recovery, and lazy skipping on unsupported input,
 * - whole-document tidy (trailing spaces/tabs, collapsing 3+ empty paragraphs,
 *   multi-block code formatting with syntax-error skipping, 1-step Undo,
 *   concurrent-edit abort, and read-only refusal).
 */
import { getSchema } from '@tiptap/core';
import { history, undo } from '@tiptap/pm/history';
import { Node as DocumentNode } from '@tiptap/pm/model';
import { EditorState, type Transaction } from '@tiptap/pm/state';
import type { EditorView } from '@tiptap/pm/view';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { isTidyShortcut, tidyDocument } from '$lib/editor/body-tidy.ts';
import { tidyLanguageOf } from '$lib/editor/code-languages.ts';
import { formatCode, useTidyFormatter, type TidyFormatter } from '$lib/editor/code-tidy.ts';
import { answerTidy, formatCodeSync } from '$lib/editor/code-tidy-worker.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import { toStoredDoc, validateDoc, type DocNode } from '$lib/editor/schema.ts';

import { bullets, code, doc, heading, item, paragraph, quote, text } from '../support/body-docs.ts';

const schema = getSchema(bodyExtensions());

function inProcessFormatter(): TidyFormatter & { calls: string[] } {
  const calls: string[] = [];
  return {
    calls,
    ready: () => Promise.resolve(true),
    format: (lang, source) => {
      calls.push(`${lang}:${source}`);
      return Promise.resolve(formatCodeSync(lang, source));
    },
    stop: () => undefined,
  };
}

/** Minimal headless ProseMirror view backed by real `EditorState` and `history()`. */
function headlessView(content: DocNode, editable = true) {
  let state = EditorState.create({
    doc: DocumentNode.fromJSON(schema, content),
    plugins: [history()],
  });
  let dispatches = 0;
  const view = {
    get state() {
      return state;
    },
    editable,
    isDestroyed: false,
    dispatch(tr: Transaction) {
      dispatches += 1;
      state = state.apply(tr);
    },
  } as unknown as EditorView & { editable: boolean; isDestroyed: boolean };

  return {
    view,
    get dispatches() {
      return dispatches;
    },
    stored: (): DocNode => toStoredDoc(state.doc.toJSON() as DocNode),
    undoOnce: (): boolean =>
      undo(state, (tr) => {
        state = state.apply(tr);
      }),
  };
}

afterEach(() => {
  vi.useRealTimers();
  useTidyFormatter(undefined);
});

describe('tidyLanguageOf mapping', () => {
  it.each([
    ['javascript', 'js'],
    ['js', 'js'],
    ['JS', 'js'],
    ['jsx', 'jsx'],
    ['JSX', 'jsx'],
    ['mjs', 'js'],
    ['cjs', 'js'],
    ['typescript', 'ts'],
    ['ts', 'ts'],
    ['tsx', 'tsx'],
    ['mts', 'ts'],
    ['cts', 'ts'],
    ['html', 'html'],
    ['htm', 'html'],
    ['xhtml', 'html'],
    ['vue', 'html'],
    ['svelte', 'html'],
    ['css', 'css'],
    ['scss', 'scss'],
    ['graphql', 'graphql'],
    ['gql', 'graphql'],
    ['json', 'json'],
    ['jsonc', 'jsonc'],
    ['json5', 'json5'],
    ['yaml', 'yaml'],
    ['yml', 'yaml'],
    ['xml', 'xml'],
    ['svg', 'xml'],
    ['plist', 'xml'],
    ['xsd', 'xml'],
    ['xsl', 'xml'],
    ['rss', 'xml'],
    ['atom', 'xml'],
    ['toml', 'toml'],
    ['ini', 'ini'],
    ['cfg', 'ini'],
    ['conf', 'ini'],
    ['dockerfile', 'dockerfile'],
    ['docker', 'dockerfile'],
    ['markdown', 'md'],
    ['md', 'md'],
    ['mkd', 'md'],
  ] as const)('maps %s to %s', (stored, expected) => {
    expect(tidyLanguageOf(stored)).toBe(expected);
  });

  it('returns undefined for unsupported, unknown, diagram, and non-string values', () => {
    for (const unsupported of [
      'rust',
      'rs',
      'python',
      'py',
      'sql',
      'c',
      'cpp',
      'c++',
      'bash',
      'sh',
      'diff',
      'go',
      'java',
      'mermaid',
      '',
      'constructor',
      '__proto__',
      null,
      undefined,
      42,
    ]) {
      expect(tidyLanguageOf(unsupported), String(unsupported)).toBeUndefined();
    }
  });
});

describe('real tidyrs-wasm formatting', () => {
  it('formats JSON, TypeScript, YAML, TOML, CSS, and HTML cleanly and idempotently', () => {
    const samples = [
      [
        'json',
        '{"a":1,"b":[2,3],"c":{"nested":true}}',
        '{ "a": 1, "b": [2, 3], "c": { "nested": true } }',
      ],
      [
        'json',
        '{"alpha":1,"beta":2,"gamma":3,"delta":4,"epsilon":5,"zeta":6,"eta":7,"theta":8}',
        '{\n  "alpha": 1,\n  "beta": 2,\n  "gamma": 3,\n  "delta": 4,\n  "epsilon": 5,\n  "zeta": 6,\n  "eta": 7,\n  "theta": 8\n}',
      ],
      [
        'ts',
        'const   greet=(name:string):string=>{return`hi ${name}`}',
        'const greet = (name: string): string => {\n  return `hi ${name}`;\n};',
      ],
      [
        'yaml',
        'name:   fvoci\nitems:\n  -   one\n  -   two',
        'name: fvoci\nitems:\n  - one\n  - two',
      ],
      ['toml', 'title="fvoci"\n[db]\nport =   5432', 'title = "fvoci"\n[db]\nport = 5432'],
      ['css', '.btn{color:red;padding:4px 8px}', '.btn {\n  color: red;\n  padding: 4px 8px;\n}'],
      ['html', '<div   class="a"><p>hello</p></div>', '<div class="a"><p>hello</p></div>'],
    ] as const;

    for (const [lang, raw, expected] of samples) {
      const first = formatCodeSync(lang, raw);
      expect(first, lang).toEqual({ ok: true, text: expected });
      // Formatting a second time produces the exact same string (no trailing blank line drift).
      const second = formatCodeSync(lang, expected);
      expect(second, `${lang} idempotent`).toEqual({ ok: true, text: expected });
    }
  });

  it('formats remaining mapped languages via answerTidy', () => {
    for (const [lang, raw] of [
      ['jsx', 'const A=()=><span  id="1"/>'],
      ['tsx', 'const A:FC=()=><span  id="1"/>'],
      ['scss', '$x:1px;.a{margin:$x}'],
      ['graphql', 'query{me{id name}}'],
      ['jsonc', '{/*comment*/"a":1,}'],
      ['json5', '{a:1,}'],
      ['xml', '<svg><circle  cx="5" cy="5"/></svg>'],
      ['ini', '[sec]\na=1'],
      ['dockerfile', 'FROM   node:22\nRUN   echo ok'],
      ['md', '#   Heading\n\n-  one'],
    ] as const) {
      const answer = answerTidy({ id: 7, lang, text: raw });
      expect(answer.kind).toBe('answer');
      if (answer.kind === 'answer') {
        expect(answer.id).toBe(7);
        expect(answer.ok, lang).toBe(true);
      }
    }
  });

  it('reports line and column on syntax errors without throwing', () => {
    const badJson = formatCodeSync('json', '{\n  "a": \n}');
    expect(badJson.ok).toBe(false);
    if (!badJson.ok) {
      expect(badJson.reason).toBe('syntax');
      expect(badJson.error.length).toBeGreaterThan(0);
      expect(badJson.line).toBeGreaterThanOrEqual(1);
      expect(badJson.column).toBeGreaterThanOrEqual(1);
    }

    const badTs = formatCodeSync('ts', 'const broken = {{{;');
    expect(badTs.ok).toBe(false);
    if (!badTs.ok) {
      expect(badTs.reason).toBe('syntax');
      expect(badTs.line).toBe(1);
      expect(badTs.column).toBeGreaterThanOrEqual(1);
    }
  });
});

describe('formatCode queue and timeout protection', () => {
  it('returns unsupported without booting the formatter', async () => {
    const ready = vi.fn(() => Promise.resolve(true));
    useTidyFormatter({
      ready,
      format: () => Promise.reject(new Error('must not be called')),
      stop: () => undefined,
    });
    expect(await formatCode('rust', 'fn main() {}')).toEqual({
      ok: false,
      reason: 'unsupported',
      error: 'Unsupported language',
    });
    expect(ready).not.toHaveBeenCalled();
  });

  it('terminates a hung formatter on timeout and recovers on the next request', async () => {
    vi.useFakeTimers();
    let hung = true;
    const stop = vi.fn(() => {
      hung = false;
    });
    useTidyFormatter({
      ready: () => Promise.resolve(true),
      format: (lang, source) => {
        if (hung) return new Promise(() => undefined);
        return Promise.resolve(formatCodeSync(lang, source));
      },
      stop,
    });

    const first = formatCode('json', '{"a":1}', 200);
    await vi.advanceTimersByTimeAsync(200);
    expect(await first).toEqual({
      ok: false,
      reason: 'timeout',
      error: 'Formatting timed out',
    });
    expect(stop).toHaveBeenCalledTimes(1);

    // Subsequent call succeeds cleanly after the worker was recycled.
    const second = await formatCode('json', '{"a":1}', 200);
    expect(second).toEqual({ ok: true, text: '{ "a": 1 }' });
  });
});

describe('whole-document tidyDocument', () => {
  it('strips trailing whitespace, collapses 3+ empty paragraphs, formats multiple code blocks, skips broken/unsupported ones, and undoes in 1 step', async () => {
    useTidyFormatter(inProcessFormatter());

    const original = doc(
      heading(1, text('Title   ')),
      paragraph(text('Line one  '), { type: 'hardBreak' }, text('Line two\t ')),
      paragraph(text('Inline '), text('code ', { type: 'code' })),
      paragraph(),
      paragraph(text('   ')),
      paragraph(),
      paragraph(),
      paragraph(text('Two blanks stay below')),
      paragraph(),
      paragraph(),
      bullets(item(paragraph(text('Bullet item  \t')))),
      quote(paragraph(text('Quoted   '))),
      code('json', '{"z":1,"a":[1,2,3]}'),
      code('ts', 'const   x:number=1'),
      code('json', '{"broken": }'),
      code('rust', 'fn main() {   let x = 1;   }'),
      code('mermaid', 'graph TD\n  A --> B   '),
    );

    const harness = headlessView(original);
    const before = harness.stored();
    const report = await tidyDocument(harness.view);

    expect(report).toEqual({
      outcome: 'tidied',
      changed: true,
      skippedCodeBlocks: 1,
    });
    // Everything applied in exactly ONE ProseMirror transaction.
    expect(harness.dispatches).toBe(1);

    const after = harness.stored();
    expect(validateDoc(after)).toEqual([]);
    expect(after).toEqual(
      doc(
        heading(1, text('Title')),
        paragraph(text('Line one'), { type: 'hardBreak' }, text('Line two')),
        // Trailing space inside inline code mark is preserved.
        paragraph(text('Inline '), text('code ', { type: 'code' })),
        // 4 consecutive empty/whitespace paragraphs collapsed to 1.
        paragraph(),
        paragraph(text('Two blanks stay below')),
        // 2 consecutive empty paragraphs stay intact.
        paragraph(),
        paragraph(),
        bullets(item(paragraph(text('Bullet item')))),
        quote(paragraph(text('Quoted'))),
        code('json', '{ "z": 1, "a": [1, 2, 3] }'),
        code('ts', 'const x: number = 1;'),
        // Broken JSON block untouched.
        code('json', '{"broken": }'),
        // Unsupported language & mermaid diagram untouched.
        code('rust', 'fn main() {   let x = 1;   }'),
        code('mermaid', 'graph TD\n  A --> B   '),
      ),
    );

    // One single Cmd+Z / undo restores the entire original document.
    expect(harness.undoOnce()).toBe(true);
    expect(harness.stored()).toEqual(before);

    // Running again after tidying reports unchanged with 0 dispatches.
    const secondRun = headlessView(after);
    const secondReport = await tidyDocument(secondRun.view);
    expect(secondReport).toEqual({
      outcome: 'unchanged',
      changed: false,
      skippedCodeBlocks: 1,
    });
    expect(secondRun.dispatches).toBe(0);
  });

  it('aborts safely without overwriting when the document changes during async code formatting', async () => {
    let release!: () => void;
    useTidyFormatter({
      ready: () => Promise.resolve(true),
      format: (lang, source) =>
        new Promise((resolve) => {
          release = () => {
            resolve(formatCodeSync(lang, source));
          };
        }),
      stop: () => undefined,
    });

    const harness = headlessView(doc(paragraph(text('hello   ')), code('json', '{"a":1}')));
    const pending = tidyDocument(harness.view);

    await vi.waitFor(() => {
      expect(release).toBeDefined();
    });

    // User edits the document while async formatting is in flight.
    harness.view.dispatch(harness.view.state.tr.insertText('!', 6));
    const afterUserEdit = harness.stored();
    release();

    const report = await pending;
    expect(report).toEqual({ outcome: 'changed', changed: false, skippedCodeBlocks: 0 });
    expect(harness.stored()).toEqual(afterUserEdit);
  });

  it('refuses to run on a read-only editor', async () => {
    const formatter = inProcessFormatter();
    useTidyFormatter(formatter);
    const harness = headlessView(doc(paragraph(text('hello   ')), code('json', '{"a":1}')), false);
    const before = harness.stored();
    const report = await tidyDocument(harness.view);
    expect(report).toEqual({ outcome: 'readonly', changed: false, skippedCodeBlocks: 0 });
    expect(harness.dispatches).toBe(0);
    expect(harness.stored()).toEqual(before);
    expect(formatter.calls).toEqual([]);
  });

  it('recognizes Mod-Alt-F across platforms and Korean layouts while ignoring Shift, AltGr, and IME', () => {
    const key = (init: Partial<KeyboardEvent>): KeyboardEvent =>
      ({
        key: 'f',
        code: 'KeyF',
        ctrlKey: false,
        metaKey: false,
        altKey: true,
        shiftKey: false,
        isComposing: false,
        getModifierState: () => false,
        ...init,
      }) as KeyboardEvent;

    expect(isTidyShortcut(key({ ctrlKey: true }), 'Linux')).toBe(true);
    expect(isTidyShortcut(key({ metaKey: true }), 'MacIntel')).toBe(true);
    // Korean keyboard layout reports `ㄹ` with `KeyF`.
    expect(isTidyShortcut(key({ ctrlKey: true, key: 'ㄹ', code: 'KeyF' }), 'Linux')).toBe(true);
    expect(isTidyShortcut(key({ ctrlKey: true, shiftKey: true }), 'Linux')).toBe(false);
    expect(isTidyShortcut(key({ ctrlKey: true, isComposing: true }), 'Linux')).toBe(false);
    expect(
      isTidyShortcut(
        key({ ctrlKey: true, getModifierState: (name) => name === 'AltGraph' }),
        'Linux',
      ),
    ).toBe(false);
  });
});
