/**
 * Flashcards as one HTML file made to be printed, on A4 or Letter as the printer has it:
 * a study sheet, each card with its answer, or a quiz sheet, whose blanks and answers are
 * left out and stand in a key at the end, on a page of their own. The cloze cards of one text
 * are one question of a quiz.
 *
 * The file asks for nothing and runs nothing: what a card says is text in it (`shown`),
 * never in a tag or its attributes, and its own policy refuses a script, a request and a
 * form wherever it is opened. A formula stays as it was written (`$…$`): what draws one
 * needs fonts, which the file would have to fetch.
 */
import { parseClozeSegments, type ClozeSegment } from './fsrs-cloze.ts';
import type { Detail, ExportedCard } from './fsrs-export.ts';
import { escapeXml } from './xml.ts';

export type SheetMode = 'study' | 'quiz';

export interface StudySheet {
  readonly mode: SheetMode;
  readonly title: string;
  /** The language of its words, `en` or `ko`. */
  readonly lang: string;
  readonly details: readonly Detail[];
  readonly cards: readonly ExportedCard[];
  readonly words: {
    readonly answer: string;
    readonly notes: string;
    readonly quote: string;
    readonly key: string;
  };
}

/** What stands for a blank without a hint. */
export const BLANK = '_____';

const POLICY = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";

/** Drawn in the ink and on the paper of whoever opens it (`CanvasText`, `Canvas`), and shades of them. */
const STYLE = `
:root { --ink: CanvasText; --muted: color-mix(in srgb, CanvasText 70%, Canvas); --rule: color-mix(in srgb, CanvasText 45%, Canvas); --tint: color-mix(in srgb, CanvasText 10%, Canvas); }
@page { margin: 18mm 16mm; }
* { box-sizing: border-box; }
body { margin: 0 auto; padding: 2rem 1.25rem; max-width: 46rem; color: var(--ink); background: Canvas; font: 11pt/1.55 "Helvetica Neue", Arial, "Noto Sans KR", "Malgun Gothic", sans-serif; overflow-wrap: anywhere; }
header { margin-bottom: 1.25rem; padding-bottom: .75rem; border-bottom: 1.5pt solid var(--ink); }
h1 { margin: 0 0 .25rem; font-size: 18pt; line-height: 1.3; }
h2 { margin: 0 0 .75rem; font-size: 14pt; }
p { margin: 0; }
.text { white-space: pre-wrap; }
.about, .label { font-size: 9pt; color: var(--muted); }
.label { margin-top: .5rem; font-weight: 700; }
ol { margin: 0; padding: 0; list-style: none; counter-reset: card; }
li { position: relative; padding: .75rem 0 .75rem 2.5rem; border-bottom: .5pt solid var(--rule); counter-increment: card; }
li::before { content: counter(card) "."; position: absolute; left: 0; font-weight: 700; }
mark { padding: 0 .2em; color: inherit; background: var(--tint); border-bottom: 1pt solid var(--ink); font-weight: 700; }
.blank, .hint { font-weight: 700; }
.blank { white-space: nowrap; }
.lines { height: 3.5rem; border-bottom: .5pt dashed var(--rule); }
.key { margin-top: 2rem; }
@media print {
  body { padding: 0; max-width: none; print-color-adjust: exact; -webkit-print-color-adjust: exact; }
  li { break-inside: avoid; }
  h1, h2, .label { break-after: avoid; }
  p { orphans: 3; widows: 3; }
  .key { margin-top: 0; break-before: page; }
}
`;

/** `text` as it reads in the page: no character of it is markup. */
const shown = (text: string): string => escapeXml(text.replace(/\r\n?/g, '\n'));

const textBlock = (html: string): string => `<p class="text" dir="auto">${html}</p>`;

const labelled = (label: string, text: string): string =>
  text.trim() === '' ? '' : `<p class="label">${shown(label)}</p>${textBlock(shown(text))}`;

const detailLine = (details: readonly Detail[]): string =>
  details.length === 0
    ? ''
    : `<p class="about">${details.map(([name, value]) => shown(`${name}: ${value}`)).join(' · ')}</p>`;

/** An answer to tell from another one, whatever its case, its spacing and the form of its letters. */
const plain = (answer: string): string =>
  answer.normalize('NFKC').replace(/\s+/gu, ' ').trim().toLowerCase();

/**
 * The parts of the cloze text `front`, those that `asks` names active, and those whose answer
 * is among `tested`. Where `asks` names one the text does not have, all are: a quiz never
 * tells the answers it was to hide.
 */
function askedSegments(
  front: string,
  asks: ReadonlySet<number>,
  tested: ReadonlySet<string> = new Set(),
): ClozeSegment[] {
  const segments = parseClozeSegments(front);
  const has = new Set(segments.map((each) => (each.kind === 'cloze' ? each.index : 0)));
  const all = [...asks].some((index) => !has.has(index));
  return segments.map((each) => {
    if (each.kind === 'text') return each;
    return { ...each, active: all || asks.has(each.index) || tested.has(plain(each.answer)) };
  });
}

