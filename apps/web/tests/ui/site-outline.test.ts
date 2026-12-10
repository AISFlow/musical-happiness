/**
 * The outline beside a page of a published site: each heading it lists scrolls to that
 * heading of the page's body, not to the page's title above it, however many empty
 * headings come before it.
 */
import { fireEvent, render } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';

import SiteArticle from '$lib/features/public-site/SiteArticle.svelte';
import { headingsOf } from '$lib/features/public-site/site-outline.ts';
import { SiteView } from '$lib/features/public-site/site-view.svelte.ts';
import type { SiteReader, SiteShell } from '$lib/state/site-reader.ts';

import { doc, heading, paragraph, text } from '../support/body-docs.ts';

const BODY = doc(
  heading(2),
  heading(1, text('First week')),
  paragraph(text('Read the guide.')),
  heading(2, text('Tools')),
);

const SHELL: SiteShell = {
  slug: 'handbook',
  siteTitle: 'Handbook',
  siteDescription: '',
  icon: '',
  containerKind: 'wiki',
  allowSearch: true,
  allowTemplateClone: false,
  allowIndexing: false,
  pages: [{ id: 'p1', parentId: '', order: 'a', title: 'Welcome', icon: '' }],
  cards: [],
  cardsComplete: true,
};

const READER: SiteReader = {
  shell: () => Promise.resolve(SHELL),
  page: (_, id) => Promise.resolve({ id, title: 'Welcome', icon: '', body: BODY }),
  search: () => Promise.resolve([]),
  fileUrl: () => '',
  targets: () => Promise.resolve([]),
  clone: () => Promise.resolve(''),
};

const scrollIntoView = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollIntoView');

afterEach(() => {
  if (scrollIntoView) Object.defineProperty(Element.prototype, 'scrollIntoView', scrollIntoView);
  else Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
});

describe('the outline of a page of a site', () => {
  it('lists the headings with text that the body draws as headings', () => {
    expect(headingsOf(BODY).map(({ text, level }) => [text, level])).toEqual([
      ['First week', 1],
      ['Tools', 2],
    ]);
  });

  it('scrolls to the heading of the body, not to the title nor past an empty heading', async () => {
    const scrolled: string[] = [];
    Element.prototype.scrollIntoView = function (this: Element) {
      scrolled.push(`${this.tagName} ${this.textContent.trim()}`);
    };
    const view = new SiteView(() => Promise.resolve(READER));
    await view.openPage('handbook', 'p1');
    const { getByRole } = render(SiteArticle, {
      view,
      slug: 'handbook',
      shell: SHELL,
      entries: [],
      current: 'p1',
      hrefOf: (id: string) => `/s/handbook/${id}`,
      onopen: () => undefined,
    });
    await fireEvent.click(getByRole('button', { name: 'Tools' }));
    await fireEvent.click(getByRole('button', { name: 'First week' }));
    expect(scrolled).toEqual(['H2 Tools', 'H1 First week']);
  });
});
