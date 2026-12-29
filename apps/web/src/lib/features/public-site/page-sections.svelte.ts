/**
 * The sections of the page a published site shows, and the one being read. The article
 * draws the page and tells them here; the contents of the site list them where there is no
 * room beside the article. The two are chunks of their own under a page that hands neither
 * to the other, and a window shows one page of one site, so this is one for the window.
 */
import type { OutlineHeading } from './site-outline.ts';

/** Where a heading scrolled to stands (SiteArticle.svelte), and a little below, in rem. */
const HEADING_LINE = 5;

/** How many of `count` headings, each below the one before it, are at `line` or above it. */
function headingsAbove(count: number, topOf: (place: number) => number, line: number): number {
  let [low, high] = [0, count];
  while (low < high) {
    const middle = Math.floor((low + high) / 2);
    if (topOf(middle) <= line) low = middle + 1;
    else high = middle;
  }
  return low;
}

/**
 * Which of `count` headings is being read, from 1: the last one that has come up to `line`.
 * The headings the page ends too soon to bring up to it are read on the way from the last
 * that does come up to the end: over that way the line goes down to the window's foot.
 * 0 where the page does not scroll: all of it is read at once.
 */
export function sectionRead(
  { scrolled, shown, whole }: { scrolled: number; shown: number; whole: number },
  line: number,
  count: number,
  topOf: (place: number) => number,
): number {
  const range = whole - shown;
  if (range < 1) return 0;
  const left = Math.max(0, range - scrolled);
  const coming = headingsAbove(count, topOf, line + left);
  const passed = Math.max(0, coming > 0 ? line - topOf(coming - 1) : scrolled);
  const at = left === 0 ? shown : line + (shown - line) * (passed / (passed + left));
  return Math.max(1, headingsAbove(count, topOf, at));
}

/** Where a heading is in the window; one in a closed toggle is where the toggle is. */
function topOf(heading: HTMLElement | undefined): number {
  if (!heading) return Infinity;
  let shown = heading;
  let toggle = heading.closest('details');
  while (toggle) {
    if (!toggle.open) shown = toggle;
    toggle = toggle.parentElement?.closest('details') ?? null;
  }
  return shown.getBoundingClientRect().top;
}

class PageSections {
  headings = $state.raw<readonly OutlineHeading[]>([]);
  /** Which of the headings is being read, from 1; 0 where the page does not scroll. */
  reading = $state(0);
  /** Scrolls to one of the headings. */
  reveal = $state.raw<(heading: OutlineHeading, behavior: ScrollBehavior) => void>(() => undefined);

  /**
   * Follows the reader through `headings`, drawn as `elements` have them at their places.
   * Gives back what forgets them, for when the page is gone.
   */
  follow(
    headings: readonly OutlineHeading[],
    elements: ArrayLike<HTMLElement>,
    reveal: PageSections['reveal'],
  ): () => void {
    const root = document.documentElement;
    const line = HEADING_LINE * (Number.parseFloat(getComputedStyle(root).fontSize) || 16);
    let frame = 0;
    const read = (): void => {
      frame = 0;
      this.reading = sectionRead(
        { scrolled: window.scrollY, shown: root.clientHeight, whole: root.scrollHeight },
        line,
        headings.length,
        (place) => topOf(elements[headings[place]?.at ?? -1]),
      );
    };
    const later = (): void => {
      frame ||= requestAnimationFrame(read);
    };
    this.headings = headings;
    this.reveal = reveal;
    later();
    window.addEventListener('scroll', later, { passive: true });
    window.addEventListener('resize', later, { passive: true });
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener('scroll', later);
      window.removeEventListener('resize', later);
      this.headings = [];
      this.reading = 0;
    };
  }
}

export const pageSections = new PageSections();
