/**
 * The response letter as one HTML file made to be printed: the cover letter, a table of
 * every comment with how far it is answered and where, the comments with their responses and
 * the changes made to the manuscript, and the papers they cite. It asks for nothing else, and
 * runs nothing: what people wrote is text in it (`shown`), never in a tag or its attributes,
 * and its own policy refuses a script, a request and a form wherever the file is opened.
 *
 * A citation of a paper that is known (`[@kim2026attention, p. 3]`) reads as its number in
 * the references (`[1, p. 3]`), numbered as they are met; any other stays as it was written,
 * beside a known one too (`[1; @gone]`).
 */
import { findCitations } from '$lib/editor/citations.ts';
import { escapeXml } from '$lib/logic/xml.ts';

import {
  itemHeading,
  manuscriptLine,
  paragraphsOf,
  writable,
  type Letter,
  type LetterItem,
} from './letter.ts';

/** The references of a letter by the key each is cited by, in lower case: a key is one in any case. */
export type References = ReadonlyMap<string, string>;

const POLICY = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'";

/** Drawn in the ink and on the paper of whoever opens it (`CanvasText`, `Canvas`), and shades of them. */
const STYLE = `
:root { --rnr-ink: CanvasText; --rnr-muted: color-mix(in srgb, CanvasText 72%, Canvas); --rnr-rule: color-mix(in srgb, CanvasText 50%, Canvas); --rnr-tint: color-mix(in srgb, CanvasText 6%, Canvas); }
@page { size: A4; margin: 22mm 20mm 24mm; @bottom-center { content: counter(page) " / " counter(pages); font-size: 9pt; } }
* { box-sizing: border-box; }
body { margin: 0 auto; padding: 2.5rem 1.25rem; max-width: 46rem; color: var(--rnr-ink); background: Canvas; font: 11pt/1.6 "Times New Roman", Times, "Noto Serif KR", "Nanum Myeongjo", Batang, serif; overflow-wrap: anywhere; }
h1, h2, h3, h4, th, dt, .rnr-label { font-family: "Helvetica Neue", Arial, "Noto Sans KR", "Malgun Gothic", sans-serif; line-height: 1.35; }
h1 { margin: 0 0 1rem; font-size: 20pt; }
h2 { margin: 2rem 0 .75rem; padding-bottom: .25rem; border-bottom: 1.5pt solid var(--rnr-ink); font-size: 14pt; }
h3 { margin: 1.5rem 0 .5rem; font-size: 12pt; }
h4 { margin: 0 0 .5rem; font-size: 10.5pt; }
p { margin: 0 0 .6rem; }
a { color: inherit; }
dl { display: grid; grid-template-columns: max-content minmax(0, 1fr); align-items: baseline; gap: .25rem 1rem; margin: 0; }
dt, .rnr-label { font-size: 9pt; font-weight: 700; color: var(--rnr-muted); }
dd { margin: 0; }
table { width: 100%; border-collapse: collapse; font-size: 9.5pt; }
th, td { padding: .35rem .5rem; border: .5pt solid var(--rnr-rule); text-align: left; vertical-align: top; }
th { background: var(--rnr-tint); overflow-wrap: normal; }
blockquote { margin: 0 0 .75rem; padding: .5rem .75rem; border-left: 2.5pt solid var(--rnr-rule); background: var(--rnr-tint); }
blockquote p:last-child { margin-bottom: 0; }
.rnr-item { margin: 0 0 1.25rem; }
.rnr-changes { border-left-style: double; background: none; font-style: italic; }
.rnr-unanswered { color: var(--rnr-muted); font-style: italic; }
ol { padding-left: 1.75rem; }
@media print {
  body { padding: 0; max-width: none; print-color-adjust: exact; -webkit-print-color-adjust: exact; }
  h1, h2, h3, h4, .rnr-label { break-after: avoid; }
  .rnr-item, tr, li { break-inside: avoid; }
  thead { display: table-header-group; }
  p { orphans: 3; widows: 3; }
}
`;

/** `text` as it reads in the page: no character of it is markup. */
const shown = (text: string): string => escapeXml(Array.from(text).filter(writable).join(''));

/** Numbers the papers as they are cited, and writes the letter's texts with the numbers in them. */
class Numbered {
  /** The references met so far, in the order of their numbers. */
  readonly cited: string[] = [];
  readonly #references: References;

  constructor(references: References) {
    this.#references = references;
  }

