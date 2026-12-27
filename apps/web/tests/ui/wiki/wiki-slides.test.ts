/** A wiki's page shown as slides: how it opens, what its keys do, and that the page is given back. */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, expect, it, vi } from 'vitest';

import type { DocNode } from '$lib/editor/schema.ts';
import { WikiStore } from '$lib/state/wiki.svelte.ts';

import { settle, setup } from '../../state/support.ts';
import SlidesPageHarness from './SlidesPageHarness.svelte';

const p = (text: string): DocNode => ({ type: 'paragraph', content: [{ type: 'text', text }] });
const h = (text: string): DocNode => ({ ...p(text), type: 'heading', attrs: { level: 2 } });
const RAW = '<img src=x onerror=alert(1)>';
const BODY: DocNode = {
  type: 'doc',
  content: [
    p('Opening'),
    { type: 'blockquote', content: [p('Note: smile')] },
    { type: 'horizontalRule' },
    h('Plan'),
    p(RAW),
    {
      type: 'taskList',
      content: [{ type: 'taskItem', attrs: { checked: false }, content: [p('Ask')] }],
    },
    h('Costs'),
    { type: 'horizontalRule' },
    p('Thanks'),
  ],
};

const ended: (() => void)[] = [];
afterEach(() => {
  cleanup();
  for (const end of ended.splice(0)) end();
  vi.restoreAllMocks();
});

async function openPage(kind: 'wiki' | 'journal' = 'wiki'): Promise<void> {
  const { workspace, backend, world } = setup();
  await workspace.load();
  const made = await backend.wiki.createWiki(world.workspace.id, {
    title: 'W',
    visibility: 'open',
  });
  await workspace.load();
  const wiki = new WikiStore(workspace, made.id);
  await wiki.load();
  const stop = workspace.activateContainer(wiki);
  ended.push(stop, () => {
    wiki.close();
  });
  const { id } = await backend.wiki.createPage(made.id, { title: 'Handbook' });
  await settle();
  const store = wiki.showPage(id);
  await waitFor(() => {
    expect(wiki.page(id)).toBeDefined();
  });
  const page = wiki.page(id);
  if (!store || !page || !wiki.container) throw new Error('the page');
  vi.spyOn(store, 'body', 'get').mockReturnValue(BODY);
  vi.spyOn(store, 'room', 'get').mockReturnValue(undefined);
  vi.spyOn(wiki, 'container', 'get').mockReturnValue({ ...wiki.container, kind });
  render(SlidesPageHarness, { props: { wiki, store, page } });
}

const press = (key: string, more: KeyboardEventInit = {}) =>
  fireEvent.keyDown(document.activeElement ?? document.body, { key, ...more });
const count = () => screen.getByTestId('wiki-slides-count').textContent.trim();
const focused = () => (document.activeElement as HTMLElement).dataset.testid;

async function present(): Promise<HTMLElement> {
  const button = screen.getByTestId('page-present');
  button.focus();
  await fireEvent.click(button);
  return screen.findByTestId('wiki-slides');
}

it('covers the page while it is shown, and gives it and the focus back', async () => {
  await openPage();
  const show = await present();
  expect([show.role, show.ariaModal, show.ariaLabel]).toEqual([
    'dialog',
    'true',
    'Slides of Handbook',
  ]);
  expect(document.activeElement).toBe(show);
  const behind = screen.getByTestId('page-view').closest('body > *');
  expect(behind).toHaveAttribute('inert');
  await press('Escape');
  await waitFor(() => {
    expect(focused()).toBe('page-present');
  });
  expect(screen.queryByTestId('wiki-slides')).toBeNull();
  expect(behind).not.toHaveAttribute('inert');
});

it('is in the menu of a wiki page, and nowhere in a diary', async () => {
  await openPage();
  await fireEvent.click(screen.getByTestId('page-menu'));
  await fireEvent.click(await screen.findByText('Present as slides'));
  expect(await screen.findByTestId('wiki-slides')).toBeTruthy();
  cleanup();

  await openPage('journal');
  expect(screen.queryByTestId('page-present')).toBeNull();
  await fireEvent.click(screen.getByTestId('page-menu'));
  expect(await screen.findByText('Copy link')).toBeTruthy();
  expect(screen.queryByText('Present as slides')).toBeNull();
});

