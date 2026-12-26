/**
 * What is wrong with the room in the top bar, for the app's tests and the stories'
 * (`tools/storybook/screens.spec.ts`). The bar's names give way to its tools, so a bar with
 * too much in it runs over or lays one thing on another without the page scrolling.
 */
import type { Page } from '@playwright/test';

/** Each thing of the bar that is outside it or on another, and the bar itself where it runs over. */
export async function topBarFaults(page: Page): Promise<string[]> {
  return page.getByTestId('top-bar').evaluate((bar) => {
    const faults: string[] = [];
    const over = bar.scrollWidth - bar.clientWidth;
    if (over > 0) faults.push(`the bar runs over by ${String(over)}`);
    const edge = bar.getBoundingClientRect();
    // Of the space's badge, each part and not the box around them, which its parts can run out of.
    const shown = [
      ...bar.querySelectorAll<HTMLElement | SVGElement>(
        'button, a, input, h1, [data-testid="board-title-text"], [data-testid="space-badge"] > *, [data-testid="space-badge"] svg, [data-board-icon], [data-testid="read-only"], [data-testid="template-note"]',
      ),
    ]
      .map((element) => ({
        element,
        name:
          element.dataset.testid ??
          (element.closest('[data-testid="space-badge"]') ? 'part of space-badge' : undefined) ??
          (element.hasAttribute('data-board-icon') ? 'the icon' : element.tagName.toLowerCase()),
        box: element.getBoundingClientRect(),
      }))
      // A pixel or less is what is for a screen reader alone (`sr-only`).
      .filter(({ box }) => box.width > 1 && box.height > 1);
    for (const [index, { element, name, box }] of shown.entries()) {
      if (box.left < edge.left - 0.5 || box.right > edge.right + 0.5)
        faults.push(`${name} is outside the bar`);
      for (const other of shown.slice(index + 1)) {
        if (element.contains(other.element) || other.element.contains(element)) continue;
        const wide = Math.min(box.right, other.box.right) - Math.max(box.left, other.box.left);
        const high = Math.min(box.bottom, other.box.bottom) - Math.max(box.top, other.box.top);
        if (wide > 1 && high > 1)
          faults.push(`${name} and ${other.name} overlap by ${String(Math.round(wide))}`);
      }
    }
    return faults;
  });
}
