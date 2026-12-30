/**
 * An outline read from what a lecture page was copied as (`parseLectureSyllabus`), a numbered
 * series, and what a list of them comes to.
 */
import { describe, expect, it } from 'vitest';

import { m } from '$lib/i18n/paraglide/messages.js';
import { UNIT_AMOUNT_MAX } from '$lib/logic/course-schedule.ts';
import {
  isTooMany,
  LECTURE_BATCH_MAX,
  LECTURE_SYLLABUS_MAX_LINES,
  lectureSeries,
  parseLectureSyllabus,
  readStudyAmount,
  seriesIssue,
  syllabusTotals,
  type LectureSeries,
} from '$lib/logic/lecture-syllabus.ts';

/** Each entry in a line: `# chapter`, `title | 58 minutes`. */
const read = (text: string, minutes: number | null = null): string[] =>
  parseLectureSyllabus(text, minutes).entries.map(({ kind, title, amount, amountUnit }) =>
    kind === 'chapter' ? `# ${title}` : [title, amount && `${amount} ${amountUnit}`].join(' | '),
  );

describe('how long a lecture is', () => {
  it.each([
    ['(58분)', undefined],
    ['58분', '58 minutes'],
    ['1시간 15분', '75 minutes'],
    ['1h 15m', '75 minutes'],
    ['1.5시간', '90 minutes'],
    ['64:20', '65 minutes'],
    ['01:08:15', '69 minutes'],
    ['강의시간: 40분', '40 minutes'],
    ['５８분', '58 minutes'],
    ['30초', '1 minutes'],
    ['32쪽', '32 pages'],
    ['32p', '32 pages'],
    ['20문항', '20 problems'],
    ['1,200문제', '1200 problems'],
    ['999999분', `${UNIT_AMOUNT_MAX} minutes`],
    ['0분', undefined],
    ['00:00', undefined],
    ['12', undefined],
    ['', undefined],
  ])('reads %s', (text, expected) => {
    const found = readStudyAmount(text);
    expect(found && `${found.amount} ${found.amountUnit}`).toBe(expected);
  });
});

