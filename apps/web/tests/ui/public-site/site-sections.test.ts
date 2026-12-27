/**
 * The links to the sections of a published page (SiteArticle.svelte): a button at each
 * heading copies the address of it, or shows it to be copied where the browser refuses;
 * and an address with a section opens there. And the page on paper: its own button to
 * print it, and what is not on the paper.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import SiteArticle from '$lib/features/public-site/SiteArticle.svelte';
import { SiteView } from '$lib/features/public-site/site-view.svelte.ts';
import type { DocNode } from '$lib/editor/schema.ts';

import { doc, heading, paragraph, reference, text } from '../../support/body-docs.ts';
import { BODY, drawn, openSite, PAGES } from './site.support.ts';

const clipboard = Object.getOwnPropertyDescriptor(navigator, 'clipboard');
const scrolled: Element[] = [];

/** What the browser does with a text to be copied. */
function copies(writeText: ((text: string) => Promise<void>) | undefined): void {
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: writeText && { writeText },
  });
}

beforeEach(() => {
  Element.prototype.scrollIntoView = function (this: Element) {
    scrolled.push(this);
  };
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  scrolled.length = 0;
  Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
  if (clipboard) Object.defineProperty(navigator, 'clipboard', clipboard);
  else Reflect.deleteProperty(navigator, 'clipboard');
});

/** A toggle with these in it, drawn closed. */
const toggle = (summary: string, ...content: DocNode[]): DocNode => ({
  type: 'details',
  content: [
    { type: 'detailsSummary', content: [text(summary)] },
    { type: 'detailsContent', content },
  ],
});
const open = (): boolean[] => [...document.querySelectorAll('details')].map((each) => each.open);

const link = (title: string, at = 0): HTMLElement => {
  const found = screen.getAllByRole('button', { name: `Copy link to section: ${title}` })[at];
  if (!found) throw new Error(`no button ${at} at “${title}”`);
  return found;
};

/** What the clipboard answered was heard. */
const answered = () => new Promise((resolve) => setTimeout(resolve, 5));

/** A page whose identifier a body may refer to. */
const PAGE = '01930000-0000-7000-8000-00000000a001';
const OTHER = { id: PAGE, title: 'Other page', parentId: '', order: 'z', icon: '📄' };

