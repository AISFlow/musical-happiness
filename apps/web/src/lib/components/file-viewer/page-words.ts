/**
 * What the pages of a file on screen are called: a workbook's are its sheets, by their names,
 * a deck's its slides, those hidden from a show said to be so, and any other's its pages.
 */
import type { ViewerSession } from '$lib/file-viewer/session.svelte.ts';
import type { SlideOrder } from '$lib/file-viewer/slide-order.ts';
import { m } from '$lib/i18n/paraglide/messages.js';

export interface PageWords {
  /** Where the reader is: "page 2 of 7". */
  where: string;
  /** What is said of the page turned to: of a sheet with drawings, that they are not shown. */
  announced: string;
  /** What the buttons to the page before and the next are called. */
  previous: string;
  next: string;
}

const isDeck = ({ status }: ViewerSession): boolean =>
  status.name === 'shown' && status.format === 'pptx';

/** A deck's slides, when some are hidden from a show. */
export const slidesOf = (session: ViewerSession): SlideOrder | undefined =>
  isDeck(session) ? session.slides : undefined;

export function pageWords(session: ViewerSession): PageWords {
  const at = { page: session.page, pages: session.pages };
  const sheet = session.sheets[session.page - 1];
  if (sheet) {
    const where = m.viewer_sheet({ ...at, name: sheet.name });
    return {
      where,
      announced: sheet.drawings ? `${where} ${m.viewer_sheet_drawings()}` : where,
      previous: m.viewer_previous_sheet(),
      next: m.viewer_next_sheet(),
    };
  }
  if (isDeck(session)) {
    const hidden = slidesOf(session)?.hidden.has(session.page) === true;
    const where = (hidden ? m.viewer_slide_hidden : m.viewer_slide)(at);
    return {
      where,
      announced: where,
      previous: m.viewer_previous_slide(),
      next: m.viewer_next_slide(),
    };
  }
  const where = m.viewer_page(at);
  return {
    where,
    announced: where,
    previous: m.viewer_previous_page(),
    next: m.viewer_next_page(),
  };
}
