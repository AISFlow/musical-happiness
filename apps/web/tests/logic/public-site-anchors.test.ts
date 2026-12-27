/** What the sections of a published page are called in an address (logic/public-site-anchors.ts). */
import { describe, expect, it } from 'vitest';

import { headingSlugs, sectionAsked, sectionLink } from '$lib/logic/public-site-anchors.ts';

describe('the names of the sections of a page', () => {
  it('are the words of the headings in any script, without what is between them', () => {
    expect(headingSlugs(['First week', ' C++ & "Rust"! ', '설치 방법 (필수)', 'Été_2026'])).toEqual(
      ['first-week', 'c-rust', '설치-방법-필수', 'été_2026'],
    );
  });

  it('are the same however the letters of a heading are composed', () => {
    const word = '한글 é';
    expect(headingSlugs([word.normalize('NFD')])).toEqual(headingSlugs([word.normalize('NFC')]));
  });

  it('are the same where only the capital has to be written with a mark for it', () => {
    // There is one letter for the small ǰ and none for its capital.
    expect(headingSlugs(['J\u030C'])).toEqual(['\u01F0']);
    expect(headingSlugs(['J\u030C', '\u01F0'])).toEqual(['\u01F0', '\u01F0-2']);
  });

  it('are no two alike, a heading that already says a number too', () => {
    const slugs = headingSlugs(['Tools', 'Tools', 'Tools 2', 'tools', '!', '?']);
    expect(slugs).toEqual(['tools', 'tools-2', 'tools-2-2', 'tools-3', 'section', 'section-2']);
    const before = headingSlugs(['Tools 2', 'Tools', 'Tools']);
    expect(before).toEqual(['tools-2', 'tools', 'tools-3']);
  });

  it('are not as long as a heading may be, and break no letter in two', () => {
    const [slug = ''] = headingSlugs(['𠀀'.repeat(200)]);
    expect(Array.from(slug)).toHaveLength(64);
    expect(() => encodeURIComponent(slug)).not.toThrow();
  });
});

describe('the link to a section', () => {
  it('is the address of the page alone, without its query and the section it is at', () => {
    const place = new URL('https://fvoci.test/base/s/handbook/p1?from=mail#old');
    expect(sectionLink(place, 'tools')).toBe('https://fvoci.test/base/s/handbook/p1#tools');
  });

  it('is asked for again as it was made', () => {
    const place = new URL('https://fvoci.test/s/handbook');
    for (const slug of headingSlugs([
      '설치 방법',
      'First week',
      '100%',
      'J\u030C',
      '\u01F0',
      'İzmir',
    ])) {
      expect(sectionAsked(new URL(sectionLink(place, slug)).hash)).toBe(slug);
    }
  });

  it('asks for nothing where it has none or is mistyped', () => {
    expect(sectionAsked('')).toBeUndefined();
    expect(sectionAsked('#')).toBeUndefined();
    expect(sectionAsked('#%E0%A4%A')).toBeUndefined();
  });
});
