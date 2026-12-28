/**
 * An article sent on: the wiki page or the journal entry made of it and its highlights, and
 * the places it may go. Their kinds are named (`createTargets`), and a diary is none of them:
 * it is never offered. What a page wrote is text in the body, and its address a link only
 * where it is http(s).
 */
import { JOURNAL } from '$lib/api/contract-bounds.ts';
import { isAllowedHref } from '$lib/editor/schema-rules.ts';
import { MAX_BODY_BYTES, storedSize, validateDoc, type DocNode } from '$lib/editor/schema.ts';
import { createTargets } from '$lib/logic/command-palette-create.ts';
import { PAGE_TITLE_MAX } from '$lib/logic/page-tree.ts';
import { oneLine, sourceOf } from '$lib/logic/reader-digest.ts';
import type { Container } from '$lib/logic/wire.ts';
import { isBackendError, isProcessingSuspended } from '$lib/state/problems.ts';
import type { ReaderHighlight, ReaderItem } from '$lib/state/reader-types.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { stillIn, type SentPlace } from './reader-place.ts';

export const SEND_KINDS = ['page', 'journal_entry'] as const;
export type SendKind = (typeof SEND_KINDS)[number];

export const TITLE_MAX: Readonly<Record<SendKind, number>> = {
  page: PAGE_TITLE_MAX,
  journal_entry: JOURNAL.titleMaxChars,
};

/** How many containers are asked about at once. */
const AT_ONCE = 6;

/** A container to send to, and whether the reader becomes a member of it by writing there. */
export interface SendTarget extends Container {
  readonly joins: boolean;
}

/** `container` where the reader may write in it: as they are, or, where it is open, by joining it. */
async function targetOf(
  workspace: Workspace,
  container: Container,
): Promise<SendTarget | undefined> {
  try {
    const { canEdit, joinPermissions } = await workspace.backend.myPermissions(container.id);
    return canEdit || joinPermissions?.canEdit ? { ...container, joins: !canEdit } : undefined;
  } catch (error) {
    // Gone, or no longer the reader's: none to write in. Anything else is no answer.
    if (isProcessingSuspended(error)) throw error;
    if (isBackendError(error) && [403, 404].includes(error.status)) return undefined;
    throw error;
  }
}

/**
 * The wikis or the journals of the workspace the reader may write in, in the sidebar's order:
 * first those they are in, so that nobody joins one they did not choose.
 */
export async function sendTargets(
  workspace: Workspace,
  workspaceId: string,
  kind: SendKind,
): Promise<SendTarget[]> {
  if (!stillIn(workspace, workspaceId)) return [];
  const listed = createTargets(kind, workspace.containers, { workspaceId, shownId: undefined });
  const writable: SendTarget[] = [];
  for (let at = 0; at < listed.length; at += AT_ONCE) {
    const some = listed.slice(at, at + AT_ONCE);
    const asked = await Promise.all(some.map((container) => targetOf(workspace, container)));
    writable.push(...asked.filter((target) => target !== undefined));
  }
  return [...writable.filter(({ joins }) => !joins), ...writable.filter(({ joins }) => joins)];
}

export interface SendOptions {
  /** The address of the article, over the passages. */
  readonly source: boolean;
  /** What the reader noted, under each passage. */
  readonly notes: boolean;
}

/** A paragraph for each line of `text` that says something. */
const paragraphs = (text: string): DocNode[] =>
  text
    .split(/\r?\n/)
    .filter((line) => line.trim())
    .map((line) => ({ type: 'paragraph', content: [{ type: 'text', text: line }] }));

/** Where the article is from: its title, a link where its address may be one, and who wrote it. */
function sourceLine(item: ReaderItem): DocNode[] {
  const href = sourceOf(item);
  const label = oneLine(item.title) || href;
  if (!label) return [];
  const by = [item.siteName, item.author].map(oneLine).filter(Boolean).join(' · ');
  const marks = isAllowedHref(href) ? [{ type: 'link', attrs: { href } }] : undefined;
  const content: DocNode[] = [{ type: 'text', text: label, ...(marks && { marks }) }];
  if (by) content.push({ type: 'text', text: ` — ${by}` });
  return [{ type: 'paragraph', content }];
}

/** The body of the page or the entry; without a highlight, what the article says of itself. */
export function articleDoc(
  item: ReaderItem,
  highlights: readonly ReaderHighlight[],
  { source, notes }: SendOptions,
): DocNode {
  const passages = highlights.flatMap(({ quoteText, note }) => {
    const quoted = paragraphs(quoteText);
    return [
      ...(quoted.length > 0 ? [{ type: 'blockquote', content: quoted }] : []),
      ...(notes ? paragraphs(note) : []),
    ];
  });
  const said = highlights.length > 0 ? passages : paragraphs(item.excerpt);
  const content = [...(source ? sourceLine(item) : []), ...said];
  return { type: 'doc', content: content.length > 0 ? content : [{ type: 'paragraph' }] };
}

/** Whether a page or an entry holds as much as `body`: so many bytes and so many nodes. */
export const fits = (body: DocNode): boolean =>
  storedSize(body) <= MAX_BODY_BYTES && validateDoc(body).length === 0;

/** Goes in where the article is sent, joining it where that is what lets the reader write. */
export async function enter(
  workspace: Workspace,
  workspaceId: string,
  target: SendTarget,
): Promise<void> {
  const here = (): void => {
    if (!stillIn(workspace, workspaceId)) throw new Error('the workspace was left');
  };
  here();
  if (!target.joins) return;
  await workspace.backend.joinContainer(target.id);
  here();
}

/** Makes the page or the entry with its body in one request, and says where it is. */
export async function sendArticle(
  workspace: Workspace,
  workspaceId: string,
  kind: SendKind,
  containerId: string,
  draft: { title: string; body: DocNode },
): Promise<SentPlace> {
  const [wrong] = validateDoc(draft.body);
  if (wrong !== undefined) throw new Error(`no body of a ${kind}: ${wrong}`);
  if (kind === 'page') {
    const api = workspace.backend.wiki;
    if (!api) throw new Error('a workspace without wikis');
    const page = await api.createPage(containerId, draft);
    return { workspaceId, wikiId: containerId, pageId: page.id };
  }
  const api = await workspace.backend.journals?.();
  if (!api) throw new Error('a workspace without journals');
  const entry = await api.createEntry(containerId, draft);
  return { workspaceId, journalId: containerId, entryId: entry.id };
}
