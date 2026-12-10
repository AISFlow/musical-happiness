/**
 * The page of a published site (`PublicSitePage.svelte`) asks the server for the page at
 * its address once, and once more for each page it goes to: the answer coming back
 * starts no other read. On a phone, the drawer of contents gives the focus back to its
 * button as it closes, since it hides what had the focus.
 */
import { cleanup, fireEvent, render, screen, within } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import PublicSitePage from '../../src/app/PublicSitePage.svelte';
import { Router } from '../../src/app/router.svelte.ts';

const site = vi.hoisted(() => {
  /** The pages asked for, in order. */
  const reads: string[] = [];
  const titles: Record<string, string> = { p1: 'Top', p2: 'Below' };
  const reader = {
    shell: () =>
      Promise.resolve({
        slug: 'handbook',
        siteTitle: 'Handbook',
        siteDescription: '',
        icon: '',
        containerKind: 'wiki' as const,
        allowSearch: false,
        allowTemplateClone: false,
        allowIndexing: false,
        pages: [
          { id: 'p1', parentId: '', order: 'a', title: 'Top', icon: '' },
          { id: 'p2', parentId: 'p1', order: 'a', title: 'Below', icon: '' },
        ],
        cards: [],
        cardsComplete: true,
      }),
    // Answered a moment later, as over a network: an answer that started another read
    // would go on asking, and the reads would pile up while the test waits.
    page: (_slug: string, id: string) => {
      reads.push(id);
      return new Promise((resolve) => {
        setTimeout(() => {
          resolve({ id, title: titles[id] ?? '', icon: '', body: null });
        }, 1);
      });
    },
    search: () => Promise.resolve([]),
    fileUrl: () => '',
    targets: () => Promise.resolve([]),
    clone: () => Promise.resolve(''),
  };
  return { reads, reader };
});

vi.mock('../../src/app/backend.ts', () => ({
  startPublicSites: () => Promise.resolve(site.reader),
}));

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  site.reads.length = 0;
});

/** The site's page at `path`, opened. */
function opened(path: string): Router {
  // A page opened from the contents scrolls to the top, which jsdom does not do.
  vi.spyOn(window, 'scrollTo').mockImplementation(() => undefined);
  history.replaceState(null, '', path);
  const router = new Router('');
  render(PublicSitePage, { router });
  return router;
}

/** Waits long enough for many answers to come back, each a millisecond after it is asked. */
async function settle(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 50));
}

describe('the page of a site', () => {
  it('reads the page once, and once more for each page it goes to', async () => {
    const router = opened('/s/handbook');
    // A wiki's site opens at its first page, known once the site is read.
    expect(await screen.findByTestId('site-page-title')).toHaveTextContent('Top');
    await settle();
    expect(site.reads).toEqual(['p1']);

    router.go({ kind: 'site', slug: 'handbook', pageId: 'p2' });
    expect(await screen.findByText('Below', { selector: 'h1' })).toBeInTheDocument();
    await settle();
    expect(site.reads).toEqual(['p1', 'p2']);
  });

  it('gives the focus back to the button of the drawer as the drawer closes', async () => {
    opened('/s/handbook/p1');
    await screen.findByTestId('site-page-title');
    const button = screen.getByTestId('site-contents-toggle');
    // A phone's drawer is hidden until its button opens it.
    const contents = screen.getByRole('navigation', { hidden: true });
    expect(contents).not.toBeVisible();
    await fireEvent.click(button);
    expect(contents).toBeVisible();

    const below = within(contents).getByText('Below').closest('a');
    if (!below) throw new Error('no entry for the page below');
    below.focus();
    await fireEvent.click(below);
    flushSync();
    expect(contents).not.toBeVisible();
    expect(document.activeElement).toBe(button);

    await fireEvent.click(button);
    within(contents).getByText('Top').closest('a')?.focus();
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(contents).not.toBeVisible();
    expect(document.activeElement).toBe(button);
  });
});
