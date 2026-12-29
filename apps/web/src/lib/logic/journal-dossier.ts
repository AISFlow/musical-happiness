/**
 * Entries of a journal as a file for the record: a dossier in Markdown (what it holds, a
 * table of contents, the entries oldest first, and an index of their tags and references), or
 * the rows of a table of them. The words, the times and each text as Markdown are the
 * caller's; a title, a tag or a name is written here so that it reads as it is and marks nothing.
 */
import type { BodyNode } from './body-nodes.ts';
import type { Named } from './journal-index.ts';
import type { ExportCell } from './properties.ts';
import { markdownText } from './view-markdown.ts';

export interface DossierEntry {
  readonly id: string;
  readonly title: string;
  /** When it was recorded and last changed, as they are written. */
  readonly recorded: string;
  readonly updated: string;
  readonly author: string | undefined;
  readonly sealCount: number;
  readonly tags: readonly Named[];
  readonly references: readonly Named[];
  /** Its text as Markdown, from its blocks as a dossier has them (`dossierBlocks`). */
  readonly markdown: string;
}

export interface Dossier {
  readonly title: string;
  /** What is said of the whole, a line each. */
  readonly facts: readonly string[];
  /** Oldest first. */
  readonly entries: readonly DossierEntry[];
}

export interface DossierWords {
  readonly contents: string;
  readonly entries: string;
  readonly tagIndex: string;
  readonly referenceIndex: string;
  readonly tags: string;
  readonly references: string;
  readonly author: (name: string) => string;
  readonly sealed: (count: number) => string;
}

/** The level an entry's own title has: the headings of its text start one below. */
const ENTRY_LEVEL = 3;
/** Markdown has no heading below it. */
const LOWEST_LEVEL = 6;

const plain = (text: string): string => markdownText(text, ' ');
const tagText = ({ label }: Named): string => plain(`#${label}`);
const referenceText = ({ label }: Named): string => `[[${plain(label)}]]`;
const anchor = (index: number): string => `entry-${index + 1}`;

/** What a picture or a file of a text is called, and its address where it is still there. */
export interface DossierFile {
  readonly name: string;
  readonly href: string | undefined;
}

/** A link to a file, by what a picture says of itself or by its name; one that is gone is words. */
function fileLine({ attrs }: BodyNode, { name, href }: DossierFile): BodyNode {
  if (href === undefined) return { type: 'paragraph', content: [{ type: 'text', text: name }] };
  const alt = typeof attrs?.alt === 'string' ? attrs.alt.trim() : '';
  return { type: 'bookmarkCard', attrs: { title: alt || name, url: href } };
}

/**
 * The blocks of a text as a dossier has them: its headings stay below the title of its entry,
 * and a picture or a file, which the dossier does not hold, is a link to it.
 */
export function dossierBlocks(
  blocks: readonly BodyNode[],
  fileOf: (id: string) => DossierFile,
): BodyNode[] {
  return blocks.map((node) => {
    if (node.type === 'image' || node.type === 'file') {
      return fileLine(node, fileOf(String(node.attrs?.fileId)));
    }
    const { attrs, content } = node;
    const level = Math.min(LOWEST_LEVEL, ENTRY_LEVEL + Number(attrs?.level ?? 1));
    return {
      ...node,
      ...(content ? { content: dossierBlocks(content, fileOf) } : {}),
      ...(node.type === 'heading' ? { attrs: { ...attrs, level } } : {}),
    };
  });
}

function entrySection(entry: DossierEntry, index: number, words: DossierWords): string {
  const { author, sealCount, tags, references } = entry;
  const facts = [
    author === undefined ? '' : words.author(plain(author)),
    sealCount === 0 ? '' : words.sealed(sealCount),
    tags.length === 0 ? '' : `${words.tags}: ${tags.map(tagText).join(', ')}`,
    references.length === 0
      ? ''
      : `${words.references}: ${references.map(referenceText).join(', ')}`,
  ].filter(Boolean);
  return [
    `<a id="${anchor(index)}"></a>`,
    `${'#'.repeat(ENTRY_LEVEL)} ${headingOf(entry)}`,
    facts.map((fact) => `- ${fact}`).join('\n'),
    entry.markdown,
  ]
    .filter(Boolean)
    .join('\n\n');
}

/** A text as a heading: a run of `#` at its end would be read as the end of the heading's mark. */
const heading = (text: string): string => plain(text).replace(/(?<!\S)#+$/, '\\$&');
const headingOf = ({ recorded, title }: DossierEntry): string =>
  [recorded, heading(title)].filter(Boolean).join(' · ');

/** Each of `of` once, by name, with links to the entries that have it. */
function crossIndex(
  entries: readonly DossierEntry[],
  of: (entry: DossierEntry) => readonly Named[],
  written: (named: Named) => string,
): string {
  const found = new Map<string, { named: Named; links: string[] }>();
  for (const [index, entry] of entries.entries()) {
    for (const named of of(entry)) {
      const row = found.get(named.key) ?? { named, links: [] };
      row.links.push(`[${index + 1}](#${anchor(index)})`);
      found.set(named.key, row);
    }
  }
  return [...found.values()]
    .sort((a, b) => a.named.label.localeCompare(b.named.label))
    .map(({ named, links }) => `- ${written(named)}: ${links.join(', ')}`)
    .join('\n');
}

/** The dossier as one Markdown text; an index with nothing in it is left out. */
export function dossierMarkdown({ title, facts, entries }: Dossier, words: DossierWords): string {
  const contents = entries.map(
    (entry, index) => `${index + 1}. [${headingOf(entry)}](#${anchor(index)})`,
  );
  const sections: [heading: string, text: string][] = [
    [words.contents, contents.join('\n')],
    [words.entries, entries.map((entry, at) => entrySection(entry, at, words)).join('\n\n---\n\n')],
    [words.tagIndex, crossIndex(entries, ({ tags }) => tags, tagText)],
    [words.referenceIndex, crossIndex(entries, ({ references }) => references, referenceText)],
  ];
  return [
    `# ${heading(title)}`,
    facts.map((fact) => `- ${plain(fact)}`).join('\n'),
    ...sections.filter(([, text]) => text !== '').map(([head, text]) => `## ${head}\n\n${text}`),
  ]
    .join('\n\n')
    .concat('\n');
}

/** A header row and a row an entry, for `csvText`. */
export function dossierRows(
  entries: readonly DossierEntry[],
  headings: readonly string[],
): ExportCell[][] {
  const labels = (named: readonly Named[]): string => named.map(({ label }) => label).join('; ');
  return [
    [...headings],
    ...entries.map(({ id, recorded, title, sealCount, tags, references, updated }) => [
      id,
      recorded,
      title,
      sealCount,
      labels(tags),
      labels(references),
      updated,
    ]),
  ];
}
