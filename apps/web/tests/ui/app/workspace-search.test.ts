/**
 * The search of the workspace over the backend in memory: before the server
 * has said whether it searches bodies it opens and goes by titles, and once
 * the server says it does, what was typed meanwhile is asked for, and what is
 * typed afterwards waits for its pause; "Nothing found." is not said while
 * the boards of every workspace are still asked for; nothing of an opening
 * outlives the search; no board of a workspace locked meanwhile is offered;
 * and a guest asks for no boards at all.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeAll, describe, expect, it, vi, type MockInstance } from 'vitest';

import WorkspaceSearch from '../../../src/app/WorkspaceSearch.svelte';
import { forgetRecentPlaces, rememberRecent } from '../../../src/app/recent-places.ts';
import { Router } from '../../../src/app/router.svelte.ts';
import { TYPING_PAUSE } from '$lib/features/search/search-session.svelte.ts';
import type { Container } from '$lib/logic/wire.ts';
import type { SearchHit } from '$lib/state/content-search.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { loadTemplates, openFirstBoard, setup } from '../../state/support.ts';

beforeAll(() => {
  // jsdom lays nothing out: the chosen row is scrolled to in a browser alone.
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(() => {
  cleanup();
  forgetRecentPlaces();
});

const wait = (ms: number): Promise<void> => new Promise((resolve) => setTimeout(resolve, ms));
const listbox = (): Element | null => document.querySelector('[role="listbox"]');

const NARWHAL: SearchHit = {
  kind: 'card',
  id: '01930000-0000-7000-8000-000000000901',
  containerId: '01930000-0000-7000-8000-000000000902',
  containerKind: 'board',
  containerTitle: 'Somewhere',
  title: 'Narwhal plan',
  snippet: [{ text: 'a narwhal of a body', matched: false }],
};

/** A promise and the ways to settle it. */
function deferred<T>(): {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (error: unknown) => void;
} {
  let resolve: (value: T) => void = () => undefined;
  let reject: (error: unknown) => void = () => undefined;
  const promise = new Promise<T>((settle, refuse) => {
    resolve = settle;
    reject = refuse;
  });
  return { promise, resolve, reject };
}

/** A search opened where a card was read last, whose lookup fails when `refuse` is called. */
async function openedOverRecents(): Promise<{
  workspace: Workspace;
  report: MockInstance<Workspace['report']>;
  refuse: (error: unknown) => void;
  unmount: () => void;
}> {
  const { workspace } = await openFirstBoard(setup(await loadTemplates()));
  rememberRecent(workspace.me?.id ?? '', workspace.info?.id ?? '', {
    id: NARWHAL.id,
    kind: 'card',
  });
  const lookup = deferred<never>();
  const resolve = vi.spyOn(workspace.backend.references, 'resolve').mockReturnValue(lookup.promise);
  const report = vi.spyOn(workspace, 'report');
  const { unmount } = await opened(workspace);
  await waitFor(() => {
    // The favorites ask too, and say nothing of a failure.
    expect(resolve).toHaveBeenCalledWith(workspace.info?.id, [NARWHAL.id]);
  });
  return { workspace, report, refuse: lookup.reject, unmount };
}

async function opened(workspace: Workspace): Promise<{
  field: HTMLElement;
  unmount: () => void;
}> {
  const { unmount } = render(WorkspaceSearch, { workspace, router: new Router('') });
  await fireEvent.click(await screen.findByTestId('open-search'));
  const field = await screen.findByTestId('search-field', {}, { timeout: 5000 });
  return { field, unmount };
}

describe('the search of the workspace while the server has not said', () => {
  it('goes by titles, then asks for what was typed once bodies are searched', async () => {
    const { workspace } = await openFirstBoard(setup(await loadTemplates()));
    const switched = deferred<boolean>();
    vi.spyOn(workspace.backend.search, 'enabled').mockReturnValue(switched.promise);
    const find = vi.spyOn(workspace.backend.search, 'find').mockResolvedValue([NARWHAL]);

    const { field } = await opened(workspace);
    expect(screen.queryByTestId('search-kinds')).toBeNull();
    await fireEvent.input(field, { target: { value: 'narwhal' } });
    await waitFor(() => {
      expect(screen.getByTestId('search-said')).toHaveTextContent('Nothing found.');
    });
    expect(find).not.toHaveBeenCalled();

    switched.resolve(true);
    expect(await screen.findByText(/a narwhal of a body/)).toBeInTheDocument();
    expect(find).toHaveBeenCalledOnce();
    expect(screen.getByTestId('search-kinds')).toBeInTheDocument();

    // What is typed afterwards waits for its pause, as ever: not a search a key.
    await fireEvent.input(field, { target: { value: 'narwhals' } });
    await fireEvent.input(field, { target: { value: 'narwhals of' } });
    await fireEvent.input(field, { target: { value: 'narwhals of the' } });
    await wait(TYPING_PAUSE / 5);
    expect(find).toHaveBeenCalledOnce();
    await waitFor(() => {
      expect(find).toHaveBeenCalledTimes(2);
    });
    expect(find).toHaveBeenLastCalledWith(
      expect.any(String),
      expect.objectContaining({ query: 'narwhals of the' }),
    );
  });
});