  #number(reference: string): number {
    const at = this.cited.indexOf(reference);
    return at === -1 ? this.cited.push(reference) : at + 1;
  }

  /** `text` with the papers it cites by their numbers. */
  #line(text: string): string {
    let [out, from] = ['', 0];
    for (const { start, end, items } of findCitations(text)) {
      const references = items.map(({ key }) => this.#references.get(key.toLowerCase()));
      if (references.every((reference) => reference === undefined)) continue;
      const written = text.slice(start + 1, end - 1).split(';');
      const read = references.map((reference, at) =>
        reference === undefined
          ? written[at]?.trim()
          : [String(this.#number(reference)), items[at]?.locator].filter(Boolean).join(', '),
      );
      out += `${text.slice(from, start)}[${read.join('; ')}]`;
      from = end;
    }
    return out + text.slice(from);
  }

  paragraphs(text: string): string {
    return paragraphsOf(text)
      .map((one) => `<p>${shown(this.#line(one)).replaceAll('\n', '<br>')}</p>`)
      .join('\n');
  }
}

function itemHtml(item: LetterItem, id: string, { words }: Letter, texts: Numbered): string {
  const label = (text: string): string => `<p class="rnr-label">${shown(text)}</p>`;
  const out = [
    `<article class="rnr-item" id="${id}">`,
    `<h4>${shown(itemHeading(item))}</h4>`,
    label(words.comment),
    `<blockquote>${texts.paragraphs(item.comment)}</blockquote>`,
    label(words.response),
    texts.paragraphs(item.response) || `<p class="rnr-unanswered">${shown(item.unanswered)}</p>`,
  ];
  if (item.changes.trim() !== '') {
    out.push(
      label(words.changes),
      `<blockquote class="rnr-changes">${texts.paragraphs(item.changes)}</blockquote>`,
    );
  }
  if (item.location) out.push(label(words.location), `<p>${shown(item.location)}</p>`);
  return [...out, '</article>'].join('\n');
}

function summaryHtml({ words, groups }: Letter, ids: ReadonlyMap<LetterItem, string>): string {
  const heads = [words.print.source, words.print.item, words.print.status, words.location];
  const rows = groups.flatMap(({ heading, items }) =>
    items.map((item) => {
      const code = `<a href="#${ids.get(item) ?? ''}">${shown(item.code || item.title)}</a>`;
      const cells = [shown(heading), code, shown(item.status || '—'), shown(item.location || '—')];
      return `<tr>${cells.map((cell) => `<td>${cell}</td>`).join('')}</tr>`;
    }),
  );
  return [
    `<table><thead><tr>${heads.map((one) => `<th scope="col">${shown(one)}</th>`).join('')}</tr></thead>`,
    `<tbody>${rows.join('\n')}</tbody></table>`,
  ].join('\n');
}

/** The letter as an HTML file, with the papers of `references` that it cites. */
export function letterHtml(letter: Letter, references: References): string {
  const { meta, words, groups } = letter;
  const texts = new Numbered(references);
  const ids = new Map(
    groups.flatMap(({ items }) => items).map((item, at) => [item, `item-${String(at + 1)}`]),
  );
  const details = [
    [words.journal, meta.journal.trim()],
    [words.manuscript, manuscriptLine(meta)],
    [words.round, words.rounds[meta.round]],
  ].filter(([, value]) => value !== '');
  const section = (heading: string, body: string): string =>
    body && `<section>\n<h2>${shown(heading)}</h2>\n${body}\n</section>`;
  const opening = section(words.print.cover, texts.paragraphs(meta.opening));
  const points = groups.map(({ heading, items }) =>
    [
      `<h3>${shown(heading)}</h3>`,
      ...items.map((item) => itemHtml(item, ids.get(item) ?? '', letter, texts)),
    ].join('\n'),
  );
  const cited = texts.cited.map((one) => `<li>${shown(one)}</li>`).join('\n');
  return `<!doctype html>
<html lang="${meta.language}">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${POLICY}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${shown([words.title, manuscriptLine(meta)].filter(Boolean).join(' — '))}</title>
<style>${STYLE}</style>
</head>
<body>
<header>
<h1>${shown(words.title)}</h1>
<dl>${details.map(([name = '', value = '']) => `<dt>${shown(name)}</dt><dd>${shown(value)}</dd>`).join('\n')}</dl>
</header>
${[
  opening,
  section(words.print.summary, summaryHtml(letter, ids)),
  section(words.print.points, points.join('\n')),
  section(words.print.references, cited && `<ol>${cited}</ol>`),
]
  .filter(Boolean)
  .join('\n')}
</body>
</html>
`;
}
