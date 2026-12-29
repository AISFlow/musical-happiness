/**
 * The entries of a catalog taken out of it: as Markdown, a line each, to paste into a page or
 * a card, and as a CSV file for a spreadsheet (`csvText`: its byte order mark, and no text a
 * spreadsheet would run as a formula).
 */
import { m } from '$lib/i18n/paraglide/messages.js';
import { CSV_BOM, csvText } from '$lib/logic/csv.ts';
import type { ExportCell } from '$lib/logic/properties.ts';
import { markdownText } from '$lib/logic/view-markdown.ts';
import type { CatalogEntry } from '$lib/state/catalog-types.ts';

import { googleMapsUrl, placed, starsText } from './catalog.ts';

/** `text` on one line, with what Markdown would read as markup escaped. */
export const plain = (text: string): string => markdownText(text.replace(/\s+/g, ' '), ' ');

/** `plain` where a line, an item or a heading begins: no mark of a list or a heading either. */
export const plainStart = (text: string): string =>
  plain(text)
    .replace(/^(\d+)([.)])/, '$1\\$2')
    .replace(/^[-+=#>]/, '\\$&');

function placeMarkdown(entry: CatalogEntry): string {
  const name = plain(entry.placeName || entry.region);
  if (!placed(entry)) return name;
  return `[${name || m.catalog_view_map()}](${googleMapsUrl(entry)})`;
}

/** `- **title** (subtitle) ★★★★½ — review · day · place · #tags`, what is not kept left out. */
function entryMarkdown(entry: CatalogEntry): string {
  const head = [
    `**${plain(entry.title)}**`,
    entry.subtitle.trim() && `(${plain(entry.subtitle)})`,
    starsText(entry.ratingHalf),
  ];
  const rest = [
    plain(entry.oneLiner),
    entry.experiencedOn,
    placeMarkdown(entry),
    entry.tags.map((tag) => `#${plain(tag)}`).join(' '),
  ];
  return `- ${[head.filter(Boolean).join(' '), rest.filter(Boolean).join(' · ')].filter(Boolean).join(' — ')}`;
}

/** The entries as a Markdown list under `title`, in the order given. */
export function catalogMarkdown(title: string, entries: readonly CatalogEntry[]): string {
  // `#` at the end of a heading closes it, and is not shown.
  const heading = plainStart(title).replace(/(?<=\s)#+$/, '\\$&');
  return `# ${heading}\n\n${entries.map(entryMarkdown).join('\n')}\n`;
}

/** How many rows of the file are one text. */
const ROWS_AT_ONCE = 500;

/**
 * The entries as a CSV file, `catalogName` naming the catalog each is in. Made of many texts: as
 * one, the notes of a full catalog may be longer than a text can be.
 */
export function catalogCsv(
  entries: readonly CatalogEntry[],
  catalogName: (entry: CatalogEntry) => string,
): Blob {
  const head: ExportCell[] = [
    m.catalog_entry_title(),
    m.catalog_csv_subtitle(),
    m.catalog_entry_catalog(),
    m.catalog_entry_rating(),
    m.catalog_entry_one_liner(),
    m.catalog_entry_day(),
    m.catalog_entry_place_name(),
    m.catalog_entry_region(),
    m.catalog_csv_latitude(),
    m.catalog_csv_longitude(),
    m.catalog_tag(),
    m.catalog_entry_notes(),
  ];
  const rowOf = (entry: CatalogEntry): ExportCell[] => [
    entry.title,
    entry.subtitle,
    catalogName(entry),
    entry.ratingHalf === null ? '' : entry.ratingHalf / 2,
    entry.oneLiner,
    entry.experiencedOn,
    entry.placeName,
    entry.region,
    entry.lat ?? '',
    entry.lng ?? '',
    entry.tags.join(', '),
    entry.notes,
  ];
  const parts = [csvText([head])];
  for (let from = 0; from < entries.length; from += ROWS_AT_ONCE) {
    const rows = csvText(entries.slice(from, from + ROWS_AT_ONCE).map(rowOf));
    // `csvText` begins every text as a file; this one goes on.
    parts.push(rows.slice(CSV_BOM.length));
  }
  return new Blob(parts, { type: 'text/csv;charset=utf-8' });
}
