/** The raw-colour gate (`tools/lint/colors.ts`): what it refuses, and where colours live. */
import path from 'node:path';

import { describe, expect, it } from 'vitest';

import { COLOR_HOMES, checkColors, findRawColors } from '../../tools/lint/colors.ts';

const ROOT = path.resolve(import.meta.dirname, '../..');

describe('raw colours', () => {
  it('are refused as values, functions and palette classes', () => {
    const source = [
      "const shade = '#1a2b3c';",
      '<path fill="#fff" />',
      '.x { color: #abcdef80; background: oklch(0.5 0.1 200); }',
      '<div class="bg-red-500 text-white bg-[#000]"></div>',
      "const veil = 'rgba(0, 0, 0, 0.4)';",
    ].join('\n');
    expect(findRawColors('src/a.svelte', source)).toHaveLength(8);
  });

  it('are refused among the other values of a declaration, once each', () => {
    const source = [
      '.x { border: 1px solid #ccc; box-shadow: 0 0 0 1px #000; }',
      '<div style="outline: 2px dashed #ff000080"></div>',
      '.y { background: linear-gradient(90deg, #fff, #000); color: #123456; }',
    ].join('\n');
    const found = (file: string): string[] =>
      findRawColors(file, source).map((one) => one.split('`')[1] ?? '');
    // Where a value stands first, then among the others; a component in the order written.
    expect(found('src/a.css')).toEqual(['#ccc', '#000', '#ff000080', '#123456', '#fff', '#000']);
    expect(found('src/a.svelte')).toEqual(['#ccc', '#000', '#ff000080', '#fff', '#000', '#123456']);
  });

  it('are refused in a component wherever they stand, which another file may leave', () => {
    const source = [
      '<rect fill=#abc stroke=#0f0f0f />',
      '<p>Shade #fafafa</p>',
      'const pair = `${first}  #1a2b3c`;',
      '  #fff,',
    ].join('\n');
    expect(findRawColors('src/a.svelte', source).map((one) => one.split('`')[1])).toEqual([
      '#abc',
      '#0f0f0f',
      '#fafafa',
      '#1a2b3c',
      '#fff',
    ]);
    expect(findRawColors('src/a.ts', source)).toEqual([]);
  });

  it('are refused by their CSS names in a component and a style sheet', () => {
    const source = [
      '.x { color: red; border: 1px solid Tomato; }',
      '<path fill="white" stroke=black />',
      '<span style:color={\'rebeccapurple\'} style="background-color: gold"></span>',
      '<div class="bg-[navy] text-[color:hotpink]"></div>',
      '.y { box-shadow: 0 0 0 1px color-mix(in srgb, black 12%, white); }',
      '.z { background: url("white.png") white; }',
      `.u { background: url("data:image/svg+xml,<svg fill='black'/>"); }`,
    ].join('\n');
    const named = (file: string): string[] =>
      findRawColors(file, source).map((one) => one.split('`')[1] ?? '');
    expect(named('src/a.svelte')).toEqual([
      'color: red',
      'border: 1px solid Tomato',
      'fill="white',
      'stroke=black',
      'background-color: gold',
      "style:color={'rebeccapurple",
      'bg-[navy]',
      'text-[color:hotpink]',
      'box-shadow: 0 0 0 1px color-mix(in srgb, black',
      'background: url() white',
      `background: url("data:image/svg+xml,<svg fill='black`,
      "fill='black",
    ]);
    expect(named('src/a.css')).toEqual(named('src/a.svelte'));
    expect(named('src/a.ts')).toEqual([]);
  });

  it('by name are not a token being made or used, a keyword, a file or a word of a comment', () => {
    const source = [
      ':root { --paper: white; --ink: black; }',
      '.x { background: var(--paper); color: var(--color-red); fill: currentColor; }',
      '.y { border-color: transparent; outline: 2px solid Highlight; stroke: none; }',
      '.z { background: url(/static/white.png); transition: color 0.2s linear; }',
      '.w { background: url("white.png"); border-image: url(\'black.svg\') 30; }',
      '.v { background: url(white.png) no-repeat, url( "tan.webp" ); }',
      '<rect fill="url(#fed)" />',
      '<div class="text-muted-foreground whitespace-pre bg-tan-soft"></div>',
      '/* color: white as a page is */',
      ' * background: black, in either theme',
    ].join('\n');
    expect(findRawColors('src/a.svelte', source)).toEqual([]);
    expect(findRawColors('src/a.css', source)).toEqual([]);
  });

  it('are not private fields, card numbers or tokens', () => {
    const source = [
      'readonly #dead: () => void;',
      'this.#dead();',
      '// `#12` finds the card numbered 12',
      '<div class="bg-primary text-muted-foreground border-destructive/40"></div>',
      '{#each list as item (item.id)}',
      'readonly #add = 1; static #facade: Map<string, string>;',
      'const label = { title: this.#bead, of: other.#cab };',
      '// written in a comment: the cards #123 and #456',
      ' * as: #12 is the card in a comment that goes on',
      '<p>&#160;&#8203;</p>',
      "const place = '/w/t/boards/b#add';",
    ].join('\n');
    expect(findRawColors('src/a.svelte', source)).toEqual([]);
  });

  it('live only in the homes the gate names, each with its reason', () => {
    for (const home of COLOR_HOMES) expect(home.reason).not.toBe('');
    expect(findRawColors('src/styles/app.css', ':root { --x: oklch(1 0 0); }')).toEqual([]);
    expect(checkColors(ROOT).problems).toEqual([]);
  });
});
