/**
 * The links to the sections of a published page (SiteArticle.svelte): a button at each
 * heading copies the address of it, or shows it to be copied where the browser refuses;
 * and an address with a section opens there. And the page on paper: its own button to
 * print it, and what is not on the paper.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import SiteArticle from '$lib/features/public-site/SiteArticle.svelte';
import { SiteView } from '$lib/features/public-site/site-view.svelte.ts';

import { BODY, drawn, openSite } from './site.support.ts';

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

const link = (title: string, at = 0): HTMLElement => {
  const found = screen.getAllByRole('button', { name: `Copy link to section: ${title}` })[at];
  if (!found) throw new Error(`no button ${at} at “${title}”`);
  return found;
};

describe('the link to a section', () => {
  it('is copied by the button at its heading, without the query and the section open now', async () => {
    const written = vi.fn((_text: string) => Promise.resolve());
    copies(written);
    await openSite('/s/handbook/p1?from=mail#old');
    await drawn('Welcome');
    // One at each heading with text; the button adds none to it.
    expect(screen.getAllByTestId('site-section-copy')).toHaveLength(3);
    expect(link('Tools').closest('h2')?.textContent.trim()).toBe('Tools');

    await fireEvent.click(link('Tools', 1));
    const page = `${location.origin}/s/handbook/p1`;
    expect(written).toHaveBeenLastCalledWith(`${page}#tools-2`);
    await waitFor(() => {
      expect(within(link2()).getByRole('status')).toHaveTextContent('Copied');
    });
    await fireEvent.click(link('설치 방법'));
    expect(written).toHaveBeenLastCalledWith(`${page}#${encodeURIComponent('설치-방법')}`);
    expect(screen.queryByTestId('site-section-refused')).toBeNull();
  });

  /** The second heading called “Tools”, whose button says something else once it copied. */
  function link2(): HTMLElement {
    const found = document.querySelectorAll<HTMLElement>('.doc-body h2')[2];
    if (!found) throw new Error('no second heading');
    return found;
  }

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
