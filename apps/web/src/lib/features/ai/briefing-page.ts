/**
 * An answer of the workspace's assistant as the body of a wiki page. Each `[N]` that is a
 * source of it becomes what a body cites with: a reference to the document, whose title is
 * drawn only for who may read it, or `[@citekey]` for a paper. The cited sources are listed
 * at the end in the same way: neither the name of a document nor of where it is, which not
 * every reader of the wiki may know, is written into the page.
 */
import { isCitekey } from '$lib/editor/citations.ts';
import { readMarkdown } from '$lib/editor/markdown-paste.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type {
  WorkspaceAiAskResult,
  WorkspaceAiCitation,
  WorkspaceAiPaper,
} from '$lib/state/assistant.ts';

import { inAppHref, splitCitations } from './citation-markdown.ts';

export type AnswerSource =
  | ({ readonly of: 'document' } & WorkspaceAiCitation)
  | ({ readonly of: 'paper' } & WorkspaceAiPaper);

/** The sources of an answer by their numbers, in their order. */
export function sourcesOf(
  answer: Pick<WorkspaceAiAskResult, 'citations' | 'papers'>,
): Map<number, AnswerSource> {
  const sources: AnswerSource[] = [
    ...answer.citations.map((citation) => ({ of: 'document' as const, ...citation })),
    ...answer.papers.map((paper) => ({ of: 'paper' as const, ...paper })),
  ];
  return new Map(sources.map((source) => [source.index, source]));
}

/** How a source is written where it is cited: as a wiki writes a page, or a paper. */
export function citedAs(source: AnswerSource): string {
  if (source.of === 'paper') return `[@${source.citekey}]`;
  return `[[${source.title.trim() || m.editor_reference_untitled()}]]`;
}

/** What cites `source` in a body. */
function citing(source: AnswerSource): DocNode {
  if (source.of === 'document') return { type: 'reference', attrs: { id: source.blockId } };
  // A key a body does not read as a citation is no use to a reader: the title is.
  const text = isCitekey(source.citekey) ? citedAs(source) : source.title.trim();
  return { type: 'text', text: text || source.citekey };
}

/** The sources the text of an answer cites, in the order they come. */
function citedOf(
  nodes: readonly DocNode[],
  sources: ReadonlyMap<number, AnswerSource>,
): AnswerSource[] {
  const found = new Set<AnswerSource>();
  const valid = new Set(sources.keys());
  const walk = (node: DocNode): void => {
    if (node.type === 'codeBlock' || node.marks?.some((mark) => mark.type === 'code')) return;
    for (const part of splitCitations(node.text ?? '', valid)) {
      const source = part.kind === 'citation' ? sources.get(part.index) : undefined;
      if (source) found.add(source);
    }
    node.content?.forEach(walk);
  };
  nodes.forEach(walk);
  return [...found];
}

/** The sources an answer cites, as its page lists them. */
export function citedSources(answer: WorkspaceAiAskResult): AnswerSource[] {
  return citedOf(readMarkdown(answer.answerMarkdown).content, sourcesOf(answer));
}

/** `node` with its citations written as a body's, and no link that leads out of the app. */
function cited(node: DocNode, sources: ReadonlyMap<number, AnswerSource>): DocNode[] {
  if (node.type === 'codeBlock') return [node];
  if (node.type !== 'text') {
    if (!node.content) return [node];
    return [{ ...node, content: node.content.flatMap((child) => cited(child, sources)) }];
  }
  const { marks: written, ...plain } = node;
  const marks = written?.filter(
    ({ type, attrs }) => type !== 'link' || inAppHref(String(attrs?.href)) !== undefined,
  );
  const marked = marks?.length ? { marks } : {};
  if (marks?.some((mark) => mark.type === 'code')) return [{ ...plain, ...marked }];
  return splitCitations(node.text ?? '', new Set(sources.keys())).flatMap((part) => {
    const source = part.kind === 'citation' ? sources.get(part.index) : undefined;
    if (source) return [citing(source)];
    return part.kind === 'text' ? [{ type: 'text', text: part.text, ...marked }] : [];
  });
}

/** The body of the page: the answer, and below `heading` the sources it cites. */
export function briefingBody(answer: WorkspaceAiAskResult, heading: string): DocNode {
  const sources = sourcesOf(answer);
  const { content } = readMarkdown(answer.answerMarkdown);
  const items = citedOf(content, sources).map((source): DocNode => {
    const title: DocNode[] =
      source.of === 'paper' && isCitekey(source.citekey) && source.title.trim() !== ''
        ? [{ type: 'text', text: ` ${source.title}` }]
        : [];
    const line: DocNode = { type: 'paragraph', content: [citing(source), ...title] };
    return { type: 'listItem', content: [line] };
  });
  const references: DocNode[] =
    items.length === 0
      ? []
      : [
          { type: 'heading', attrs: { level: 2 }, content: [{ type: 'text', text: heading }] },
          { type: 'orderedList', attrs: { start: 1 }, content: items },
        ];
  return {
    type: 'doc',
    content: [...content.flatMap((node) => cited(node, sources)), ...references],
  };
}
