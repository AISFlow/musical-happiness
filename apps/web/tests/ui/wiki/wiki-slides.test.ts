/** A wiki's page shown as slides: how it opens, what its keys do, and that the page is given back. */
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, expect, it, vi } from 'vitest';

import BoardViewHost from '../../../src/app/embedded/BoardViewHost.svelte';
import SyncedBlockHost from '../../../src/app/embedded/SyncedBlockHost.svelte';
import TransclusionHost from '../../../src/app/embedded/TransclusionHost.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import { watchPreviewIntent } from '$lib/editor/reference-preview.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import { embeddedActionButtons } from '$lib/state/embedded-action-buttons.svelte.ts';
import { embeddedBoards } from '$lib/state/embedded-board.svelte.ts';
import type { PageStore } from '$lib/state/page.svelte.ts';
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
    p('Thanks <!-- notes: bow -->'),
  ],
};

const ended: (() => void)[] = [];
afterEach(() => {
  cleanup();
  for (const end of ended.splice(0)) end();
  vi.restoreAllMocks();
});

interface Opened extends ReturnType<typeof setup> {
  readonly store: PageStore;
  readonly wikiId: string;
}

async function openPage(kind: 'wiki' | 'journal' = 'wiki', body = BODY): Promise<Opened> {
  const opened = setup();
  const { workspace, backend, world } = opened;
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
    expect(store?.status).toBe('ready');
  });
  const page = wiki.page(id);
  if (!store || !page || !wiki.container) throw new Error('the page');
  vi.spyOn(store, 'body', 'get').mockReturnValue(body);
  vi.spyOn(store, 'room', 'get').mockReturnValue(undefined);
  vi.spyOn(wiki, 'container', 'get').mockReturnValue({ ...wiki.container, kind });
  render(SlidesPageHarness, { props: { wiki, store, page } });
  return { ...opened, store, wikiId: made.id };
}

const press = (key: string, more: KeyboardEventInit = {}) =>
  fireEvent.keyDown(document.activeElement ?? document.body, { key, ...more });
const count = () => screen.getByTestId('wiki-slides-count').textContent.trim();
const focused = () => (document.activeElement as HTMLElement).dataset.testid;

/** A view of the board of the world as a table of each card's status, which is changed in it. */
async function statusView({ backend, world }: Opened): Promise<string> {
  const board = [...world.containers.values()].find((one) => one.kind === 'board');
  const status = board?.cardProperties.find((property) => property.type === 'select');
  const [view] = board ? await backend.views(board.id) : [];
  if (!board || !status || !view) throw new Error('the board');
  const fields = { ...view.fields, viewType: 'table' as const, shownProperties: [status.id] };
  return (await backend.createView(board.id, { title: 'Table', fields })).id;
}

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