it('turns at the keys, but not at those of something opened over it', async () => {
  await openPage();
  await present();
  const steps: [string, string][] = [
    ['ArrowRight', '2 / 3'],
    [' ', '3 / 3'],
    ['PageDown', '3 / 3'],
    ['PageUp', '2 / 3'],
    ['Home', '1 / 3'],
    ['End', '3 / 3'],
    ['ArrowLeft', '2 / 3'],
  ];
  for (const [key, at] of steps) {
    await press(key);
    expect(count(), key).toBe(at);
  }
  await press('ArrowRight', { altKey: true });
  const over = document.body.appendChild(document.createElement('div'));
  over.role = 'dialog';
  await press('ArrowRight');
  over.remove();
  expect(count()).toBe('2 / 3');
});

it('keeps Tab in the talk, and hears its keys on a box of a checklist too', async () => {
  await openPage();
  await present();
  await press('Tab');
  expect(focused()).toBe('wiki-slides-previous');
  await press('Tab', { shiftKey: true });
  expect(focused()).toBe('wiki-slides-end');
  await press('ArrowRight');
  await press('Tab');
  expect(document.activeElement).toBe(screen.getByRole('checkbox'));
  await press(' ');
  expect(count()).toBe('3 / 3');
});

it('shows what is written as text, and the notes to the speaker alone', async () => {
  await openPage();
  await present();
  expect(screen.getByTestId('wiki-slide')).not.toHaveTextContent('smile');
  await press('n');
  expect(screen.getByTestId('wiki-slides-notes')).toHaveTextContent('smile');
  await press('ArrowRight');
  expect(screen.getByTestId('wiki-slide')).toHaveTextContent(RAW);
  expect(screen.getByTestId('wiki-slide').querySelector('img')).toBeNull();
});

it('parts the page at its headings instead, and stays at what is shown', async () => {
  await openPage();
  await present();
  await press('End');
  await fireEvent.click(screen.getByTestId('wiki-slides-split-headings'));
  expect(screen.getByTestId('wiki-slides-split-headings')).toHaveAttribute('aria-pressed', 'true');
  expect(screen.getByTestId('wiki-slide')).toHaveTextContent('Costs');
  expect(screen.getByTestId('wiki-slide')).toHaveTextContent('Thanks');
});

it('goes to a slide of the overview, which Escape closes before the talk', async () => {
  await openPage();
  await present();
  await press('g');
  expect(document.activeElement).toHaveTextContent('Handbook');
  await press('End');
  await fireEvent.click(document.activeElement ?? document.body);
  expect(count()).toBe('3 / 3');
  await press('g');
  await press('Escape');
  expect(screen.queryByTestId('wiki-slides-grid')).toBeNull();
  expect(screen.getByTestId('wiki-slides')).toBeTruthy();
});

it('counts the time from a start to a pause, and from nothing again', async () => {
  await openPage();
  await present();
  const now = vi.spyOn(Date, 'now').mockReturnValue(1_000_000);
  const shown = () => screen.getByTestId('wiki-slides-timer').textContent.trim();
  await press('t');
  now.mockReturnValue(1_000_000 + 65_000);
  await press('t');
  expect(shown()).toBe('01:05');
  await fireEvent.click(screen.getByTestId('wiki-slides-timer-reset'));
  expect(shown()).toBe('00:00');
});

it('turns at a finger drawn across, and not at one drawn down', async () => {
  await openPage();
  await present();
  const draw = async (x: number, y: number): Promise<void> => {
    const slide = screen.getByTestId('wiki-slide');
    await fireEvent.touchStart(slide, { touches: [{ clientX: 200, clientY: 200 }] });
    await fireEvent.touchEnd(slide, { changedTouches: [{ clientX: 200 + x, clientY: 200 + y }] });
  };
  await draw(-90, 10);
  expect(count()).toBe('2 / 3');
  await draw(-60, 200);
  expect(count()).toBe('2 / 3');
  await draw(90, 0);
  expect(count()).toBe('1 / 3');
});

it('takes the whole screen where it may, and ends as the browser leaves it', async () => {
  const root = document.documentElement;
  let full: Element | null = null;
  const change = (to: Element | null): Promise<void> => {
    full = to;
    document.dispatchEvent(new Event('fullscreenchange'));
    return Promise.resolve();
  };
  Object.defineProperty(document, 'fullscreenElement', { configurable: true, get: () => full });
  root.requestFullscreen = () => change(root);
  ended.push(() => {
    Reflect.deleteProperty(document, 'fullscreenElement');
    Reflect.deleteProperty(root, 'requestFullscreen');
  });
  await openPage();
  await present();
  expect(full).toBe(root);
  await change(null);
  await waitFor(() => {
    expect(screen.queryByTestId('wiki-slides')).toBeNull();
  });
});
