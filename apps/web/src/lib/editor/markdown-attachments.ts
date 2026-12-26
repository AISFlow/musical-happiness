/**
 * Paragraph-level attachment helpers for `markdown.ts`: plain alt-text extraction,
 * unstyled standalone link detection, and paragraph splitting around local
 * `image` / `file` block attachments.
 */
import type { Token, Tokens } from 'marked';

import { withReferencesRead } from '../logic/markdown-html.ts';

import { clipAlt } from './image-alt.ts';
import { FORMULA } from './markdown-reading.ts';
import type { DocNode } from './schema.ts';

/** Result of resolving a relative Markdown image or link destination to an uploaded file. */
export interface AttachmentResolution {
  readonly kind: 'image' | 'file';
  readonly fileId: string;
}

/** Resolves a local Markdown destination to a container `image` or `file` block. */
export type AttachmentResolver = (
  href: string,
  kind: 'image' | 'link',
) => AttachmentResolution | undefined;

/** Whether `fileId` satisfies `schema.ts`'s `image`/`file` attribute rule (`1..=100`, no NUL). */
export function isValidAttachmentFileId(fileId: string): boolean {
  return fileId.length > 0 && fileId.length <= 100 && !fileId.includes('\u0000');
}

/** Whether every token inside a link label is plain text or backslash-escaped punctuation. */
export function isPlainLinkTokens(tokens: readonly Token[] | undefined): boolean {
  if (!tokens || tokens.length === 0) return false;
  return tokens.every((token) => {
    if (token.type === 'escape' || token.type === FORMULA) return true;
    if (token.type !== 'text') return false;
    const inner = (token as Tokens.Text).tokens;
    return inner === undefined || isPlainLinkTokens(inner);
  });
}

function tokensPlainText(tokens: readonly Token[]): string {
  let out = '';
  for (const token of tokens) {
    switch (token.type) {
      case 'text': {
        const textToken = token as Tokens.Text;
        out += textToken.tokens
          ? tokensPlainText(textToken.tokens)
          : withReferencesRead(textToken.text);
        break;
      }
      case 'escape':
        out += (token as Tokens.Escape).text;
        break;
      case 'br':
        out += '\n';
        break;
      case 'codespan':
        out += (token as Tokens.Codespan).text;
        break;
      case 'strong':
      case 'em':
      case 'del':
      case 'link': {
        const inner = (token as { tokens?: Token[] }).tokens;
        out += inner ? tokensPlainText(inner) : withReferencesRead(token.raw);
        break;
      }
      case 'image':
        out += imageAltText(token as Tokens.Image);
        break;
      default:
        out += withReferencesRead(token.raw);
    }
  }
  return out;
}

/** Plain alt text of a `marked` image token, resolving escapes and character references within `MAX_IMAGE_ALT`. */
export function imageAltText(image: Tokens.Image): string {
  const raw =
    image.tokens.length > 0 ? tokensPlainText(image.tokens) : withReferencesRead(image.text);
  return clipAlt(raw);
}

/** An image as it is written; one whose address is elsewhere (`![a][plan]`), with its address. */
export function asInline(image: Tokens.Image): string {
  if (image.raw.endsWith(')')) return image.raw;
  const shown = image.raw.replace(/(?<=\])\[(?:\\.|[^[\]\\])*\]$/, '');
  return `${shown}(<${image.href.replace(/[<>\\]/g, (letter) => encodeURIComponent(letter))}>)`;
}

function attachmentBlockOf(resolved: AttachmentResolution, image: Tokens.Image): DocNode {
  if (resolved.kind === 'file') return { type: 'file', attrs: { fileId: resolved.fileId } };
  const alt = imageAltText(image);
  return {
    type: 'image',
    attrs: alt === '' ? { fileId: resolved.fileId } : { fileId: resolved.fileId, alt },
  };
}

function trimBlockBreakEdge(nodes: readonly DocNode[], side: 'before' | 'after'): DocNode[] {
  const out = nodes.map((node) => ({ ...node }));
  const isBlankText = (node: DocNode | undefined): boolean =>
    node?.type === 'text' && !node.marks?.length && (node.text ?? '').trim() === '';

  if (side === 'before') {
    while (out.length > 0 && (out.at(-1)?.type === 'hardBreak' || isBlankText(out.at(-1)))) {
      out.pop();
    }
    const last = out.at(-1);
    if (last?.type === 'text' && !last.marks?.length && last.text !== undefined) {
      last.text = last.text.trimEnd();
      if (last.text === '') out.pop();
    }
  } else {
    while (out.length > 0 && (out[0]?.type === 'hardBreak' || isBlankText(out[0]))) {
      out.shift();
    }
    const first = out[0];
    if (first?.type === 'text' && !first.marks?.length && first.text !== undefined) {
      first.text = first.text.trimStart();
      if (first.text === '') out.shift();
    }
  }
  return out;
}

/**
 * Turns a paragraph's tokens into `image`/`file` block nodes (plus any surrounding
 * `paragraph` nodes) when local attachment destinations resolve. Returns `undefined`
 * when no token resolves so the caller falls back to ordinary inline conversion.
 */
export function paragraphAttachments(
  tokens: readonly Token[],
  resolve: AttachmentResolver,
  renderInline: (tokens: readonly Token[]) => DocNode[],
  onLinkTitleDropped: () => void,
): DocNode[] | undefined {
  if (tokens.length === 1 && tokens[0]?.type === 'link') {
    const link = tokens[0] as Tokens.Link;
    if (isPlainLinkTokens(link.tokens)) {
      const resolved = resolve(withReferencesRead(link.href), 'link');
      if (resolved && isValidAttachmentFileId(resolved.fileId)) {
        if (link.title) onLinkTitleDropped();
        return [{ type: 'file', attrs: { fileId: resolved.fileId } }];
      }
    }
    return undefined;
  }

  let pending: Token[] = [];
  const emitted: DocNode[] = [];
  let afterAttachment = false;

  for (const token of tokens) {
    if (token.type === 'image') {
      const image = token as Tokens.Image;
      const resolved = resolve(withReferencesRead(image.href), 'image');
      if (resolved && isValidAttachmentFileId(resolved.fileId)) {
        if (pending.length > 0) {
          let inline = renderInline(pending);
          if (afterAttachment) inline = trimBlockBreakEdge(inline, 'after');
          inline = trimBlockBreakEdge(inline, 'before');
          if (inline.length > 0) emitted.push({ type: 'paragraph', content: inline });
          pending = [];
        }
        emitted.push(attachmentBlockOf(resolved, image));
        afterAttachment = true;
        continue;
      }
    }
    pending.push(token);
  }

  if (!afterAttachment) return undefined;
  if (pending.length > 0) {
    const inline = trimBlockBreakEdge(renderInline(pending), 'after');
    if (inline.length > 0) emitted.push({ type: 'paragraph', content: inline });
  }
  return emitted;
}