const activeAnswers = (segments: readonly ClozeSegment[]): string[] =>
  segments.flatMap((each) => (each.kind === 'cloze' && each.active ? [each.answer] : []));

const clozeHtml = (
  segments: readonly ClozeSegment[],
  asked: (hint: string | undefined, answer: string) => string,
): string =>
  segments
    .map((each) => {
      if (each.kind === 'text') return shown(each.text);
      return each.active ? asked(each.hint, each.answer) : shown(each.answer);
    })
    .join('');

/**
 * What a quiz asks: a card, or the cloze cards of one text together. Each of those hides its
 * own deletion and shows the others, which on one sheet would tell one another's answers.
 */
interface Question {
  readonly card: ExportedCard;
  readonly asks: Set<number>;
  readonly notes: Set<string>;
}

function questionsOf(cards: readonly ExportedCard[]): Question[] {
  const questions: Question[] = [];
  const byText = new Map<string, Question>();
  for (const card of cards) {
    const same = card.cloze ? byText.get(card.front) : undefined;
    if (same) {
      same.asks.add(card.clozeIndex);
      same.notes.add(card.back);
      continue;
    }
    const question = { card, asks: new Set([card.clozeIndex]), notes: new Set([card.back]) };
    questions.push(question);
    if (card.cloze) byText.set(card.front, question);
  }
  return questions;
}

/**
 * The answers the clozes of a quiz ask for. A card shows the deletions it does not ask for,
 * and a sibling whose text was reworded is a question of its own: what one of them asks for
 * is hidden in all of them.
 */
const testedAnswers = (questions: readonly Question[]): Set<string> =>
  new Set(
    questions
      .filter(({ card }) => card.cloze)
      .flatMap(({ card, asks }) => activeAnswers(askedSegments(card.front, asks)))
      .map(plain),
  );

const marked = (answer: string): string => `<mark>${shown(answer)}</mark>`;

/** A card with its answer: the blanks of a cloze filled in, and marked. */
function studyItem(card: ExportedCard, words: StudySheet['words']): string {
  const segments = card.cloze ? askedSegments(card.front, new Set([card.clozeIndex])) : [];
  const answered = card.cloze
    ? textBlock(clozeHtml(segments, (_, answer) => marked(answer))) +
      labelled(words.notes, card.back)
    : textBlock(shown(card.front)) + labelled(words.answer, card.back);
  return `<li>${answered}${labelled(words.quote, card.quote ?? '')}${detailLine(card.details)}</li>`;
}

/** What is asked, and nothing else of the card: its notes, source and tags may tell the answer. */
function quizItem({ card, asks }: Question, tested: ReadonlySet<string>): string {
  if (!card.cloze) return `<li>${textBlock(shown(card.front))}<div class="lines"></div></li>`;
  const blank = (hint: string | undefined): string =>
    hint === undefined
      ? `<span class="blank">${BLANK}</span>`
      : `<span class="hint">${shown(`[${hint}]`)}</span>`;
  return `<li>${textBlock(clozeHtml(askedSegments(card.front, asks, tested), blank))}</li>`;
}

function keyItem(
  { card, asks, notes }: Question,
  tested: ReadonlySet<string>,
  words: StudySheet['words'],
): string {
  if (!card.cloze) return `<li>${textBlock(shown(card.back))}</li>`;
  const answers = activeAnswers(askedSegments(card.front, asks, tested)).map(marked);
  const noted = labelled(words.notes, [...notes].filter(Boolean).join('\n'));
  return `<li>${textBlock(answers.join(' / '))}${noted}</li>`;
}

/** `sheet` as one HTML file. */
export function studySheetHtml(sheet: StudySheet): string {
  const { cards, words } = sheet;
  const list = (items: readonly string[]): string => `<ol>\n${items.join('\n')}\n</ol>`;
  const quiz = (): string => {
    const questions = questionsOf(cards);
    const tested = testedAnswers(questions);
    const asked = list(questions.map((question) => quizItem(question, tested)));
    const key = list(questions.map((question) => keyItem(question, tested, words)));
    return `${asked}\n<section class="key">\n<h2>${shown(words.key)}</h2>\n${key}\n</section>`;
  };
  const body = sheet.mode === 'study' ? list(cards.map((card) => studyItem(card, words))) : quiz();
  return `<!doctype html>
<html lang="${shown(sheet.lang)}">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${POLICY}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${shown(sheet.title)}</title>
<style>${STYLE}</style>
</head>
<body>
<header>
<h1>${shown(sheet.title)}</h1>
${detailLine(sheet.details)}
</header>
<main>
${body}
</main>
</body>
</html>
`;
}
