/** The recap taken out of the catalog: a poster that is one safe file, and its Markdown. */
import { describe, expect, it } from 'vitest';

import {
  fitted,
  POSTER,
  recapMarkdown,
  recapPosterSvg,
  type PosterPaint,
  type RecapWords,
} from '$lib/features/catalog/recap-poster.ts';

import { entry, recapOf } from './catalog-fixtures.ts';

const PAINT: PosterPaint = {
  background: 'paper',
  foreground: 'ink',
  muted: 'gray',
  tile: 'tile',
  bar: 'bar',
  brand: 'brand',
};
const WORDS: RecapWords = {
  title: 'Cafés',
  period: '2026 in review',
  total: 'Entries',
  average: 'Average',
  placed: 'On the map',
  photos: 'Photos',
  months: 'By month',
  ratings: 'Ratings',
  best: 'Best',
  regions: 'Regions',
};

/** The file read as a viewer reads it: an SVG that is not well formed reads as an error. */
function drawn(svg: string): Element {
  const root = new DOMParser().parseFromString(svg, 'image/svg+xml').documentElement;
  expect(root.localName).toBe('svg');
  return root;
}
const textsOf = (root: Element) =>
  Array.from(root.querySelectorAll('text'), ({ textContent }) => textContent);
const numberOf = (element: Element, name: string) => Number(element.getAttribute(name) ?? 0);

describe('the poster', () => {
  it('says the recap, and is as large as it is asked to be', () => {
    const root = drawn(recapPosterSvg(recapOf(), WORDS, PAINT, 2));
    expect(['width', 'height', 'viewBox'].map((name) => root.getAttribute(name))).toEqual([
      '2160',
      '2700',
      '0 0 1080 1350',
    ]);
    const texts = textsOf(root);
    expect(texts.slice(0, 11)).toEqual(
      ['FVOCI', 'Cafés', '2026 in review'].concat([
        'Entries',
        '12',
        'Average',
        '4.1',
        'On the map',
        '7',
        'Photos',
        '3',
      ]),
    );
    expect(texts).toEqual(expect.arrayContaining(['0.5★', '5.0★', 'Onion', '★★★★½', 'Seongsu']));
  });

  it('is well formed whatever it names, and holds nothing but shapes and words', () => {
    const hostile = `</text><script>alert(1)</script><image href="https://x.test/a"/>\u0000\uD800&"'`;
    const recap = recapOf({
      topEntries: [entry('a', { title: hostile, ratingHalf: 10 })],
      topRegions: [{ name: hostile, count: 1 }],
    });
    const svg = recapPosterSvg(recap, { ...WORDS, title: hostile }, PAINT);
    const all = [...drawn(svg).querySelectorAll('*')];
    expect(new Set(all.map(({ localName }) => localName))).toEqual(
      new Set(['title', 'rect', 'svg', 'text', 'line']),
    );
    const names = new Set(all.flatMap((one) => one.getAttributeNames()));
    expect([...names].filter((name) => /^on|href|style|class|src/.test(name))).toEqual([]);
    expect(all[0]?.textContent).toContain('<script>alert(1)</script>');
  });

  it('draws its bars by their counts, all within the paper', () => {
    const root = drawn(recapPosterSvg(recapOf(), WORDS, PAINT));
    const bars = [...root.querySelectorAll('rect[fill="bar"]')];
    // 2, 4 and 6 of the months; 4 and 8 of the ratings.
    const heights = bars.map((bar) => numberOf(bar, 'height'));
    expect(heights).toEqual([42.24, 85.76, 128, 64, 128]);
    for (const shape of root.querySelectorAll('rect, svg')) {
      const [x, y] = [numberOf(shape, 'x'), numberOf(shape, 'y')];
      expect(Math.min(x, y)).toBeGreaterThanOrEqual(0);
      expect(x + numberOf(shape, 'width')).toBeLessThanOrEqual(POSTER.width);
      expect(y + numberOf(shape, 'height')).toBeLessThanOrEqual(POSTER.height);
    }
  });

  it('leaves out what there is none of', () => {
    const none = { topEntries: [], topRegions: [], topCountries: [] };
    const bare = recapOf({ averageRatingHalf: null, ...none });
    const texts = textsOf(drawn(recapPosterSvg(bare, WORDS, PAINT)));
    expect(texts).toContain('–');
    expect(texts).not.toContain('Best');
    expect(texts).not.toContain('Regions');
  });

  it('cuts a name to its room, between letters as a reader sees them', () => {
    expect(fitted('Onion\n Anguk', 200, 20)).toBe('Onion Anguk');
    expect(fitted('어니언 안국 본점', 100, 20)).toBe('어니언…');
    expect(fitted('👩‍👩‍👧‍👦👩‍👩‍👧‍👦👩‍👩‍👧‍👦', 45, 20)).toBe('👩‍👩‍👧‍👦…');
  });
});

it('is written as Markdown, with what is markup in a name escaped', () => {
  const recap = recapOf({ topEntries: [entry('a', { title: 'Café *One*', ratingHalf: 9 })] });
  expect(recapMarkdown(recap, WORDS)).toBe(
    [
      '# Cafés · 2026 in review',
      '',
      '- Entries: 12',
      '- Average: 4.1★',
      '- On the map: 7',
      '- Photos: 3',
      '',
      '**Best**',
      '',
      '1. Café \\*One\\* ★★★★½',
      '',
      '**Regions**',
      '',
      '- Seongsu: 5',
      '- KR: 7',
      '',
    ].join('\n'),
  );
});
