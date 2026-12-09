/**
 * Links by title and mentions of a note in a text (logic/title-links.ts), as
 * the server reads them (crates/model/src/knowledge/linking.rs): the title
 * before `|`, `#` or `^`, no embed, no identifier, no bracket or line break
 * inside; a mention's ASCII letters of either case, whole at a word's edge,
 * and never inside a link.
 */
import { describe, expect, it } from 'vitest';

import {
  TITLE_LINK_MAX_CHARS,
  findMention,
  titleKey,
  titleLinksIn,
} from '$lib/logic/title-links.ts';

describe('links by title', () => {
  it('names the title before a shown name, a heading or a block, the brackets included', () => {
    const text = 'see [[Road plan|the plan]] and [[Notes#Week 2]] or [[Log^x1]]';
    expect(titleLinksIn(text)).toEqual([
      { title: 'Road plan', from: 4, to: 26 },
      { title: 'Notes', from: 31, to: 47 },
      { title: 'Log', from: 51, to: 61 },
    ]);
  });

  it('takes no embed, no identifier, no empty title and nothing across a line or a bracket', () => {
    const id = '01930000-0000-7000-8000-00000000b001';
    expect(titleLinksIn(`![[Picture]] [[${id}]] [[ ]] [[a\nb]] [[a[b]]`)).toEqual([]);
  });

  it('takes the last opening of brackets that open twice', () => {
    expect(titleLinksIn('[[[[Inner]]')).toEqual([{ title: 'Inner', from: 2, to: 11 }]);
  });

  it('takes a title as long as the server does, and no longer', () => {
    const longest = 'ㄱ'.repeat(TITLE_LINK_MAX_CHARS);
    expect(titleLinksIn(`[[${longest}]]`).map((link) => link.title)).toEqual([longest]);
    expect(titleLinksIn(`[[${longest}ㄱ]]`)).toEqual([]);
  });

  it('is the same title whatever the case and the spaces around it', () => {
    expect(titleKey('  Road Plan ')).toBe(titleKey('road plan'));
  });
});

describe('mentions', () => {
  it('finds a name of either case, whole at the edge of a word', () => {
    expect(findMention('The road plan is late', 'Road Plan')).toEqual([4, 13]);
    expect(findMention('roadplanner', 'road plan')).toBeUndefined();
    expect(findMention('a planet', 'plan')).toBeUndefined();
  });

  it('finds a name of no ASCII letters inside a word, as the server does', () => {
    expect(findMention('도로계획서를 보라', '계획')).toEqual([2, 4]);
  });

  it('finds no mention inside a link by title, but one after it', () => {
    expect(findMention('[[Plan]] and plan', 'plan')).toEqual([13, 17]);
    expect(findMention('[[Plan]]', 'plan')).toBeUndefined();
    expect(findMention('anything', '')).toBeUndefined();
  });
});
