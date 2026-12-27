/** A published wiki for the tests of its page: four pages, two of them below others. */
import { render, screen } from '@testing-library/svelte';
import { vi } from 'vitest';

import PublicSitePage from '../../../src/app/PublicSitePage.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import type { SiteListed, SiteReader, SiteShell } from '$lib/state/site-reader.ts';

import { code, doc, heading, paragraph, text } from '../../support/body-docs.ts';

const listed = (id: string, title: string, parentId = ''): SiteListed => ({
  id,
  title,
  parentId,
  order: id,
  icon: '',
});

export const PAGES = [
  listed('p1', 'Welcome'),
  listed('p2', 'Getting started', 'p1'),
  listed('p3', 'First day', 'p2'),
  listed('p4', 'Policies'),
];

export const BODY = doc(
  heading(2, text('Tools')),
  paragraph(text('Read the guide.')),
  heading(2),
  heading(2, text('Tools')),
  code(undefined, 'let a = 1;'),
  heading(3, text('설치 방법')),
);

const SHELL: SiteShell = {
  slug: 'handbook',
  siteTitle: 'Handbook',
  siteDescription: '',
  icon: '',
  containerKind: 'wiki',
  allowSearch: true,
  allowTemplateClone: true,
  allowIndexing: false,
  pages: PAGES,
  cards: [],
  cardsComplete: true,
};

function readerOf(shell: SiteShell, body: DocNode): SiteReader {
  const all = [...shell.pages, ...shell.cards];
  return {
    shell: () => Promise.resolve(shell),
    page: (_, id) => {
      const title = all.find((page) => page.id === id)?.title ?? '';
      // Later, as over a network: the page before is gone from the screen by then.
      return new Promise((resolve) => {
        setTimeout(() => {
          resolve({ id, title, icon: '', body });
        }, 1);
      });
    },
    search: () => Promise.resolve([]),
    fileUrl: (_, fileId) => `/files/${fileId}`,
    targets: () => Promise.resolve([]),
    clone: () => Promise.resolve(''),
  };
}

/** The site opened at `path`, each page of it with `body`; what jsdom does not do is stood in for. */
export async function openSite(path: string, shell: Partial<SiteShell> = {}, body = BODY) {
  const scrolledTo = vi.spyOn(window, 'scrollTo').mockImplementation(() => undefined);
  history.replaceState(null, '', path);
  const router = new Router('');
  const reader = readerOf({ ...SHELL, ...shell }, body);
  render(PublicSitePage, { router, loadSite: () => Promise.resolve(reader) });
  await screen.findByTestId('site-article');
  return { router, scrolledTo };
}

/** The page called `title`, once it is drawn. */
export const drawn = (title: string): Promise<HTMLElement> =>
  screen.findByText(title, { selector: '[data-testid="site-page-title"]' });
