/**
 * What the entries of a journal are found by: the tags and the references each one has, on
 * itself and in its text, and which entries a filter leaves. `#tag` and `[[Title]]` are read
 * in the text as its writer meant them: not in code, in an address or in where a link goes.
 */
import { JOURNAL } from '../api/contract-bounds.ts';

import type { BodyNode } from './body-nodes.ts';
import { titleKey, titleLinksIn } from './title-links.ts';

/** A tag or a reference: what makes it the same as another, and how it is shown. */
export interface Named {
  readonly key: string;
  readonly label: string;
}

/** What the text of an entry names: tags, titles in `[[…]]`, and blocks by their identifiers. */
export interface Mentions {
  readonly tags: readonly string[];
  readonly titles: readonly string[];
  readonly ids: readonly string[];
}

export interface EntryFields {
  readonly title: string;
  readonly previewText: string;
  readonly tags: readonly string[];
  readonly sealCount: number;
}

export interface IndexedEntry<Entry extends EntryFields = EntryFields> {
  readonly entry: Entry;
  readonly tags: readonly Named[];
  readonly references: readonly Named[];
  /** The text a search looks in, folded. */
  readonly searched: string;
}

/** An entry is left when it answers all of it. */
export interface EntryFilter {
  readonly query: string;
  readonly sealed: boolean;
  readonly tags: readonly Named[];
  readonly references: readonly Named[];
}

/** A tag or a reference to filter by, with how many entries have it. */
export interface Facet extends Named {
  readonly count: number;
}

