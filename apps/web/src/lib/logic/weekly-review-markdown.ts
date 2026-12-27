/**
 * A review as Markdown, for a journal entry or the clipboard. Its words are
 * the reader's language's and come in from outside; the names in it are other
 * people's texts, so each is escaped (`markdownText`).
 */
import type { CheckinStatus } from './goal-wire.ts';
import type { TimeEntryKind } from './time.ts';
import { markdownText } from './view-markdown.ts';
import type {
  CompletedFigures,
  CountedFigure,
  GoalFigure,
  GoalFigures,
  NamedCard,
  OverdueFigures,
  ReadingFigures,
  ReviewFigures,
  ReviewPart,
  RoutineFigure,
  TimeFigures,
} from './weekly-review-figures.ts';

export interface ReviewWords {
  readonly cards: string;
  readonly completed: (count: string) => string;
  readonly overdue: (count: string) => string;
  readonly due: (day: string) => string;
  readonly undated: (count: number) => string;
  readonly boardsLeftOut: (count: number) => string;
  readonly boardsUnread: (count: number) => string;
  readonly time: string;
  readonly total: (duration: string) => string;
  readonly duration: (ms: number) => string;
  readonly kind: (kind: TimeEntryKind) => string;
  readonly routines: string;
  readonly routine: (figure: Omit<RoutineFigure, 'title'>) => string;
  readonly goals: string;
  readonly goal: (status: CheckinStatus, percent: number) => string;
  readonly gained: (points: string) => string;
  readonly goalsLeftOut: (count: number) => string;
  readonly learning: string;
  readonly flashcards: (count: string) => string;
  readonly reading: (count: string) => string;
  readonly nothing: string;
  /** What each part of a review is called, for the line of one that could not be read. */
  readonly parts: Readonly<Record<keyof ReviewFigures, string>>;
  readonly notRead: (part: string) => string;
  /** The line of a part whose list was cut before any of what it counts was found. */
  readonly notCounted: (part: string) => string;
  readonly untitled: string;
  readonly reflection: string;
  readonly prompts: readonly string[];
  readonly day: (day: string) => string;
}

/** What is counted, `12+` where there may be more; none where nothing was found in a part of it. */
const counted = ({ count, more }: CountedFigure): string | undefined =>
  more ? (count > 0 ? `${count}+` : undefined) : String(count);

/** The line of a figure that may be of a part alone: that none was found there says nothing. */
function countLine(
  figure: CountedFigure,
  part: string,
  write: (count: string) => string,
  words: ReviewWords,
): string {
  const count = counted(figure);
  return count === undefined ? `- _${words.notCounted(part)}_` : `- ${write(count)}`;
}

const named = (title: string, words: ReviewWords): string =>
  markdownText(title, ' ') || words.untitled;

const under = (lines: readonly string[]): string[] => lines.map((line) => `  - ${line}`);

/** The lines of a part: none where the workspace has none, and one that says so where it failed. */
function linesOf<T>(
  part: ReviewPart<T>,
  notRead: string,
  write: (value: T) => readonly string[],
): readonly string[] | undefined {
  if (part.status === 'absent') return undefined;
  return part.status === 'failed' ? [`- _${notRead}_`] : write(part.value);
}

/** A heading and what its parts say under it; undefined where the workspace has none of them. */
function section(
  heading: string,
  parts: readonly (readonly string[] | undefined)[],
  words: ReviewWords,
): string | undefined {
  const present = parts.filter((lines) => lines !== undefined);
  if (present.length === 0) return undefined;
  const lines = present.flat();
  return [`## ${heading}`, '', ...(lines.length > 0 ? lines : [`- ${words.nothing}`])].join('\n');
}

const cardLine = (card: NamedCard, words: ReviewWords): string =>
  `${named(card.title, words)} (${named(card.board, words)})`;

