/**
 * The commands of the palette found by what is typed: in English and in
 * Korean, by the other words for a command, by Hangul still being composed or
 * its first consonants alone, and by the keys of the other layout; the nearest
 * first. And which are offered among what the search found: far fewer.
 */
import { describe, expect, it } from 'vitest';

import { initialsOf, lettersOf } from '$lib/editor/letters.ts';
import {
  commandText,
  offeredCommands,
  rankCommands,
  withCommands,
} from '$lib/logic/command-palette.ts';

const SPELLING = { letters: lettersOf, initials: initialsOf };

const COMMANDS = [
  { id: 'card', names: ['New card', '새 카드', 'add task', 'nc', '할 일'] },
  { id: 'page', names: ['New wiki page', '새 위키 페이지', 'np'] },
  { id: 'goals', names: ['Goals', '목표'] },
  { id: 'dark', names: ['Theme: Dark', '테마: 어둡게', 'dark mode', '다크 모드'] },
  { id: 'light', names: ['Theme: Light', '테마: 밝게', 'light mode', '라이트 모드'] },
];

const found = (typed: string): string[] =>
  rankCommands(COMMANDS, typed, SPELLING).map(({ id }) => id);
const offered = (typed: string): string[] =>
  offeredCommands(COMMANDS, typed, SPELLING).map(({ id }) => id);

describe('the mark of the commands', () => {
  it.each([
    ['>', ''],
    ['> new card ', 'new card'],
    ['  >dark', 'dark'],
    ['＞카드', '카드'],
  ])('reads %j as commands for %j', (typed, words) => {
    expect(commandText(typed)).toBe(words);
  });

  it.each(['', 'new card', 'a > b', '#12'])('leaves %j to the search', (typed) => {
    expect(commandText(typed)).toBeUndefined();
  });

  it('is put on and taken off with the words kept', () => {
    expect(withCommands('dark', true)).toBe('>dark');
    expect(withCommands('>dark', false)).toBe('dark');
    expect(withCommands('>dark', true)).toBe('>dark');
    expect(withCommands('dark', false)).toBe('dark');
  });
});

describe('the commands found', () => {
  it.each(['/', '---', ':::', ' · - '])('are none for %j, which has no word', (typed) => {
    expect(found(typed)).toEqual([]);
    expect(offered(typed)).toEqual([]);
  });

  it('are all of them, in their order, before anything is typed', () => {
    expect(found(' ')).toEqual(COMMANDS.map(({ id }) => id));
  });

  it.each([
    ['its start in English, whatever the case', 'NEW C', 'card'],
    ['a word of it', 'wiki', 'page'],
    ['its name in Korean', '새 카드', 'card'],
    ['Korean without the space', '새카드', 'card'],
    ['another word for it', 'task', 'card'],
    ['its short name', 'np', 'page'],
    ['words in another order', 'card new', 'card'],
    ['a syllable still being composed', '새 칻', 'card'],
    ['first consonants alone', 'ㅅㅇㅋ', 'page'],
    ['a few of its letters', 'drk', 'dark'],
    ['Korean typed with the input method off', 'ekzm', 'dark'],
    ['English typed with the input method on', 'ㅜㄷㅈ ㅊ', 'card'],
  ])('by %s', (_, typed, id) => {
    expect(found(typed)[0]).toBe(id);
  });

  it('are none for words that are no command', () => {
    expect(found('zzzz')).toEqual([]);
    expect(found('쿼카')).toEqual([]);
  });

  it('have the nearest first: a name that starts with it before one that has it within', () => {
    const near = [
      { id: 'within', names: ['Unlighted'] },
      { id: 'word', names: ['Theme: Light'] },
      { id: 'start', names: ['Lighthouse'] },
      { id: 'whole', names: ['Light'] },
    ];
    expect(rankCommands(near, 'light', SPELLING).map(({ id }) => id)).toEqual([
      'whole',
      'start',
      'word',
      'within',
    ]);
  });
});

describe('the commands offered among what the search found', () => {
  it('start with the whole of what is typed', () => {
    expect(offered('new ca')).toEqual(['card']);
    expect(offered('다크')).toEqual(['dark']);
    expect(offered('목표')).toEqual(['goals']);
  });

  it('are none for a word within, a guess, the other layout, or a letter or two', () => {
    expect(offered('card')).toEqual([]);
    expect(offered('drk')).toEqual([]);
    expect(offered('ekzm')).toEqual([]);
    expect(offered('ne')).toEqual([]);
    expect(offered('')).toEqual([]);
  });

  it('are three at the most', () => {
    const many = Array.from({ length: 9 }, (_, at) => ({ names: [`New thing ${at}`] }));
    expect(offeredCommands(many, 'new', SPELLING)).toHaveLength(3);
  });
});