describe('what the search says while the boards of every workspace are asked for', () => {
  it('says it is searching, and that nothing was found once they have answered', async () => {
    const { workspace } = await openFirstBoard(setup(await loadTemplates()));
    vi.spyOn(workspace.backend.search, 'enabled').mockResolvedValue(false);
    const boards = deferred<Container[]>();
    vi.spyOn(workspace, 'searchBoards').mockReturnValue(boards.promise);

    const { field } = await opened(workspace);
    await fireEvent.input(field, { target: { value: 'no such title' } });
    await waitFor(() => {
      expect(listbox()).toHaveAttribute('aria-busy', 'true');
    });
    expect(screen.getByTestId('search-said')).toHaveTextContent('Searching…');
    expect(screen.queryAllByText('Nothing found.')).toEqual([]);

    boards.resolve([]);
    await waitFor(() => {
      expect(screen.getByTestId('search-said')).toHaveTextContent('Nothing found.');
    });
  });
});

describe('the end of the search', () => {
  it('asks nothing more once it is gone, even what was typed just before', async () => {
    const { workspace } = await openFirstBoard(setup(await loadTemplates()));
    vi.spyOn(workspace.backend.search, 'enabled').mockResolvedValue(true);
    const find = vi.spyOn(workspace.backend.search, 'find').mockResolvedValue([NARWHAL]);

    const { field, unmount } = await opened(workspace);
    await waitFor(() => {
      expect(screen.getByTestId('search-kinds')).toBeInTheDocument();
    });
    await fireEvent.input(field, { target: { value: 'narwhal' } });
    unmount();
    await wait(TYPING_PAUSE * 2);
    expect(find).not.toHaveBeenCalled();
  });

  it('says the places read last could not be looked up, while it is open', async () => {
    const { report, refuse } = await openedOverRecents();
    const offline = new Error('offline');

    refuse(offline);
    await waitFor(() => {
      expect(report).toHaveBeenCalledWith('load', offline);
    });
  });

  it('says nothing of the places read last once it is gone, though they fail after', async () => {
    const { report, refuse, unmount } = await openedOverRecents();

    unmount();
    refuse(new Error('offline'));
    await wait(0);
    expect(report).not.toHaveBeenCalled();
  });

  it('offers no board of a workspace locked while the boards were asked for', async () => {
    const { workspace } = await openFirstBoard(setup(await loadTemplates()));
    vi.spyOn(workspace.backend.search, 'enabled').mockResolvedValue(false);
    const own = workspace.workspaces.find((one) => one.kind === 'personal');
    const [some] = workspace.containers;
    if (!own || !some) throw new Error('the seed has no own space or no board');
    const far: Container = { ...some, id: 'far-board', workspaceId: own.id, title: 'Lagoon' };
    const boards = deferred<Container[]>();
    const asked = vi.spyOn(workspace, 'searchBoards').mockReturnValue(boards.promise);

    const { field } = await opened(workspace);
    await fireEvent.input(field, { target: { value: 'lagoon' } });
    await waitFor(() => {
      expect(asked).toHaveBeenCalledWith('lagoon');
    });
    // The own space takes its password while the answer is on its way.
    workspace.workspaces = workspace.workspaces.map((one) =>
      one.id === own.id ? { ...one, passwordRequired: true } : one,
    );
    boards.resolve([far]);
    await waitFor(() => {
      expect(screen.getByTestId('search-said')).toHaveTextContent('Nothing found.');
    });
    expect(screen.queryByTestId('search-more')).toBeNull();
    expect(document.body.textContent).not.toContain('Lagoon');
  });
});

describe('the search of a guest', () => {
  it('asks for no boards of other workspaces, so nothing is busy as they type', async () => {
    const { workspace } = await openFirstBoard(setup(await loadTemplates()));
    if (!workspace.info) throw new Error('no workspace');
    workspace.info = { ...workspace.info, role: 'guest' };
    vi.spyOn(workspace.backend.search, 'enabled').mockResolvedValue(false);
    const searchBoards = vi.spyOn(workspace, 'searchBoards');

    const { field } = await opened(workspace);
    await fireEvent.input(field, { target: { value: 'no such title' } });
    expect(listbox()).toHaveAttribute('aria-busy', 'false');
    expect(screen.getByTestId('search-said')).toHaveTextContent('Nothing found.');
    await wait(TYPING_PAUSE * 2);
    expect(searchBoards).not.toHaveBeenCalled();
  });
});
