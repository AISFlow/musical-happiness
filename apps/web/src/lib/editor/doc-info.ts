/**
 * What the line under the editor does (DocInfo.svelte): puts the body on the
 * clipboard, and brings the reader to a heading of it.
 */
import type { Editor } from '@tiptap/core';
import { TextSelection } from '@tiptap/pm/state';

import { resolveAttachmentsForBlocks, type AttachmentInput } from './attachments-markdown.ts';
import type { BodyReferences } from './body-editor.ts';
import { fileDetails } from './files.ts';
import { markdownCopyOf } from './markdown-copy.ts';
import { toStoredDoc, type DocNode } from './schema.ts';

/** What the body's Markdown names people, pages and files by. */
export interface InfoNames {
  readonly person: (userId: string) => string;
  readonly references: BodyReferences | undefined;
  readonly loadAttachments: (() => Promise<readonly AttachmentInput[]>) | undefined;
}

/** The body as it is now in GitHub's Markdown; its files are asked for by their names. */
export async function markdownOf(editor: Editor, names: InfoNames): Promise<string> {
  const { content = [] } = toStoredDoc(editor.getJSON() as DocNode);
  const attachments = await resolveAttachmentsForBlocks(
    names.loadAttachments,
    content,
    fileDetails,
  );
  return markdownCopyOf(content, {
    person: names.person,
    page: (id) => {
      const shown = names.references?.shown(id);
      const href = shown?.href && new URL(shown.href, location.href).href;
      return shown ? { title: shown.title, href: href || undefined } : undefined;
    },
    attachments,
  });
}

/**
 * Puts `text` on the clipboard as it arrives. The browser is given the promise of it at
 * once, while the press still counts: Safari lets nothing be written after a wait.
 */
export async function copyAsItArrives(text: Promise<string>): Promise<void> {
  if (typeof ClipboardItem === 'undefined') {
    await navigator.clipboard.writeText(await text);
    return;
  }
  const plain = text.then((arrived) => new Blob([arrived], { type: 'text/plain' }));
  await navigator.clipboard.write([new ClipboardItem({ 'text/plain': plain })]);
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