describe('a syllabus', () => {
  it('reads chapters and lectures of plain lines, their length at the end in any form', () => {
    const text = `
[1단원] 지수함수와 로그함수
01강 거듭제곱근의 정의와 성질 (58분)
2강 지수함수와 로그함수 [1시간 15분]
Ⅱ. 수열
3강 수열 기출 (32쪽)
4강 킬러 20문항
5강 정리 - 12분
6강 종합 (58분, 20문항)
Part 3 실전
# 부록
- OT 오리엔테이션`;
    expect(read(text.replaceAll('\n', '\r\n'))).toEqual([
      '# [1단원] 지수함수와 로그함수',
      '01강 거듭제곱근의 정의와 성질 | 58 minutes',
      '2강 지수함수와 로그함수 | 75 minutes',
      '# Ⅱ. 수열',
      '3강 수열 기출 | 32 pages',
      '4강 킬러 | 20 problems',
      '5강 정리 | 12 minutes',
      '6강 종합 | 58 minutes',
      '# Part 3 실전',
      '# 부록',
      'OT 오리엔테이션 | ',
    ]);
  });

  it('reads the rows of a table, without its column names, buttons, dates and progress', () => {
    const rows = [
      ['번호', '제목', '시간'],
      ['01', '극한', '54분', '수강하기'],
      ['2강', '연속', '54:12', '맛보기'],
      ['03', '미분', '2026.03.01', '40분', '0%'],
    ];
    expect(read(rows.map((cells) => cells.join('\t')).join('\n'))).toEqual([
      '01. 극한 | 54 minutes',
      '2강 연속 | 55 minutes',
      '03. 미분 | 40 minutes',
    ]);
  });

  it('puts a number, a title and a length on lines of their own together', () => {
    expect(read('6강\n수열의 합\n47:01\n7강\n점화식\n8강')).toEqual([
      '6강 수열의 합 | 48 minutes',
      '7강 점화식 | ',
      '8강 | ',
    ]);
  });

  it.each<[string, string, string[]]>([
    [
      'a chapter named before its lecture',
      '[1단원] 제3강 극한 (58분)\n[1단원] 3강) 연속 58분\n[2단원] 03차시 미분 40분',
      [
        '[1단원] 제3강 극한 | 58 minutes',
        '[1단원] 3강) 연속 | 58 minutes',
        '[2단원] 03차시 미분 | 40 minutes',
      ],
    ],
    [
      'a chapter that counts its lectures, or names a round',
      '[1단원] 지수와 로그 (총 5강)\n[3단원] 기출 3회 분석',
      ['# [1단원] 지수와 로그 (총 5강)', '# [3단원] 기출 3회 분석'],
    ],
    [
      'the marks of Markdown apart from the number of a playlist',
      '## 부록\n#1 Introduction 10:23\n#2 Setup 1:02:03',
      ['# 부록', '#1 Introduction | 11 minutes', '#2 Setup | 63 minutes'],
    ],
    [
      'numbers alone, one after the other',
      '1강\n2강\n3강\n4강',
      ['1강 | ', '2강 | ', '3강 | ', '4강 | '],
    ],
    [
      'a number alone before a chapter',
      '8강\n[2단원] 미분\n9강 뜻 30분',
      ['8강 | ', '# [2단원] 미분', '9강 뜻 | 30 minutes'],
    ],
    [
      'bare numbers on lines of their own',
      '1\n극한\n45분\n2\n연속\n55분',
      ['1. 극한 | 45 minutes', '2. 연속 | 55 minutes'],
    ],
    [
      'a title that starts with a number of another count, or a year',
      '5강\n1회 실전 모의고사\n100분\n6\n2026 수능 대비\n50분',
      ['5강 1회 실전 모의고사 | 100 minutes', '6. 2026 수능 대비 | 50 minutes'],
    ],
    [
      'the names of columns beside a button',
      '번호\t강의명\t강의시간\t수강\n01강\t극한\t58분\t수강하기',
      ['01강 극한 | 58 minutes'],
    ],
    [
      'the names of columns written with a space, and a title that begins like one',
      '번호\t강의 제목\t강의 시간\t수강\n1강\t강의 시간 관리법\t20분',
      ['1강 강의 시간 관리법 | 20 minutes'],
    ],
    [
      'a length in any cell, minutes before pages',
      '03\t미분\t48분\t김선생\n1강\t지수\t58분\t32쪽\n2강\t로그\t32쪽\t58분\n3강\t합\t32쪽',
      [
        '03. 미분 김선생 | 48 minutes',
        '1강 지수 | 58 minutes',
        '2강 로그 | 58 minutes',
        '3강 합 | 32 pages',
      ],
    ],
    [
      'buttons on lines of their own, and at the end of one',
      '01강 극한\n58분\n수강하기\n02강 연속\n[맛보기]\n44분\n03강 미분 58분 수강하기\n04강 적분 58분 바로보기\n05강 합 Play',
      [
        '01강 극한 | 58 minutes',
        '02강 연속 | 44 minutes',
        '03강 미분 | 58 minutes',
        '04강 적분 | 58 minutes',
        '05강 합 Play | ',
      ],
    ],
    ['a title that ends in a word of a button', '01강 기출 자료', ['01강 기출 자료 | ']],
    [
      'minutes on a line after pages, and pages after minutes',
      '1강 지수\n32쪽\n58분\n2강 로그\n58분\n32쪽',
      ['1강 지수 | 58 minutes', '2강 로그 | 58 minutes'],
    ],
    ['a length of six words', '1강 해설 1 시간 15 분 30 초', ['1강 해설 | 76 minutes']],
  ])('reads %s', (_name, text, expected) => {
    expect(read(text)).toEqual(expected);
  });

  it('takes no title for a chapter, or an amount, that only looks like one', () => {
    expect(read('[1단원] 01강 지수\nI am a lecture\n수학 (기초)\n1984 읽기')).toEqual([
      '[1단원] 01강 지수 | ',
      'I am a lecture | ',
      '수학 (기초) | ',
      '1984 읽기 | ',
    ]);
  });

  it('gives a lecture without a length the one by default, and a chapter none', () => {
    expect(read('1장. 극한\n1강 뜻\n2강 계산 20분', 50)).toEqual([
      '# 1장. 극한',
      '1강 뜻 | 50 minutes',
      '2강 계산 | 20 minutes',
    ]);
    expect(read(' \n\t\n')).toEqual([]);
  });

  it.each([
    ['spaces', ' '.repeat(300_000)],
    ['digits', '1'.repeat(300_000)],
    ['brackets', `${'('.repeat(300_000)})`],
    ['numbers', '1 '.repeat(150_000)],
    ['cells', '1\t'.repeat(150_000)],
  ])('reads a hostile line of %s at once', (_name, line) => {
    const from = performance.now();
    parseLectureSyllabus(line, null);
    expect(performance.now() - from).toBeLessThan(500);
  });

  it('reads no more of a list too long to be made than shows that it is', () => {
    const rows = (count: number): string =>
      Array.from({ length: count }, (_, at) => `${at + 1}강 제목 58분`).join('\n');
    const many = rows(300_000);
    const from = performance.now();
    const totals = syllabusTotals(parseLectureSyllabus(many, null).entries);
    expect(performance.now() - from).toBeLessThan(200);
    expect(totals.lectures).toBe(LECTURE_BATCH_MAX + 1);
    expect(isTooMany(totals)).toBe(true);
    expect(isTooMany(syllabusTotals(parseLectureSyllabus(rows(150), null).entries))).toBe(false);
    const chapters = Array.from({ length: 300 }, (_, at) => `${at + 1}장. 제목`).join('\n');
    expect(isTooMany(syllabusTotals(parseLectureSyllabus(chapters, null).entries))).toBe(true);
  });

  it('reads no line past the last of a paste whose lines make no lecture', () => {
    const lines = (count: number): string => '58분\n\n'.repeat(count);
    const from = performance.now();
    expect(parseLectureSyllabus(lines(300_000), null)).toEqual({ entries: [], isCut: true });
    // Some 10 ms, where all of them took 760: the bound is for a loaded machine.
    expect(performance.now() - from).toBeLessThan(200);

    const upTo = lines(LECTURE_SYLLABUS_MAX_LINES - 1);
    const whole = parseLectureSyllabus(`${upTo}1강 극한\r\n\n`, null);
    expect([whole.entries.length, whole.isCut]).toEqual([1, false]);
    const cut = parseLectureSyllabus(`${upTo}58분\n1강 극한`, null);
    expect(cut).toEqual({ entries: [], isCut: true });
  });

  it.each([
    ['empty lines', '\n'.repeat(20_000_000)],
    ['one line', '가'.repeat(20_000_000)],
  ])('looks at no more than its bound of %s before a lecture', (_name, before) => {
    const text = `${before}\n1강 극한`;
    const from = performance.now();
    const { entries, isCut } = parseLectureSyllabus(text, null);
    expect(performance.now() - from).toBeLessThan(500);
    expect(isCut).toBe(true);
    expect(entries.map(({ title }) => title.length)).toEqual(before.startsWith('\n') ? [] : [500]);
  });

  it('reads every preset whole: chapters with lectures, and an amount for each', () => {
    const presets = [
      m.course_bulk_preset_korean_list,
      m.course_bulk_preset_math_list,
      m.course_bulk_preset_english_list,
      m.course_bulk_preset_inquiry_list,
      m.course_bulk_preset_mock_list,
    ];
    for (const preset of presets) {
      const shapes = (['ko', 'en'] as const).map((locale) => {
        const { entries } = parseLectureSyllabus(preset({}, { locale }), null);
        expect(entries[0]?.kind).toBe('chapter');
        expect(entries.filter(({ kind, amount }) => kind === 'unit' && amount === null)).toEqual(
          [],
        );
        return entries.map(({ kind, amount, amountUnit }) => [kind, amount, amountUnit]);
      });
      expect(shapes[0]?.length).toBeGreaterThan(4);
      expect(shapes[0]).toEqual(shapes[1]);
    }
  });
});

