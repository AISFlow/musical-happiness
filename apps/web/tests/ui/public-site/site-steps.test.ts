/**
 * The steps at the foot of a page of a published site (SiteNeighbors.svelte): the pages
 * read before and after it, by a press or by a key, each opened from its top with the
 * focus on its title; and none of it while the keys are somebody else's.
 */
import { cleanup, fireEvent, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { doc, image } from '../../support/body-docs.ts';
import { drawn, openSite, PAGES } from './site.support.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const cards = () =>
  screen.queryByTestId('site-neighbors') === null
    ? []
    : ['site-previous', 'site-next'].map((id) => screen.queryByTestId(id)?.getAttribute('href'));

describe('the steps of a site', () => {
  it('name the pages before and after, into the pages below and out of them', async () => {
    const { router } = await openSite('/s/handbook');
    await drawn('Welcome');
    const nav = screen.getByRole('navigation', { name: 'Previous and next page' });
    expect(nav).toHaveTextContent('Getting started');
    expect(cards()).toEqual([undefined, '/s/handbook/p2']);

    router.go({ kind: 'site', slug: 'handbook', pageId: 'p3' });
    await drawn('First day');
    expect(cards()).toEqual(['/s/handbook/p2', '/s/handbook/p4']);
    expect(screen.getByRole('link', { name: /^Previous\s+Getting started$/ })).toBeVisible();

    router.go({ kind: 'site', slug: 'handbook', pageId: 'p4' });
    await drawn('Policies');
    expect(cards()).toEqual(['/s/handbook/p3', undefined]);
  });

  it('are not there in a site of one page', async () => {
    await openSite('/s/handbook', { pages: PAGES.slice(0, 1) });
    await drawn('Welcome');
    expect(cards()).toEqual([]);
  });

  it('go between the cards of a board, but not from the list of them', async () => {
    const { router } = await openSite('/s/handbook', {
      containerKind: 'board',
      pages: [],
      cards: PAGES.map((page) => ({ ...page, parentId: '' })),
    });
    expect(await screen.findAllByTestId('site-card')).toHaveLength(4);
    expect(cards()).toEqual([]);
    router.go({ kind: 'site', slug: 'handbook', pageId: 'p2' });
    await drawn('Getting started');
    expect(cards()).toEqual(['/s/handbook/p1', '/s/handbook/p3']);
  });

  it('open the page at its top, with the focus on its title', async () => {
    const { router, scrolledTo } = await openSite('/s/handbook/p1');
    await drawn('Welcome');
    expect(document.activeElement).toBe(document.body);
    screen.getByTestId('site-next').focus();
    await fireEvent.click(screen.getByTestId('site-next'));
    expect(router.route).toMatchObject({ kind: 'site', slug: 'handbook', pageId: 'p2' });
    expect(scrolledTo).toHaveBeenCalledWith({ top: 0 });
    // Under a page that is still read there are none to press by mistake.
    expect(cards()).toEqual([]);
    expect(await drawn('Getting started')).toHaveFocus();
  });

  it('take the focus to no page that was opened otherwise since', async () => {
    const { router } = await openSite('/s/handbook/p1');
    await drawn('Welcome');
    await fireEvent.click(screen.getByTestId('site-next'));
    router.go({ kind: 'site', slug: 'handbook', pageId: 'p4' });
    expect(await drawn('Policies')).not.toHaveFocus();
    router.go({ kind: 'site', slug: 'handbook', pageId: 'p2' });
    expect(await drawn('Getting started')).not.toHaveFocus();
  });

  it('leave a press for a new tab to the browser', async () => {
    const { router } = await openSite('/s/handbook/p1');
    await drawn('Welcome');
    screen.getByTestId('site-next').addEventListener('click', (event) => {
      expect(event.defaultPrevented).toBe(false);
      event.preventDefault();
    });
    await fireEvent.click(screen.getByTestId('site-next'), { ctrlKey: true });
    expect(router.route).toMatchObject({ pageId: 'p1' });
  });
});

describe('the keys of the steps', () => {
  const at = (router: Awaited<ReturnType<typeof openSite>>['router']) =>
    router.route.kind === 'site' ? router.route.pageId : undefined;

  it('go on and back, faster than the pages come', async () => {
    const { router } = await openSite('/s/handbook/p1');
    await drawn('Welcome');
    await fireEvent.keyDown(document.body, { key: ']' });
    await fireEvent.keyDown(document.body, { key: ']' });
    expect(at(router)).toBe('p3');
    expect(await drawn('First day')).toHaveFocus();
    await fireEvent.keyDown(document.body, { key: '[' });
    expect(await drawn('Getting started')).toHaveFocus();
  });

  it('do nothing past either end', async () => {
    const { router } = await openSite('/s/handbook/p1');
    await drawn('Welcome');
    await fireEvent.keyDown(document.body, { key: '[' });
    expect(at(router)).toBe('p1');
  });

  it('are left alone with a modifier, held down, composed or typed in a field', async () => {
    const { router } = await openSite('/s/handbook/p1');
    await drawn('Welcome');
    const inits: KeyboardEventInit[] = [
      { ctrlKey: true },
      { metaKey: true },
      { altKey: true },
      { repeat: true },
      { isComposing: true },
    ];
    for (const init of inits) await fireEvent.keyDown(document.body, { key: ']', ...init });
    await fireEvent.keyDown(document.body, { key: 'ArrowRight', altKey: true });
    for (const tag of ['input', 'textarea', 'select']) {
      const field = document.body.appendChild(document.createElement(tag));
      await fireEvent.keyDown(field, { key: ']' });
      field.remove();
    }
    expect(at(router)).toBe('p1');
  });

  it('are a dialog’s while one is open', async () => {
    const { router } = await openSite('/s/handbook/p1');
    await drawn('Welcome');
    await fireEvent.click(screen.getByTestId('site-search'));
    await screen.findByTestId('site-search-dialog');
    await fireEvent.keyDown(document.body, { key: ']' });
    expect(at(router)).toBe('p1');
  });

  it('are the image’s while one is shown larger, the browser’s own dialog', async () => {
    const { router } = await openSite('/s/handbook/p2', {}, doc(image('pic', 'chart')));
    await drawn('Getting started');
    await fireEvent.click(screen.getByRole('button', { name: /chart/ }));
    const larger = await screen.findByTestId('image-lightbox');
    expect(larger).toHaveAttribute('open');
    await fireEvent.keyDown(larger, { key: ']' });
    await fireEvent.keyDown(larger, { key: '[' });
    expect(at(router)).toBe('p2');
    await fireEvent.keyDown(larger, { key: 'Escape' });
    expect(screen.queryByTestId('image-lightbox')).toBeNull();
    await fireEvent.keyDown(document.body, { key: ']' });
    expect(at(router)).toBe('p3');
  });

  it('are the contents’ while they are open over the page of a phone', async () => {
    const { router } = await openSite('/s/handbook/p1');
    await drawn('Welcome');
    await fireEvent.click(screen.getByTestId('site-contents-toggle'));
    await fireEvent.keyDown(document.body, { key: ']' });
    expect(at(router)).toBe('p1');
    await fireEvent.keyDown(document.body, { key: 'Escape' });
    await fireEvent.keyDown(document.body, { key: ']' });
    await waitFor(() => {
      expect(at(router)).toBe('p2');
    });
  });
});
