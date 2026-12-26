/**
 * A review reckoned and written: its period on the reader's calendar, each
 * figure with what it leaves out, and the Markdown it makes of them, where a
 * name can be no markup and a part that could not be read says so.
 */
import { describe, expect, it } from 'vitest';

import { startOfDay, type CalendarDate } from '$lib/logic/dates.ts';
import {
  completedFigures,
  flashcardFigures,
  goalFigure,
  NAMED,
  overdueFigures,
  readingFigures,
  routineFigures,
  timeFigures,
  type ReviewFigures,
} from '$lib/logic/weekly-review-figures.ts';
import {
  reviewDocument,
  reviewMarkdown,
  type ReviewWords,
} from '$lib/logic/weekly-review-markdown.ts';
import { reviewSpan } from '$lib/logic/weekly-review-period.ts';
import {
  createCard,
  isCardTemplate,
  type Block,
  type Card,
  type Container,
  type PropertyValue,
} from '$lib/logic/wire.ts';

const SEOUL = 'Asia/Seoul';
const HOUR = 3_600_000;
const day = (text: string): CalendarDate => text as CalendarDate;
/** `hours` into a day in Seoul. */
const at = (text: string, hours = 12): number => startOfDay(day(text), SEOUL) + hours * HOUR;
/** Sunday; the week from Monday the 21st is under way to its last day. */
const TODAY = day('2026-12-27');
const WEEK = reviewSpan('thisWeek', TODAY, SEOUL, 1);

describe('the period of a review', () => {
  it.each([
    ['thisWeek', 1, '2026-12-21', '2026-12-27', '2026-12-27'],
    ['thisWeek', 7, '2026-12-27', '2027-01-02', '2026-12-27'],
    ['lastWeek', 1, '2026-12-14', '2026-12-20', '2026-12-20'],
    ['thisMonth', 1, '2026-12-01', '2026-12-31', '2026-12-27'],
    ['lastMonth', 1, '2026-11-01', '2026-11-30', '2026-11-30'],
  ] as const)('%s, weeks from day %i', (period, weekStart, first, last, yet) => {
    expect(reviewSpan(period, TODAY, SEOUL, weekStart)).toMatchObject({
      firstDay: first,
      lastDay: last,
      lastDayYet: yet,
    });
  });

  it('takes the month before from the last day of a longer one', () => {
    expect(reviewSpan('lastMonth', day('2027-03-31'), SEOUL, 1).lastDay).toBe('2027-02-28');
    expect(reviewSpan('lastMonth', day('2027-01-31'), SEOUL, 1).firstDay).toBe('2026-12-01');
  });
});

