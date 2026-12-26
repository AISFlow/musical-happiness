/**
 * Which addresses written in a body may be of a file of the board or wiki
 * shown: a path under `attachments/`, and the address this app gives a file
 * there. Asked where an image is typed (image-syntax.ts) and where a text is
 * read as Markdown (markdown-paste.ts), which have to agree.
 */
import { isAttachmentPath } from './attachments-markdown.ts';
import { fileUrl } from './files.ts';
import { isFileId } from './schema.ts';

/** The file whose address in this app is `href`, whole or from the root of the site. */
export function fileAt(href: string): string | undefined {
  try {
    const { origin, pathname } = new URL(href, location.href);
    const id = decodeURIComponent(pathname.slice(pathname.lastIndexOf('/') + 1));
    const own = isFileId(id) ? fileUrl(id) : undefined;
    if (origin !== location.origin || own === undefined) return undefined;
    return new URL(own, location.href).pathname === pathname ? id : undefined;
  } catch {
    // No address, or one no file of this app has.
    return undefined;
  }
}

/** Whether `href` may be of a file here; whether there is such a file takes asking. */
export const mayNameFile = (href: string): boolean =>
  isAttachmentPath(href) || fileAt(href) !== undefined;
