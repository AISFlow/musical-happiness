/**
 * Flashcards as one HTML file made to be printed, on A4 or Letter as the printer has it:
 * a study sheet, each card with its answer, or a quiz sheet, whose blanks and answers are
 * left out and stand in a key at the end, on a page of their own.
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
.blank { font-weight: 700; white-space: nowrap; }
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

/**
 * The parts of a cloze card, those it asks for active. A card that asks for a deletion its
 * text does not have asks for all of them: a quiz never tells the answers it was to hide.
 */
function askedSegments(card: ExportedCard): ClozeSegment[] {
  const segments = parseClozeSegments(card.front, card.clozeIndex);
  if (segments.some((each) => each.kind === 'cloze' && each.active)) return segments;
  return segments.map((each) => (each.kind === 'cloze' ? { ...each, active: true } : each));
}

function clozeHtml(
  card: ExportedCard,
  asked: (hint: string | undefined, answer: string) => string,
) {
  return askedSegments(card)
    .map((each) => {
      if (each.kind === 'text') return shown(each.text);
      return each.active ? asked(each.hint, each.answer) : shown(each.answer);
    })
    .join('');
}

const marked = (answer: string): string => `<mark>${shown(answer)}</mark>`;

/** A card with its answer: the blanks of a cloze filled in, and marked. */
function studyItem(card: ExportedCard, words: StudySheet['words']): string {
  const answered = card.cloze
    ? textBlock(clozeHtml(card, (_, answer) => marked(answer))) + labelled(words.notes, card.back)
    : textBlock(shown(card.front)) + labelled(words.answer, card.back);
  return `<li>${answered}${labelled(words.quote, card.quote ?? '')}${detailLine(card.details)}</li>`;
}

/** What a card asks, and nothing else of it: its notes, source and tags may tell the answer. */
function quizItem(card: ExportedCard): string {
  if (!card.cloze) return `<li>${textBlock(shown(card.front))}<div class="lines"></div></li>`;
  const blank = (hint: string | undefined): string =>
    `<span class="blank">${hint === undefined ? BLANK : shown(`[${hint}]`)}</span>`;
  return `<li>${textBlock(clozeHtml(card, blank))}</li>`;
}

function keyItem(card: ExportedCard, words: StudySheet['words']): string {
  if (!card.cloze) return `<li>${textBlock(shown(card.back))}</li>`;
  const answers = askedSegments(card).flatMap((each) =>
    each.kind === 'cloze' && each.active ? [marked(each.answer)] : [],
  );
  return `<li>${textBlock(answers.join(' / '))}${labelled(words.notes, card.back)}</li>`;
}

/** `sheet` as one HTML file. */
export function studySheetHtml(sheet: StudySheet): string {
  const { cards, words } = sheet;
  const list = (item: (card: ExportedCard) => string): string =>
    `<ol>\n${cards.map(item).join('\n')}\n</ol>`;
  const body =
    sheet.mode === 'study'
      ? list((card) => studyItem(card, words))
      : `${list(quizItem)}\n<section class="key">\n<h2>${shown(words.key)}</h2>\n${list((card) => keyItem(card, words))}\n</section>`;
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
${detailLine([...sheet.details])}
</header>
<main>
${body}
</main>
</body>
</html>
`;
}
