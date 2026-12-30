/**
 * The sections of the page a published site shows, and the one being read: the article
 * draws the page and tells them here, and the contents of the site list them where there is
 * no room beside the article.
 */
import type { OutlineHeading } from './site-outline.ts';

/** Where a heading scrolled to stands (SiteArticle.svelte), and a little below, in rem. */
const HEADING_LINE = 5;

/**
 * The place of the lowest of `tops` at `line` or above it, the later one of two side by
 * side; -1 for none. Headings in columns go back up in the order they are read in, so each
 * is looked at.
 */
function lowestAbove(tops: readonly number[], line: number): number {
  let lowest = -1;
  tops.forEach((top, place) => {
    if (top <= line && top >= (tops[lowest] ?? -Infinity)) lowest = place;
  });
  return lowest;
}

/**
 * Which heading is being read, from 1, by where in the window each is (`tops`): the last
 * one that has come up to `line`. The headings the page ends too soon to bring up to it
 * are read on the way from the last that does come up to the end: over that way the line
 * goes down to the window's foot. 0 where the page does not scroll: all of it is read at
 * once.
 */
export function sectionRead(
  { scrolled, shown, whole }: { scrolled: number; shown: number; whole: number },
  line: number,
  tops: readonly number[],
): number {
  const range = whole - shown;
  if (range < 1) return 0;
  const left = Math.max(0, range - scrolled);
  const coming = tops[lowestAbove(tops, line + left)];
  const passed = Math.max(0, coming === undefined ? scrolled : line - coming);
  const at = left === 0 ? shown : line + (shown - line) * (passed / (passed + left));
  return Math.max(0, lowestAbove(tops, at)) + 1;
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

/** What there is to go to before a page is drawn. */
const NOWHERE = (): void => undefined;

export class PageSections {
  headings = $state.raw<readonly OutlineHeading[]>([]);
  /** Which of the headings is being read, from 1; 0 where the page does not scroll. */
  reading = $state(0);
  /**
   * Scrolls to one of the headings; `entering` from what covered the page, at once and with
   * the focus.
   */
  reveal = $state.raw<(heading: OutlineHeading, entering?: boolean) => void>(NOWHERE);

  /**
   * Follows the reader through `headings`, drawn in `body` as `elements` have them at their
   * places. Gives back what forgets them, for when the page is gone.
   */
  follow(
    body: Element,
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
        headings.map(({ at }) => topOf(elements[at])),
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
    // A picture that comes late and a toggle that opens move the headings with no scroll.
    const grown = new ResizeObserver(later);
    grown.observe(body);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener('scroll', later);
      window.removeEventListener('resize', later);
      grown.disconnect();
      this.headings = [];
      this.reading = 0;
      this.reveal = NOWHERE;
    };
  }
}