/** What opens or closes a fenced block; backticks with more of them after are a code span. */
const FENCE = /^ {0,3}(`{3,}(?=[^`]*$)|~{3,})/;
/** An address written out, and where a Markdown link goes, which `<…>` may hold. */
const ADDRESS = /\b[a-z][a-z\d+.-]{1,20}:\/\/[^\s<>]+|\]\((?:<[^<>\n]*>|[^()\s]*)\)/gi;
/** The same outside brackets: a title may hold an address, and is matched first to stay whole. */
const TITLE_OR_ADDRESS = new RegExp(`(\\[\\[[^[\\]\\n]*\\]\\])|${ADDRESS.source}`, 'gi');
const HASHTAG = /(?<![\p{L}\p{N}\p{M}_/&#\\])#([\p{L}\p{N}\p{M}_-]+(?:\/[\p{L}\p{N}\p{M}_-]+)*)/gu;
/** `#12` is a number, not a tag. */
const LETTER = /\p{L}/u;
/** What stands for code and for things that are not text: it ends a tag and a `[[`. */
const GAP = '\n';

const folded = (text: string): string => text.normalize('NFC').toLowerCase();

/** `text` without its fenced blocks. */
function outOfFences(text: string): string {
  let fence = '';
  const kept = text.split('\n').map((line) => {
    const mark = FENCE.exec(line)?.[1] ?? '';
    if (fence === '') {
      fence = mark;
      return mark === '' ? line : '';
    }
    if (mark.startsWith(fence) && line.trim() === mark) fence = '';
    return '';
  });
  return kept.join('\n');
}

/** `text` without its code spans: from a run of backticks to the next as long. */
function outOfSpans(text: string): string {
  const runs = [...text.matchAll(/`+/g)];
  /** The next run as long as each, found from the last one back: a text may have a million. */
  const closing = runs.map(() => -1);
  const nearest = new Map<number, number>();
  for (let at = runs.length - 1; at >= 0; at -= 1) {
    const length = runs[at]?.[0].length ?? 0;
    closing[at] = nearest.get(length) ?? -1;
    nearest.set(length, at);
  }
  let [kept, from] = ['', 0];
  for (let at = 0; at < runs.length; at += 1) {
    const end = closing[at] ?? -1;
    const [open, close] = [runs[at], runs[end]];
    if (!open || !close) continue;
    kept += text.slice(from, open.index) + GAP;
    from = close.index + close[0].length;
    at = end;
  }
  return kept + text.slice(from);
}

/** The tags and the titles a text names, as it is written or as Markdown. */
export function mentionsInText(text: string): Pick<Mentions, 'tags' | 'titles'> {
  if (!text.includes('#') && !text.includes('[[')) return { tags: [], titles: [] };
  const read = outOfSpans(outOfFences(text)).replace(
    TITLE_OR_ADDRESS,
    (_, title: string | undefined) => title ?? GAP,
  );
  // Brackets that name no title are no prose either: they may hold a heading of this text.
  const prose = read.replace(TITLE_OR_ADDRESS, GAP);
  const tags = Array.from(prose.matchAll(HASHTAG), ([, tag = '']) => folded(tag)).filter(
    (tag) => LETTER.test(tag) && Array.from(tag).length <= JOURNAL.tagMaxChars,
  );
  return { tags, titles: titleLinksIn(read).map(({ title }) => title) };
}

/** Text that is not the body's own words: code, a link's, and a suggestion not taken yet. */
const NOT_READ = new Set(['code', 'link', 'suggestionInsert']);

/** What the blocks of a body name, each once: a body of megabytes may name one tag all along. */
export function mentionsIn(blocks: readonly BodyNode[]): Mentions {
  const found = { tags: new Set<string>(), titles: new Set<string>(), ids: new Set<string>() };
  const visit = (nodes: readonly BodyNode[]): void => {
    let line = '';
    for (const node of nodes) {
      if (node.type === 'text') {
        line += node.marks?.some(({ type }) => NOT_READ.has(type)) ? GAP : (node.text ?? '');
        continue;
      }
      line += GAP;
      const id = node.attrs?.id;
      if ((node.type === 'reference' || node.type === 'transclusion') && typeof id === 'string') {
        found.ids.add(id);
      }
      if (node.content && node.type !== 'codeBlock') visit(node.content);
    }
    const { tags, titles } = mentionsInText(line);
    for (const tag of tags) found.tags.add(tag);
    for (const title of titles) found.titles.add(title);
  };
  visit(blocks);
  return { tags: [...found.tags], titles: [...found.titles], ids: [...found.ids] };
}

const unique = (named: readonly Named[]): Named[] => {
  const first = new Map<string, Named>();
  for (const one of named) if (!first.has(one.key)) first.set(one.key, one);
  return [...first.values()];
};

/**
 * An entry with what it is found by. Its text is told of once it is read (`mentions`); the
 * title of a block it names is `titleOf`'s, and none where the reader may not see it.
 */
export function indexEntry<Entry extends EntryFields>(
  entry: Entry,
  mentions: Mentions | undefined,
  titleOf: (id: string) => string | undefined,
): IndexedEntry<Entry> {
  const tags = [...entry.tags.map(folded), ...(mentions?.tags ?? [])];
  const titles = [
    ...(mentions?.titles ?? []),
    ...(mentions?.ids ?? []).flatMap((id) => titleOf(id) ?? []),
  ];
  return {
    entry,
    tags: unique(tags.map((tag) => ({ key: tag, label: tag }))),
    references: unique(titles.map((title) => ({ key: titleKey(title), label: title.trim() }))),
    searched: folded([entry.title, entry.previewText, ...tags.map((tag) => `#${tag}`)].join('\n')),
  };
}

const hasAll = (held: readonly Named[], wanted: readonly Named[]): boolean =>
  wanted.every(({ key }) => held.some((one) => one.key === key));

/** The entries a filter leaves, in their order: every word of its query somewhere in each. */
export function filterEntries<Entry extends EntryFields>(
  entries: readonly IndexedEntry<Entry>[],
  filter: EntryFilter,
): IndexedEntry<Entry>[] {
  const words = folded(filter.query).split(/\s+/).filter(Boolean);
  return entries.filter(
    ({ entry, tags, references, searched }) =>
      (!filter.sealed || entry.sealCount > 0) &&
      hasAll(tags, filter.tags) &&
      hasAll(references, filter.references) &&
      words.every((word) => searched.includes(word)),
  );
}

const mostFirst = (a: Facet, b: Facet): number =>
  b.count - a.count || a.label.localeCompare(b.label);

/** The names of entries by how many of them have each. */
export function rankedFacets(entries: readonly (readonly Named[])[]): Facet[] {
  const facets = new Map<string, Facet>();
  for (const { key, label } of entries.flat()) {
    const held = facets.get(key);
    facets.set(key, { key, label: held?.label ?? label, count: (held?.count ?? 0) + 1 });
  }
  return [...facets.values()].sort(mostFirst);
}

/**
 * `ranked` counted over the entries a filter left: each number is how many a press leaves.
 * Their order stays, so that a press moves none from under the finger or the focus; those in
 * no entry shown are left out, but for the picked ones, which are to be let go of again.
 */
export function narrowedFacets(
  ranked: readonly Facet[],
  shown: readonly (readonly Named[])[],
  picked: readonly Named[],
): Facet[] {
  const counts = new Map(rankedFacets(shown).map(({ key, count }) => [key, count]));
  const held = new Set(picked.map(({ key }) => key));
  const lost = picked.filter(({ key }) => !ranked.some((one) => one.key === key));
  return [...ranked, ...lost]
    .map(({ key, label }) => ({ key, label, count: counts.get(key) ?? 0 }))
    .filter(({ key, count }) => count > 0 || held.has(key));
}