describe('the link to a section', () => {
  it('is copied by the button at its heading, without the query and the section open now', async () => {
    const written = vi.fn((_text: string) => Promise.resolve());
    copies(written);
    await openSite('/s/handbook/p1?from=mail#old');
    await drawn('Welcome');
    expect(screen.getAllByTestId('site-section-copy')).toHaveLength(3);

    await fireEvent.click(link('Tools', 1));
    const page = `${location.origin}/s/handbook/p1`;
    expect(written).toHaveBeenLastCalledWith(`${page}#tools-2`);
    await waitFor(() => {
      expect(link('Tools', 1)).toHaveAttribute('data-copied');
    });
    expect(screen.getByText('Copied')).toHaveAttribute('role', 'status');
    await fireEvent.click(link('설치 방법'));
    expect(written).toHaveBeenLastCalledWith(`${page}#${encodeURIComponent('설치-방법')}`);
    await waitFor(() => {
      expect(link('설치 방법')).toHaveAttribute('data-copied');
    });
    expect(link('Tools', 1)).not.toHaveAttribute('data-copied');
    expect(screen.queryByTestId('site-section-refused')).toBeNull();
  });

  it('is to the page it is copied on, where the site was opened at its first page', async () => {
    const written = vi.fn((_text: string) => Promise.resolve());
    copies(written);
    await openSite('/s/handbook');
    await drawn('Welcome');
    expect(location.pathname).toBe('/s/handbook');
    await fireEvent.click(link('Tools'));
    expect(written).toHaveBeenLastCalledWith(`${location.origin}/s/handbook/p1#tools`);
  });

  it('leaves each heading called by its own words, with what it refers to', async () => {
    const body = doc(heading(2, text('Tools')), heading(2, text('See '), reference(PAGE)));
    await openSite('/s/handbook/p1', { pages: [...PAGES, OTHER] }, body);
    await drawn('Welcome');
    expect(screen.getAllByTestId('site-section-copy')).toHaveLength(2);
    expect(screen.getByRole('heading', { name: 'Tools' })).toBe(link('Tools').closest('h2'));
    expect(screen.getByRole('heading', { name: 'See Other page' })).toBeInTheDocument();
    // A browser reads the button's name out with the heading's; the names worked out here do not.
    const named = screen.getAllByRole('heading', { level: 2 });
    expect(named.map((each) => each.getAttribute('aria-label'))).toEqual([
      'Tools',
      'See Other page',
    ]);
  });

  it('is made for many headings by looking through the body once', async () => {
    const many = Array.from({ length: 300 }, (_, at) => heading(2, text(`Part ${at}`)));
    const looked = vi.spyOn(Element.prototype, 'querySelectorAll');
    await openSite('/s/handbook/p1', {}, doc(...many));
    await drawn('Welcome');
    expect(screen.getAllByTestId('site-section-copy')).toHaveLength(300);
    expect(looked.mock.calls.filter(([selector]) => /\bh2\b/.test(selector))).toHaveLength(1);
    expect(link('Part 299').closest('h2')?.textContent.trim()).toBe('Part 299');
  });

  it.each([
    ['refuses it', () => Promise.reject(new DOMException('no', 'NotAllowedError'))],
    ['has no clipboard', undefined],
  ])('is shown, selected, where the browser %s', async (_, writeText) => {
    copies(writeText);
    await openSite('/s/handbook/p1');
    await drawn('Welcome');
    const button = link('Tools');
    await fireEvent.click(button);
    const field = await screen.findByLabelText<HTMLInputElement>(/did not let the link be copied/);
    const address = `${location.origin}/s/handbook/p1#tools`;
    expect(field).toHaveValue(address);
    expect(field).toHaveFocus();
    expect(field).toHaveAttribute('readonly');
    expect(address.slice(field.selectionStart ?? 0, field.selectionEnd ?? 0)).toBe(address);

    // Another one asked for takes its place, selected as well.
    await fireEvent.click(link('설치 방법'));
    await waitFor(() => {
      expect(field.value).toMatch(/#%EC/);
    });
    expect(field.selectionEnd).toBe(field.value.length);

    await fireEvent.keyDown(field, { key: 'Escape' });
    expect(screen.queryByTestId('site-section-refused')).toBeNull();
    expect(link('설치 방법')).toHaveFocus();
  });

  it('that was refused goes with the page it is in', async () => {
    copies(undefined);
    const { router } = await openSite('/s/handbook/p1');
    await drawn('Welcome');
    await fireEvent.click(link('Tools'));
    await screen.findByTestId('site-section-refused');
    router.go({ kind: 'site', slug: 'handbook', pageId: 'p2' });
    await drawn('Getting started');
    expect(screen.queryByTestId('site-section-refused')).toBeNull();
    expect(screen.getAllByTestId('site-section-copy')).toHaveLength(3);
  });

  it('is not shown refused on another page, where the browser answers after that is open', async () => {
    let refuse = (): void => undefined;
    copies(
      () =>
        new Promise((_, reject) => {
          refuse = () => {
            reject(new DOMException('no', 'NotAllowedError'));
          };
        }),
    );
    const { router } = await openSite('/s/handbook/p1');
    await drawn('Welcome');
    await fireEvent.click(link('Tools'));
    router.go({ kind: 'site', slug: 'handbook', pageId: 'p2' });
    await drawn('Getting started');
    refuse();
    await answered();
    expect(screen.queryByTestId('site-section-refused')).toBeNull();
  });

  it('is told of as the last one asked for, whatever comes of one before it', async () => {
    const answers: { copy: () => void; refuse: () => void }[] = [];
    copies(
      () =>
        new Promise((resolve, reject) => {
          answers.push({
            copy: resolve,
            refuse: () => {
              reject(new DOMException('no', 'NotAllowedError'));
            },
          });
        }),
    );
    await openSite('/s/handbook/p1');
    await drawn('Welcome');
    await fireEvent.click(link('Tools'));
    await fireEvent.click(link('설치 방법'));
    answers[1]?.refuse();
    const field = await screen.findByTestId<HTMLInputElement>('site-section-link');
    answers[0]?.copy();
    await answered();
    expect(field).toBeInTheDocument();
    expect(field.value).toMatch(/#%EC/);
    expect(link('Tools')).not.toHaveAttribute('data-copied');
  });

  it('opens the toggles its section is in, from the address and from the outline', async () => {
    const body = doc(
      toggle('Other', paragraph(text('Nothing'))),
      toggle('FAQ', heading(2, text('Refunds')), toggle('More', heading(3, text('Abroad')))),
    );
    await openSite('/s/handbook/p1#abroad', {}, body);
    await drawn('Welcome');
    expect(open()).toEqual([false, true, true]);
    expect(scrolled.map((each) => each.tagName)).toEqual(['H3']);

    for (const each of document.querySelectorAll('details')) each.open = false;
    await fireEvent.click(screen.getByText('Refunds', { selector: '.site-outline button' }));
    expect(open()).toEqual([false, true, false]);
    await fireEvent.click(screen.getByText('Abroad', { selector: '.site-outline button' }));
    expect(open()).toEqual([false, true, true]);
    expect(scrolled.map((each) => each.tagName)).toEqual(['H3', 'H2', 'H3']);
  });

  it('opens the page at that section, and goes to another of it', async () => {
    await openSite('/s/handbook/p1#tools-2');
    await drawn('Welcome');
    const tools = document.querySelectorAll('.doc-body h2');
    expect(scrolled).toEqual([tools[2]]);
    history.replaceState(null, '', `#${encodeURIComponent('설치-방법')}`);
    window.dispatchEvent(new HashChangeEvent('hashchange'));
    expect(scrolled.at(-1)?.tagName).toBe('H3');
    history.replaceState(null, '', '#nowhere');
    window.dispatchEvent(new HashChangeEvent('hashchange'));
    expect(scrolled).toHaveLength(2);
  });

  it('has its button at the headings of a page that is drawn anew in its place', async () => {
    let body = BODY;
    const page = () => Promise.resolve({ id: 'p1', title: 'Welcome', icon: '', body });
    const view = new SiteView(() =>
      Promise.resolve({
        shell: () => Promise.reject(new Error('not read')),
        page,
        search: () => Promise.resolve([]),
        fileUrl: () => '',
        targets: () => Promise.resolve([]),
        clone: () => Promise.resolve(''),
      }),
    );
    await view.openPage('handbook', 'p1');
    render(SiteArticle, {
      view,
      slug: 'handbook',
      shell: {
        slug: 'handbook',
        siteTitle: 'Handbook',
        siteDescription: '',
        icon: '',
        containerKind: 'wiki',
        allowSearch: false,
        allowTemplateClone: false,
        allowIndexing: false,
        pages: [],
        cards: [],
        cardsComplete: true,
      },
      entries: [],
      current: 'p1',
      hrefOf: (id: string) => id,
      onopen: () => undefined,
    });
    expect(screen.getAllByTestId('site-section-copy')).toHaveLength(3);
    body = structuredClone(BODY);
    body.content?.pop();
    await view.openPage('handbook', 'p1');
    await waitFor(() => {
      expect(screen.getAllByTestId('site-section-copy')).toHaveLength(2);
    });
    for (const button of screen.getAllByTestId('site-section-copy')) {
      expect(button.closest('.doc-body')).not.toBeNull();
    }
  });
});

describe('a page of a site on paper', () => {
  it('is printed by its button', async () => {
    const print = vi.spyOn(window, 'print').mockImplementation(() => undefined);
    await openSite('/s/handbook/p1');
    await drawn('Welcome');
    await fireEvent.click(screen.getByRole('button', { name: 'Print this page' }));
    expect(print).toHaveBeenCalledTimes(1);
  });

  it('has the names of the site and the page and its body, and nothing to press', async () => {
    copies(undefined);
    await openSite('/s/handbook/p2');
    const title = await drawn('Getting started');
    await fireEvent.click(link('Tools'));
    await screen.findByTestId('site-section-refused');
    const off = (element: Element | null) => element?.closest('[data-print-hide]') ?? null;
    const chrome = [
      'site-contents-toggle',
      'site-search',
      'site-theme',
      'site-clone',
      'site-print',
      'site-previous',
      'site-next',
      'site-section-refused',
    ];
    for (const id of chrome) expect(off(screen.getByTestId(id)), id).not.toBeNull();
    expect(off(document.querySelector('#site-contents'))).not.toBeNull();
    for (const button of screen.getAllByTestId('site-section-copy')) {
      expect(off(button)).not.toBeNull();
      expect(off(button)).not.toBe(off(button.closest('h2, h3')));
    }
    expect(off(screen.getByRole('complementary', { hidden: true }))).not.toBeNull();
    // styles/print.css shows this one on paper alone.
    expect(document.querySelector('[data-print-document-title]')).toHaveTextContent('Handbook');
    for (const kept of [title, document.querySelector('.doc-body pre')]) {
      expect(kept).not.toBeNull();
      expect(off(kept)).toBeNull();
    }
  });
});