describe('completed cards', () => {
  const board = {
    id: 'b',
    title: 'Board',
    kind: 'board',
    cardProperties: [
      { id: 'status', name: 'Status', type: 'select', options: [] },
      { id: 'owner', name: 'Owner', type: 'person', options: [] },
      { id: 'team', name: 'Team', type: 'multiPerson', options: [] },
      { id: 'due', name: 'Due', type: 'date', options: [] },
      { id: 'finished', name: 'Completed', type: 'date', options: [] },
    ],
    dueDatePropertyId: 'due',
    doneWhen: { kind: 'select', propertyId: 'status', optionIds: ['done'] },
  } as unknown as Container;
  const cardOf = (
    title: string,
    properties: Record<string, PropertyValue>,
    updatedAt = at('2026-12-23'),
    isTemplate = false,
  ): Card => ({
    ...createCard({ type: 'card', fields: { properties, isTemplate } } as unknown as Block),
    id: title,
    title,
    updatedAt,
  });
  const mine = { status: 'done', owner: 'me' };
  const read = (cards: Card[], changes: Partial<Container> = {}, leftOut = 0) =>
    completedFigures(
      [{ board: { ...board, ...changes }, cards }],
      { boardsLeftOut: leftOut, boardsUnread: 0 },
      { userId: 'me', span: WEEK, timeZone: SEOUL },
    );

  it('are the reader’s own, done, on the day the board says they were', () => {
    const figures = read([
      cardOf('Dated', { ...mine, finished: { from: '2026-12-21' } }, at('2027-01-05')),
      cardOf('Dated before', { ...mine, finished: { from: '2026-12-20' } }),
      cardOf('Shared', { status: 'done', team: ['you', 'me'] }),
      cardOf('Not mine', { status: 'done', owner: 'you' }),
      cardOf('Nobody’s', { status: 'done' }),
      cardOf('Open', { status: 'todo', owner: 'me' }),
    ]);
    expect(figures.cards.map((card) => card.title)).toEqual(['Shared', 'Dated']);
    expect(figures).toMatchObject({ count: 2, undated: 1, boardsLeftOut: 0 });
  });

  it('are none on a board that does not say what done is, or of its templates', () => {
    expect(read([cardOf('Done', mine)], { doneWhen: null }, 1)).toMatchObject({
      count: 0,
      boardsLeftOut: 1,
    });
    const template = cardOf('Template', mine, at('2026-12-23'), true);
    expect(isCardTemplate(template)).toBe(true);
    expect(read([template]).count).toBe(0);
  });

  it('are counted past the ones that are named', () => {
    const many = Array.from({ length: NAMED + 5 }, (_, i) => cardOf(`Card ${i}`, mine));
    const figures = read(many);
    expect(figures.count).toBe(NAMED + 5);
    expect(figures.cards).toHaveLength(NAMED);
  });
});

describe('the other figures', () => {
  it('has as overdue what was due by the end of the period', () => {
    const card = (title: string, dueDate: string, overdueDays: number) => ({
      title,
      boardTitle: 'B',
      dueDate,
      overdueDays,
    });
    const cards = [
      card('This week', '2026-12-26', 1),
      card('Older', '2026-12-10', 17),
      card('Today', '2026-12-27', 0),
    ];
    // Cut after one that is not late: every late one is before it. Cut after a late one, maybe not.
    expect(overdueFigures(cards, true, WEEK)).toMatchObject({ count: 2, more: false });
    expect(overdueFigures(cards.slice(0, 2), true, WEEK)).toMatchObject({ count: 2, more: true });
    expect(overdueFigures(cards, false, WEEK).cards[0]?.title).toBe('Older');
    const lastWeek = reviewSpan('lastWeek', TODAY, SEOUL, 1);
    expect(overdueFigures(cards, false, lastWeek).cards.map((one) => one.title)).toEqual(['Older']);
  });

  it('counts of an entry the part that is in the period, and a running one up to now', () => {
    const entry = (startedAt: number, endedAt: number | null, targetTitle = '') => ({
      kind: 'work' as const,
      targetTitle,
      startedAt,
      endedAt,
    });
    const now = at('2026-12-27', 10);
    const figures = timeFigures(
      [
        entry(at('2026-12-20', 23), at('2026-12-21', 2), 'Over midnight'),
        { ...entry(at('2026-12-22', 9), at('2026-12-22', 10), 'Reading'), kind: 'study' },
        entry(now - HOUR, null),
        entry(at('2026-12-10', 9), at('2026-12-10', 10), 'Before'),
      ],
      WEEK,
      now,
    );
    expect(figures.totalMs).toBe(4 * HOUR);
    expect(figures.kinds).toEqual([
      { kind: 'work', ms: 3 * HOUR },
      { kind: 'study', ms: HOUR },
    ]);
    expect(figures.targets).toEqual([
      { title: 'Over midnight', ms: 2 * HOUR },
      { title: 'Reading', ms: HOUR },
    ]);
  });

  it('asks of a routine the days that have come since it was made', () => {
    const routine = {
      title: 'Run',
      kind: 'metric' as const,
      targetValue: 5,
      targetDaysPerWeek: 7,
      createdAt: at('2026-11-01'),
      logs: [
        { date: '2026-12-20', value: 9 },
        { date: '2026-12-21', value: 5 },
        { date: '2026-12-22', value: 4 },
        { date: '2026-12-23', value: 7 },
      ],
      currentWeeklyStreak: 3,
    };
    const midweek = reviewSpan('thisWeek', day('2026-12-23'), SEOUL, 1);
    const figures = routineFigures(
      [
        routine,
        { ...routine, title: 'New', createdAt: at('2026-12-23'), logs: [] },
        { ...routine, title: 'Archived', archivedAt: 1 },
        { ...routine, title: 'Later', createdAt: at('2026-12-25'), logs: [] },
      ],
      midweek,
      SEOUL,
    );
    expect(figures).toEqual([
      { title: 'Run', doneDays: 2, targetDays: 3, percent: 67, streakWeeks: 3 },
      { title: 'New', doneDays: 0, targetDays: 1, percent: 0, streakWeeks: 3 },
    ]);
  });

  it('measures a goal from the check-in before the period', () => {
    const point = (createdAt: number, progressPercent: number) => ({
      createdAt,
      progressPercent,
      status: 'on_track' as const,
    });
    const history = [
      point(at('2026-12-26'), 55.4),
      point(at('2026-12-15'), 40),
      point(at('2026-12-22'), 45),
    ];
    expect(goalFigure('Ship', history, WEEK)).toEqual({
      title: 'Ship',
      status: 'on_track',
      percent: 55,
      gained: 15,
      checkins: 2,
    });
    expect(goalFigure('First', history.slice(0, 1), WEEK)?.gained).toBeUndefined();
    expect(goalFigure('Quiet', [point(at('2026-12-01'), 10)], WEEK)).toBeUndefined();
  });

  it('says where flashcards and articles are more than were listed', () => {
    const cards = [{ lastReviewAt: at('2026-12-21', 0) }, { lastReviewAt: null }];
    expect(flashcardFigures(cards, 2, WEEK)).toEqual({ count: 1, more: false });
    expect(flashcardFigures(cards, 900, WEEK).more).toBe(true);
    const item = (title: string, isRead: boolean, updatedAt: number) => ({
      title,
      isRead,
      updatedAt,
    });
    const read = readingFigures(
      [
        item('First', true, at('2026-12-22')),
        item('Newest', true, at('2026-12-24')),
        item('Unread', false, at('2026-12-24')),
        item('Before', true, at('2026-12-01')),
      ],
      false,
      WEEK,
    );
    expect(read).toEqual({ count: 2, more: false, titles: ['Newest', 'First'] });
  });
});

