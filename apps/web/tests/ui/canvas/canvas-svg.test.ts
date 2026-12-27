/**
 * A canvas as a picture (lib/logic/canvas-svg.ts): well-formed whatever its
 * words are, naming nothing outside itself, with the arrows each line shows.
 */
import { expect, it } from 'vitest';

import { SHAPES, type CanvasItem } from '$lib/logic/canvas-items.ts';
import { curveBetween } from '$lib/logic/canvas-paths.ts';
import { canvasSvg, rasterOf, wrapped, type Paint } from '$lib/logic/canvas-svg.ts';

const COLORS = { amber: '#a00', blue: '#00a', green: '#0a0', pink: '#a0a', purple: '#50a' };
const PAINT: Paint = {
  background: '#ffffff',
  foreground: '#111111',
  muted: '#666666',
  card: '#fefefe',
  border: '#dddddd',
  tints: { ...COLORS, neutral: '#ccc' },
  inks: { ...COLORS, neutral: '#444' },
};
const HOSTILE = `</text><script>alert(1)</script> & "q" 'a' ]]>\u0001\uD800 <image href="https://x.test/a.png"/>`;
const box = (x: number, y: number) => ({ x, y, width: 300, height: 200 });

const ITEMS: CanvasItem[] = [
  { kind: 'frame', ...box(-50, -50), title: HOSTILE, order: 0 },
  { kind: 'sticky', ...box(400, 0), text: HOSTILE },
  ...SHAPES.map((shape) => ({ kind: 'shape', shape, ...box(0, 300), label: HOSTILE }) as const),
  { kind: 'reference', targetKind: 'paper', targetId: 'kim2026', ...box(800, 0) },
];

it('draws every kind of element, its words as words and nothing from elsewhere', () => {
  const curve = curveBetween(box(0, 0), box(400, 0));
  const edge = { from: 'a', to: 'b' };
  const { svg, width, height } = canvasSvg(
    {
      title: HOSTILE,
      cards: [{ box: box(0, 0), title: HOSTILE, notes: HOSTILE }],
      items: ITEMS.map((item) => ({ item, color: 'blue', words: HOSTILE })),
      lines: [
        { curve },
        { curve, edge: { ...edge, label: HOSTILE, fromEnd: 'arrow', color: 'pink' } },
        { curve, edge: { ...edge, toEnd: 'none' } },
      ],
    },
    PAINT,
  );
  const drawn = new DOMParser().parseFromString(svg, 'image/svg+xml');
  expect(drawn.querySelector('parsererror')).toBeNull();
  expect([width, height]).toEqual([1230, 630]);
  expect(drawn.querySelectorAll('script, image, use, foreignObject, style, a')).toHaveLength(0);
  expect(drawn.querySelector('title')?.textContent).toContain('<script>alert(1)</script> & "q"');
  const addresses = [...drawn.querySelectorAll('*')].flatMap((one) =>
    [...one.attributes].filter(
      ({ name, value }) => name !== 'xmlns' && /href|\/\//.test(name + value),
    ),
  );
  expect(addresses).toEqual([]);
  const lines = [...drawn.querySelectorAll(`path[d="${curve.path}"]`)].map((line) =>
    ['marker-start', 'marker-end', 'stroke'].map((name) => line.getAttribute(name)),
  );
  expect(lines).toEqual([
    [null, 'url(#head-plain)', '#666666'],
    ['url(#head-pink)', 'url(#head-pink)', '#a0a'],
    [null, null, '#666666'],
  ]);
  for (const id of ['head-plain', 'head-pink']) expect(drawn.getElementById(id)).not.toBeNull();
});

it.each([
  ['by its words', 'one two three', 60, 9, ['one two', 'three']],
  ['a word longer than a line', 'abcdefghijkl', 34, 9, ['abcdef', 'ghijkl']],
  ['wide letters at their width', '가나다라', 20, 9, ['가나', '다라']],
  ['more than there is room for', 'a\nb\nc', 60, 2, ['a', 'b…']],
])('breaks a text %s', (_name, text, width, most, lines) => {
  expect(wrapped(text, width, 10, most)).toEqual(lines);
});

it.each([
  ['twice as large where it may be', { width: 400, height: 280 }, [800, 560]],
  ['no more dots than iOS draws', { width: 4560, height: 4560 }, [4096, 4096]],
  ['no side past the longest', { width: 40_000, height: 100 }, [8192, 20]],
])('makes a picture of dots %s', (_name, size, [width, height]) => {
  expect(rasterOf(size)).toEqual({ width, height });
});

it('is as large as the dots it is made into, and shows the same', () => {
  const picture = { title: '', cards: [], items: [], lines: [] };
  const { svg, width, height } = canvasSvg(picture, PAINT, rasterOf);
  expect([width, height]).toEqual([800, 560]);
  expect(svg).toContain('width="800" height="560" viewBox="-40 -40 400 280"');
});

it('draws an empty canvas as an empty sheet', () => {
  const { svg, width } = canvasSvg({ title: '', cards: [], items: [], lines: [] }, PAINT);
  expect(
    new DOMParser().parseFromString(svg, 'image/svg+xml').querySelectorAll('text'),
  ).toHaveLength(0);
  expect(width).toBe(400);
});
