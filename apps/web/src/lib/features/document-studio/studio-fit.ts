/**
 * The paragraphs' fields grow with their text. Where the browser sizes a
 * field to its text itself (`field-sizing: content`, StudioBlockField.svelte)
 * nothing is done here. Elsewhere the fields waiting are sized together, once
 * a frame: every height let go, then every height read, then every height
 * set. A document of thousands of paragraphs is laid out once, not once for
 * each field as it comes.
 */

/** Whether the browser sizes a field to its text itself. */
export const sizesItself: boolean =
  typeof CSS !== 'undefined' && CSS.supports('field-sizing', 'content');

const waiting = new Set<HTMLTextAreaElement>();
let frame = 0;

function fitAll(): void {
  frame = 0;
  const fields = [...waiting].filter((field) => field.isConnected);
  waiting.clear();
  for (const field of fields) field.style.height = 'auto';
  const heights = fields.map((field) => field.scrollHeight);
  fields.forEach((field, at) => {
    field.style.height = `${heights[at] ?? 0}px`;
  });
}

/** Sizes the field to its text with the others waiting, in the next frame. */
export function fitSoon(field: HTMLTextAreaElement): void {
  if (sizesItself) return;
  waiting.add(field);
  frame ||= requestAnimationFrame(fitAll);
}

/**
 * Sizes every field of `page` again as its width changes (the window's, the
 * page's width or zoom): one observer for the page, its fields sized in the
 * next frame, not inside the observer.
 */
export function refitOnWidth(page: HTMLElement): (() => void) | undefined {
  if (sizesItself) return undefined;
  let width = -1;
  const observer = new ResizeObserver(() => {
    if (page.clientWidth === width) return;
    width = page.clientWidth;
    for (const field of page.querySelectorAll<HTMLTextAreaElement>('textarea[data-studio-block]'))
      fitSoon(field);
  });
  observer.observe(page);
  return () => {
    observer.disconnect();
  };
}