describe('the Markdown of a review', () => {
  const PARTS = {
    completed: 'Completed cards',
    overdue: 'Overdue cards',
    time: 'Time',
    routines: 'Routines',
    goals: 'Goals',
    flashcards: 'Flashcards',
    reading: 'Articles',
  };
  const words: ReviewWords = {
    cards: 'Cards',
    completed: (count) => `Completed: ${count}`,
    overdue: (count) => `Overdue: ${count}`,
    due: (on) => `due ${on}`,
    undated: (count) => `${count} undated`,
    boardsLeftOut: (count) => `${count} boards left out`,
    boardsUnread: (count) => `${count} boards unread`,
    time: 'Time',
    total: (duration) => `Total: ${duration}`,
    duration: (ms) => `${ms / HOUR}h`,
    kind: (kind) => kind,
    routines: 'Routines',
    routine: ({ doneDays, targetDays, percent }) => `${doneDays}/${targetDays} (${percent}%)`,
    goals: 'Goals',
    goal: (status, percent) => `${status}, ${percent}%`,
    gained: (points) => `${points} points`,
    goalsLeftOut: (count) => `${count} goals left out`,
    learning: 'Learning',
    flashcards: (count) => `Flashcards: ${count}`,
    reading: (count) => `Articles: ${count}`,
    nothing: 'Nothing',
    parts: PARTS,
    notRead: (part) => `${part} not read`,
    notCounted: (part) => `${part} not counted`,
    untitled: 'Untitled',
    reflection: 'Reflection',
    prompts: ['Went well:', 'Next:'],
    day: (text) => text,
  };
  const ready = <T>(value: T) => ({ status: 'ready' as const, value });
  const absent = { status: 'absent' } as const;
  const failed = { status: 'failed' } as const;
  const figures: ReviewFigures = {
    completed: ready({
      count: 2,
      cards: [
        { title: '[x](https://evil.test) *bold*', board: 'A|B', day: day('2026-12-22') },
        { title: ' ', board: 'Plan', day: day('2026-12-21') },
      ],
      undated: 1,
      boardsLeftOut: 0,
      boardsUnread: 3,
    }),
    overdue: ready({
      count: 1,
      more: true,
      cards: [{ title: 'Late\n# not a heading', board: 'Plan', day: day('2026-12-20') }],
    }),
    time: ready({
      totalMs: 3 * HOUR,
      kinds: [{ kind: 'work', ms: 3 * HOUR }],
      targets: [{ title: 'Paper', ms: 2 * HOUR }],
    }),
    routines: ready([{ title: 'Run', doneDays: 2, targetDays: 3, percent: 67, streakWeeks: 1 }]),
    goals: ready({
      goals: [
        { title: 'Ship', status: 'at_risk', percent: 30, gained: -5, checkins: 1 },
        { title: 'New', status: 'on_track', percent: 10, gained: undefined, checkins: 1 },
      ],
      leftOut: 2,
    }),
    flashcards: ready({ count: 500, more: true }),
    reading: ready({ count: 1, more: false, titles: ['A `code` title'] }),
  };

  it('writes every part under its heading, each name as the text it is', () => {
    expect(reviewMarkdown(figures, words)).toBe(
      [
        '## Cards',
        '',
        '- Completed: 2',
        '  - \\[x\\](https://evil.test) \\*bold\\* (A\\|B)',
        '  - Untitled (Plan)',
        '  - _1 undated_',
        '  - _3 boards unread_',
        '- Overdue: 1+',
        '  - Late # not a heading (Plan): due 2026-12-20',
        '',
        '## Time',
        '',
        '- Total: 3h',
        '  - work: 3h',
        '- Paper: 2h',
        '',
        '## Routines',
        '',
        '- Run: 2/3 (67%)',
        '',
        '## Goals',
        '',
        '- Ship: at_risk, 30% (-5 points)',
        '- New: on_track, 10%',
        '- _2 goals left out_',
        '',
        '## Learning',
        '',
        '- Flashcards: 500+',
        '- Articles: 1',
        '  - A \\`code\\` title',
        '',
        '## Reflection',
        '',
        '- Went well:',
        '- Next:',
        '',
      ].join('\n'),
    );
  });

  it('leaves out what the workspace has none of, and says what could not be read', () => {
    const text = reviewMarkdown(
      {
        completed: failed,
        overdue: failed,
        time: ready({ totalMs: 0, kinds: [], targets: [] }),
        routines: absent,
        goals: absent,
        flashcards: absent,
        reading: failed,
      },
      words,
    );
    expect(text).toContain('- _Completed cards not read_\n- _Overdue cards not read_');
    expect(text).toContain('## Time\n\n- Nothing');
    expect(text).toContain('## Learning\n\n- _Articles not read_');
    expect(text).not.toContain('## Routines');
    expect(text).not.toContain('## Goals');
  });

  it('gives no number where a list was cut before any was found', () => {
    const cut = { count: 0, more: true };
    const text = reviewMarkdown(
      { ...figures, flashcards: ready(cut), reading: ready({ ...cut, titles: [] }) },
      words,
    );
    expect(text).toContain('- _Flashcards not counted_\n- _Articles not counted_');
    expect(text).not.toContain('0+');
  });

  it('is headed by its title and its workspace where it stands alone', () => {
    expect(reviewDocument('Week *52*', 'Team_', 'body\n')).toBe(
      '# Week \\*52\\*\n\nTeam\\_\n\nbody\n',
    );
  });
});