it('is offered once there is a body to show', async () => {
  const { store } = await openPage();
  store.status = 'loading';
  await tick();
  expect(screen.queryByTestId('page-present')).toBeNull();
  store.status = 'ready';
  await tick();
  expect(screen.getByTestId('page-present')).toBeTruthy();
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

it('leaves the keys that scroll to the notes while they have the focus', async () => {
  await openPage();
  await present();
  await press('n');
  await press('ArrowRight');
  screen.getByTestId('wiki-slides-notes').focus();
  for (const key of ['PageDown', 'ArrowDown', 'ArrowUp', 'PageUp']) {
    // Not prevented: the browser scrolls what has the focus.
    expect(await press(key), key).toBe(true);
  }
  expect(count()).toBe('2 / 3');
});

it('shows the next notes from their beginning, the focus still on them', async () => {
  await openPage();
  await present();
  await press('n');
  const notes = screen.getByTestId('wiki-slides-notes');
  notes.focus();
  notes.scrollTop = 40;
  await press('ArrowRight');
  await press('ArrowRight');
  expect([notes.textContent.includes('bow'), notes.scrollTop]).toEqual([true, 0]);
  expect(document.activeElement).toBe(notes);
});

it('leaves Escape to what is open in a slide, and ends at the next one', async () => {
  await openPage();
  await present();
  const slide = screen.getByTestId('wiki-slide');
  const enlarged = slide.appendChild(document.createElement('dialog'));
  enlarged.setAttribute('open', '');
  await press('Escape');
  await press('ArrowRight');
  enlarged.remove();
  const list = slide.appendChild(document.createElement('button'));
  list.addEventListener('keydown', (event) => {
    event.stopPropagation();
  });
  list.focus();
  await press('Escape');
  expect(count()).toBe('1 / 3');
  list.remove();
  await press('Escape');
  expect(screen.queryByTestId('wiki-slides')).toBeNull();
});

it(
  'shows the room no note of an embedded block, changes nothing by it, and previews no page',
  { timeout: 20_000 },
  async () => {
    const page = await openPage();
    const { workspace, backend, world, wikiId, store } = page;
    const viewId = await statusView(page);
    const board = { type: 'boardView', attrs: { viewId } };
    const { id } = await backend.wiki.createPage(wikiId, { title: 'Other' });
    const noted = { type: 'blockquote', content: [p('Note: secret')] };
    const other = world.blocks.get(id);
    if (!other) throw new Error('the other page');
    const heading = 'Seen <!-- notes: secret -->';
    other.body = { type: 'doc', content: [p('Above'), h(heading), noted, p('Below'), board] };
    const actionsJson = JSON.stringify([
      { type: 'open_target', targetKind: 'url', href: 'https://example.com/' },
    ]);
    const synced = await (
      await backend.syncedBlocks()
    ).create(world.workspace.id, {
      sourceContainerId: wikiId,
      bodyJson: {
        type: 'doc',
        content: [
          p('Shared'),
          noted,
          board,
          { type: 'actionButton', attrs: { label: 'Make a card', actionsJson } },
        ],
      },
    });
    const run = vi.fn(() => () => undefined);
    embeddedActionButtons(workspace).drawing = { mount: run };
    render(TransclusionHost, { props: { workspace } });
    const router = new Router('');
    render(SyncedBlockHost, { props: { workspace, router } });
    render(BoardViewHost, { props: { workspace, router } });
    vi.spyOn(store, 'body', 'get').mockReturnValue({
      type: 'doc',
      content: [
        board,
        { type: 'transclusion', attrs: { id, heading } },
        { type: 'syncedBlock', attrs: { id: synced.id } },
        { type: 'paragraph', content: [{ type: 'reference', attrs: { id } }] },
      ],
    });
    await present();
    const slide = screen.getByTestId('wiki-slide');
    // Both are drawn by chunks of their own, fetched here for the first time.
    await waitFor(
      () => {
        expect(slide).toHaveTextContent(/Seen.*Below.*Shared.*Make a card/);
        expect(within(slide).getAllByText('Alpha')).toHaveLength(3);
      },
      { timeout: 10_000 },
    );
    expect(slide).not.toHaveTextContent(/secret|Above/);
    const controls = '[data-embedded-view] :is(button, input, select):enabled';
    expect(slide.querySelector(controls)).toBeNull();
    const elsewhere = document.body.appendChild(document.createElement('div'));
    ended.push(embeddedBoards(workspace).host?.mount(elsewhere, viewId) ?? vi.fn());
    const editable = () => {
      expect(elsewhere.querySelector(controls)).not.toBeNull();
    };
    await waitFor(editable, { timeout: 10_000 });
    expect(within(slide).getByText('Make a card')).toBeDisabled();
    expect(run).not.toHaveBeenCalled();

    const show = vi.fn();
    ended.push(watchPreviewIntent(document.body, { show, hide: vi.fn() }));
    await fireEvent.focusIn(slide.querySelector('[data-reference]') ?? slide);
    expect(show).not.toHaveBeenCalled();
  },
);

it('parts the page at its headings instead, and stays at what is shown', async () => {
  await openPage();
  await present();
  await press('End');
  await fireEvent.click(screen.getByTestId('wiki-slides-split-headings'));
  expect(screen.getByTestId('wiki-slides-split-headings')).toHaveAttribute('aria-pressed', 'true');
  expect(screen.getByTestId('wiki-slide')).toHaveTextContent('Costs');
  expect(screen.getByTestId('wiki-slide')).toHaveTextContent('Thanks');
  await fireEvent.click(screen.getByTestId('wiki-slides-split-rule'));
  expect(count()).toBe('2 / 3');
});

it('goes to a slide of the overview, which Escape closes before the talk', async () => {
  await openPage();
  await present();
  await press('g');
  expect(document.activeElement).toHaveTextContent('Handbook');
  await press('End');
  await fireEvent.click(document.activeElement ?? document.body);
  expect(count()).toBe('3 / 3');
  // What had the focus goes with its slide: the talk has it, and not nothing.
  await press('Home');
  await press('ArrowRight');
  screen.getByRole('checkbox').focus();
  await press('g');
  await press('Home');
  await fireEvent.click(document.activeElement ?? document.body);
  await waitFor(() => {
    expect(focused()).toBe('wiki-slides');
  });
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
  // Escape was for what is open over the slides, or in one: they stay, in the window.
  const viewer = document.body.appendChild(document.createElement('div'));
  viewer.role = 'dialog';
  await change(null);
  viewer.remove();
  await change(root);
  const list = screen.getByTestId('wiki-slide').appendChild(document.createElement('button'));
  list.setAttribute('aria-expanded', 'true');
  await change(null);
  list.remove();
  await tick();
  expect(screen.getByTestId('wiki-slides')).toBeTruthy();
  await change(root);
  await change(null);
  await waitFor(() => {
    expect(screen.queryByTestId('wiki-slides')).toBeNull();
  });
});
