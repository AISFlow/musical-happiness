/**
 * What the line under the editor does (DocInfo.svelte): writes the body as
 * Markdown to be copied, and brings the reader to a heading of it.
 *
 * The menu of a card or a page copies another text on purpose: the server's,
 * which this app reads back whole. This one is for other tools (markdown-copy.ts).
 */
import type { Editor } from '@tiptap/core';
import { TextSelection } from '@tiptap/pm/state';

import { resolveAttachmentsForBlocks, type AttachmentInput } from './attachments-markdown.ts';
import type { BodyReferences } from './body-editor.ts';
import { fileDetails } from './files.ts';
import { markdownCopyOf } from './markdown-copy.ts';
import { isBlockId, toStoredDoc, type DocNode } from './schema.ts';

/** What the body's Markdown names people, pages and files by. */
export interface InfoNames {
  readonly person: (userId: string) => string;
  readonly references: BodyReferences | undefined;
  readonly loadAttachments: (() => Promise<readonly AttachmentInput[]>) | undefined;
}

/** The pages and cards `nodes` name whose titles are still being asked for. */
function untitled(nodes: readonly DocNode[], references: BodyReferences): Set<string> {
  const ids = new Set<string>();
  const visit = (node: DocNode): void => {
    const id = node.type === 'reference' || node.type === 'transclusion' ? node.attrs?.id : '';
    if (typeof id === 'string' && isBlockId(id) && references.shown(id) === undefined) ids.add(id);
    node.content?.forEach(visit);
  };
  nodes.forEach(visit);
  return ids;
}

/** The body as it is now in GitHub's Markdown; its files are asked for by their names. */
export async function markdownOf(editor: Editor, names: InfoNames): Promise<string> {
  const { content = [] } = toStoredDoc(editor.getJSON() as DocNode);
  const { references } = names;
  if (references) {
    // One that is not answered is written as one not seen; the rest of the body is copied.
    await Promise.allSettled([...untitled(content, references)].map((id) => references.seen(id)));
  }
  const attachments = await resolveAttachmentsForBlocks(
    names.loadAttachments,
    content,
    fileDetails,
  );
  return markdownCopyOf(content, {
    person: names.person,
    page: (id) => {
      const shown = references?.shown(id);
      const href = shown?.href && new URL(shown.href, location.href).href;
      return shown ? { title: shown.title, href: href || undefined } : undefined;
    },
    attachments,
  });
}

/**
 * Shows the heading at `pos` at the top of what scrolls, with the caret at its start: a
 * toggle that hides it opens for the caret (details-open.ts). Whether there was one.
 */
export function goToHeading(editor: Editor, pos: number): boolean {
  const { view } = editor;
  const { doc, tr } = view.state;
  if (pos > doc.content.size || doc.nodeAt(pos)?.type.name !== 'heading') return false;
  view.dispatch(tr.setSelection(TextSelection.create(doc, pos + 1)));
  const heading = view.nodeDOM(pos);
  if (!(heading instanceof HTMLElement)) return false;
  const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  heading.scrollIntoView({ block: 'start', behavior: still ? 'auto' : 'smooth' });
  return true;
}