describe('a numbered series', () => {
  const series = (some: Partial<LectureSeries>): string[] =>
    lectureSeries({
      from: 1,
      to: 2,
      name: '',
      amount: null,
      amountUnit: 'minutes',
      numbered: (number) => `${number}강`,
      ...some,
    }).map(({ title }) => title);

  it('counts under a name, around it, or by the number alone', () => {
    expect(series({ from: 9, to: 10, name: ' 뉴런 ' })).toEqual(['뉴런 09강', '뉴런 10강']);
    expect(series({ to: 100, name: 'N' })[0]).toBe('N 001강');
    expect(series({ name: '시즌1 #회' })).toEqual(['시즌1 01회', '시즌1 02회']);
    expect(series({ from: 9, to: 10 })).toEqual(['9강', '10강']);
  });

  it('is refused backwards, unnumbered and past the most made at once', () => {
    expect(seriesIssue(1, LECTURE_BATCH_MAX)).toBeUndefined();
    expect(seriesIssue(0, LECTURE_BATCH_MAX)).toBe('too_many');
    for (const [from, to] of [
      [3, 2],
      [-1, 2],
      [1.5, 2],
      [NaN, 2],
      [1, Infinity],
    ] as const) {
      expect(seriesIssue(from, to)).toBe('range');
      expect(series({ from, to })).toEqual([]);
    }
  });
});

it('adds up chapters, lectures and minutes, not pages', () => {
  const { entries } = parseLectureSyllabus('1장. 극한\n1강 뜻 58분\n2강 계산 75분\n3강 32쪽', null);
  expect(syllabusTotals(entries)).toEqual({ chapters: 1, lectures: 3, minutes: 133 });
});