function completedLines(figures: CompletedFigures, words: ReviewWords): string[] {
  return [
    `- ${words.completed(String(figures.count))}`,
    ...under(figures.cards.map((card) => cardLine(card, words))),
    ...under(figures.undated > 0 ? [`_${words.undated(figures.undated)}_`] : []),
    ...under(figures.boardsLeftOut > 0 ? [`_${words.boardsLeftOut(figures.boardsLeftOut)}_`] : []),
    ...under(figures.boardsUnread > 0 ? [`_${words.boardsUnread(figures.boardsUnread)}_`] : []),
  ];
}

function overdueLines(figures: OverdueFigures, words: ReviewWords): string[] {
  return [
    countLine(figures, words.parts.overdue, words.overdue, words),
    ...under(
      figures.cards.map((card) => `${cardLine(card, words)}: ${words.due(words.day(card.day))}`),
    ),
  ];
}

function timeLines(figures: TimeFigures, words: ReviewWords): string[] {
  if (figures.totalMs === 0) return [];
  return [
    `- ${words.total(words.duration(figures.totalMs))}`,
    ...under(figures.kinds.map(({ kind, ms }) => `${words.kind(kind)}: ${words.duration(ms)}`)),
    ...figures.targets.map(({ title, ms }) => `- ${named(title, words)}: ${words.duration(ms)}`),
  ];
}

function goalLine(figure: GoalFigure, words: ReviewWords): string {
  const points =
    figure.gained === undefined
      ? ''
      : ` (${words.gained(figure.gained > 0 ? `+${figure.gained}` : String(figure.gained))})`;
  return `- ${named(figure.title, words)}: ${words.goal(figure.status, figure.percent)}${points}`;
}

function goalLines(figures: GoalFigures, words: ReviewWords): string[] {
  return [
    ...figures.goals.map((goal) => goalLine(goal, words)),
    ...(figures.leftOut > 0 ? [`- _${words.goalsLeftOut(figures.leftOut)}_`] : []),
  ];
}

function readingLines(figures: ReadingFigures, words: ReviewWords): string[] {
  return [
    countLine(figures, words.parts.reading, words.reading, words),
    ...under(figures.titles.map((title) => named(title, words))),
  ];
}

/** The body of a review, without its title: an entry of a journal has one of its own. */
export function reviewMarkdown(figures: ReviewFigures, words: ReviewWords): string {
  const notRead = (part: keyof ReviewFigures): string => words.notRead(words.parts[part]);
  const sections = [
    section(
      words.cards,
      [
        linesOf(figures.completed, notRead('completed'), (value) => completedLines(value, words)),
        linesOf(figures.overdue, notRead('overdue'), (value) => overdueLines(value, words)),
      ],
      words,
    ),
    section(
      words.time,
      [linesOf(figures.time, notRead('time'), (value) => timeLines(value, words))],
      words,
    ),
    section(
      words.routines,
      [
        linesOf(figures.routines, notRead('routines'), (value) =>
          value.map((routine) => `- ${named(routine.title, words)}: ${words.routine(routine)}`),
        ),
      ],
      words,
    ),
    section(
      words.goals,
      [linesOf(figures.goals, notRead('goals'), (value) => goalLines(value, words))],
      words,
    ),
    section(
      words.learning,
      [
        linesOf(figures.flashcards, notRead('flashcards'), (value) => [
          countLine(value, words.parts.flashcards, words.flashcards, words),
        ]),
        linesOf(figures.reading, notRead('reading'), (value) => readingLines(value, words)),
      ],
      words,
    ),
    [`## ${words.reflection}`, '', ...words.prompts.map((prompt) => `- ${prompt}`)].join('\n'),
  ];
  return `${sections.filter((one) => one !== undefined).join('\n\n')}\n`;
}

/** The whole review to paste somewhere else: its title, whose review it is of, and the body. */
export function reviewDocument(title: string, workspace: string, body: string): string {
  return `# ${markdownText(title, ' ')}\n\n${markdownText(workspace, ' ')}\n\n${body}`;
}
