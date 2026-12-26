/**
 * The commands of the search (⌘K): `>` and the button beside the field list
 * them alone and search for nothing; they are found in either language and run
 * by the keyboard, never by the Enter that ends a syllable; they stay out of
 * the way of what the search finds; a reader is offered only what they may do;
 * and what was opened last is one workspace's, and one reader's, alone.
 */
import { cleanup, fireEvent, screen, waitFor } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

import {
  forgetRecentPlaces,
  recentPlaces,
  rememberRecent,
} from '../../../src/app/recent-places.ts';
import { parseRoute } from '../../../src/app/route-path.ts';
import type { SearchHit } from '$lib/state/content-search.ts';
import { MemoryDiaries } from '$lib/state/memory/diaries.ts';

import { settle } from '../../state/support.ts';
import {
  chosen,
  command,
  field,
  openPalette,
  options,
  paletteWorld,
  placesIn,
  press,
  reopen,
  typeIn,
  withEveryPage,
  type PaletteWorld,
} from './palette-support.ts';

beforeAll(() => {
  // jsdom lays nothing out: the chosen row is scrolled to in a browser alone.
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(() => {
  cleanup();
  forgetRecentPlaces();
});

const HIT: SearchHit = {
  kind: 'card',
  id: '01930000-0000-7000-8000-000000000901',
  containerId: '01930000-0000-7000-8000-000000000902',
  containerKind: 'board',
  title: 'New cardigans',
  snippet: [],
};

async function loaded(): Promise<PaletteWorld> {
  const made = await paletteWorld();
  await made.workspace.load(made.shared);
  return made;
}

const listed = (): (string | undefined)[] => options().map((option) => option.dataset.command);

describe('the commands alone', () => {
  it('are listed for `>`, and searched for nowhere', async () => {
    const made = await loaded();
    vi.spyOn(made.backend.search, 'enabled').mockResolvedValue(true);
    const find = vi.spyOn(made.backend.search, 'find').mockResolvedValue([HIT]);
    const boards = vi.spyOn(made.workspace, 'searchBoards');
    await openPalette(made);
    expect(listed()).not.toContain('theme-dark');

    await typeIn('search-field', '>dark');
    expect(chosen()).toHaveAttribute('data-command', 'theme-dark');
    expect(listed()).not.toContain(undefined);
    expect(screen.queryByTestId('search-kinds')).toBeNull();
    expect(screen.queryByTestId('search-ask-ai')).toBeNull();
    // Longer than the search and the boards wait for the typing to stop.
    await new Promise((resolve) => setTimeout(resolve, 400));
    expect(find).not.toHaveBeenCalled();
    expect(boards).not.toHaveBeenCalled();

    // Without the mark, the same words are searched for again.
    await typeIn('search-field', 'dark');
    await waitFor(() => {
      expect(find).toHaveBeenCalledWith(made.shared, expect.objectContaining({ query: 'dark' }));
    });
  });

  it('are listed by the button, the words and the focus kept in the field', async () => {
    await openPalette(await loaded());
    await typeIn('search-field', 'dark');
    const mode = screen.getByTestId('command-mode');
    expect(mode).toHaveAttribute('aria-pressed', 'false');
    await fireEvent.click(mode);
    expect(mode).toHaveAttribute('aria-pressed', 'true');
    expect(field()).toHaveValue('>dark');
    expect(field()).toHaveFocus();
    await fireEvent.click(mode);
    expect(field()).toHaveValue('dark');
    expect(mode).toHaveAttribute('aria-pressed', 'false');
  });

  it.each([
    ['>theme dark', 'theme-dark'],
    ['>어둡게', 'theme-dark'],
    ['>다크', 'theme-dark'],
    ['>roomy', 'density-comfortable'],
    ['>습관', 'go-routines'],
    ['>지식 그래프', 'go-graph'],
    ['>workspace graph', 'go-graph'],
    ['>단축키', 'shortcuts'],
  ])('are found in either language: %s', async (typed, id) => {
    await openPalette(await loaded());
    await typeIn('search-field', typed);
    expect(chosen()).toHaveAttribute('data-command', id);
  });

  it('say that none matches', async () => {
    await openPalette(await loaded());
    await typeIn('search-field', '>zzzz');
    expect(options()).toHaveLength(0);
    expect(screen.getByTestId('search-said')).toHaveTextContent('No action matches.');
  });

  it('are chosen by the arrows, Home and End, around the ends', async () => {
    await openPalette(await loaded());
    await typeIn('search-field', '>');
    const all = options();
    expect(all.length).toBeGreaterThan(5);
    await press(field(), 'End');
    expect(chosen()).toBe(all.at(-1));
    expect(field()).toHaveAttribute('aria-activedescendant', all.at(-1)?.id);
    await press(field(), 'ArrowDown');
    expect(chosen()).toBe(all[0]);
    await press(field(), 'ArrowUp');
    expect(chosen()).toBe(all.at(-1));
    await press(field(), 'Home');
    expect(chosen()).toBe(all[0]);
  });
});

describe('running a command', () => {
  it('changes how the page looks, in the account, and closes', async () => {
    const made = await loaded();
    await openPalette(made);
    await typeIn('search-field', '>theme dark');
    await press(field(), 'Enter');
    await waitFor(() => {
      expect(screen.queryByTestId('search-dialog')).toBeNull();
    });
    expect(made.workspace.settings.theme).toBe('dark');
    await settle();
    expect((await made.backend.settings()).theme).toBe('dark');

    await reopen();
    await typeIn('search-field', '>밀도 촘촘');
    await press(field(), 'Enter');
    expect(made.workspace.settings.density).toBe('compact');

    // What is set now is said.
    await waitFor(() => {
      expect(screen.queryByTestId('search-dialog')).toBeNull();
    });
    await reopen();
    await typeIn('search-field', '>');
    expect(command('theme-dark')).toHaveTextContent('Current');
    expect(command('theme-light')).not.toHaveTextContent('Current');
  });

  it.each([
    ['as Chrome says it', { isComposing: true }],
    ['as Safari says it, the composition already over', { keyCode: 229 }],
  ])('is not done by the Enter that ends a syllable, %s', async (_, composing) => {
    const made = await loaded();
    await openPalette(made);
    await typeIn('search-field', '>다크');
    await press(field(), 'Enter', composing);
    await press(field(), 'Escape', composing);
    await settle();
    expect(screen.getByTestId('search-dialog')).toBeInTheDocument();
    expect(made.workspace.settings.theme).toBe('auto');
    await press(field(), 'Enter');
    expect(made.workspace.settings.theme).toBe('dark');
  });

  it('goes to a page of the workspace, and to the reader’s own', async () => {
    const made = await loaded();
    await openPalette(made);
    await typeIn('search-field', '>routines');
    expect(command('go-routines')).toHaveAttribute('href', `/w/${made.shared}/routines`);
    await press(field(), 'Enter');
    await waitFor(() => {
      expect(made.router.route).toMatchObject({ kind: 'routines', workspaceId: made.shared });
    });
    await reopen();
    await typeIn('search-field', '>오늘');
    await press(field(), 'Enter');
    await waitFor(() => {
      expect(made.router.route.kind).toBe('todayHub');
    });
  });

  it('goes to a view of the board shown', async () => {
    const made = await loaded();
    const board = made.workspace.sidebar.flatMap((entry) => entry.containers)[0];
    const opened = board && (await made.workspace.openBoard(board.id));
    const view = opened?.orderedViews.at(-1);
    if (!opened || !view) throw new Error('the seed has no board with a view');
    made.router.go({ workspaceId: made.shared, boardId: opened.boardId });
    await openPalette(made);
    await typeIn('search-field', `>View: ${view.title}`);
    await press(field(), 'Enter');
    await waitFor(() => {
      expect(made.router.route).toMatchObject({ boardId: opened.boardId, viewId: view.id });
    });
  });

  it('shows the shortcuts of the keyboard once the search has closed', async () => {
    await openPalette(await loaded());
    await typeIn('search-field', '>단축키');
    await press(field(), 'Enter');
    expect(await screen.findByTestId('shortcuts-dialog', {}, { timeout: 5000 })).toBeVisible();
    await waitFor(() => {
      expect(screen.queryByTestId('search-dialog')).toBeNull();
    });
  });
});

describe('the commands among what the search finds', () => {
  it('come last, and leave the first hit chosen', async () => {
    const made = await loaded();
    vi.spyOn(made.backend.search, 'enabled').mockResolvedValue(true);
    vi.spyOn(made.backend.search, 'find').mockResolvedValue([HIT]);
    await openPalette(made);
    await typeIn('search-field', 'new card');
    await waitFor(() => {
      expect(listed()).toEqual([undefined, 'create-card']);
    });
    expect(chosen()).toHaveAttribute('data-search-hit');
    await press(field(), 'ArrowDown');
    await press(field(), 'Enter');
    expect(await screen.findByTestId('create-form')).toHaveAttribute('data-kind', 'card');
  });

  it('wait for the hits when Enter comes before them, and run where there are none', async () => {
    const made = await loaded();
    vi.spyOn(made.backend.search, 'enabled').mockResolvedValue(true);
    const find = vi.spyOn(made.backend.search, 'find').mockResolvedValue([]);
    await openPalette(made);
    await screen.findByTestId('search-kinds');
    await typeIn('search-field', 'dark mode');
    await press(field(), 'Enter');
    expect(made.workspace.settings.theme).toBe('auto');
    await waitFor(() => {
      expect(made.workspace.settings.theme).toBe('dark');
    });
    expect(find).toHaveBeenCalledOnce();
  });

  // Words the end-to-end tests and people search for: none of them starts a command.
  it.each([
    'calendar',
    'notes',
    'study',
    'meeting',
    'issue',
    'personal',
    'card',
    '환불 규정',
    '#12',
  ])('are none for %s', async (typed) => {
    await openPalette(await loaded());
    await typeIn('search-field', typed);
    await settle();
    expect(listed().filter(Boolean)).toEqual([]);
  });
});

describe('what a reader may do', () => {
  const rows = (): HTMLElement[] =>
    Array.from(document.querySelectorAll<HTMLElement>('[data-command^="go-"]'));
  const pages = (): string[] => rows().map((row) => row.dataset.command?.slice(3) ?? '');

  it('goes to each page at the address the router reads as that page', async () => {
    const made = await paletteWorld();
    withEveryPage(made);
    await made.workspace.load(made.shared);
    await openPalette(made);
    await typeIn('search-field', '>');
    const kinds = rows().map((row) => {
      const route = parseRoute(row.getAttribute('href') ?? '', '');
      return [row.dataset.command, route.kind];
    });
    expect(kinds).toEqual([
      ['go-today', 'todayHub'],
      ['go-time', 'meTime'],
      ['go-library', 'library'],
      ['go-graph', 'graph'],
      ['go-routines', 'routines'],
      ['go-goals', 'goals'],
      ['go-reader', 'reader'],
      ['go-catalog', 'catalog'],
    ]);
  });

  it.each([
    ['member', ['today', 'time', 'library', 'graph', 'routines', 'goals', 'reader', 'catalog']],
    // As the sidebar has them for one invited to a board or two.
    ['guest', ['today', 'time', 'graph']],
  ] as const)('goes for a %s to the pages the sidebar has', async (role, there) => {
    const made = await paletteWorld();
    withEveryPage(made);
    made.world.workspace.role = role;
    await made.workspace.load(made.shared);
    await openPalette(made);
    await typeIn('search-field', '>');
    expect(pages()).toEqual(there);
  });

  it('leaves out of the own space the pages of a team', async () => {
    const made = await paletteWorld();
    withEveryPage(made);
    await made.workspace.load(made.own);
    await openPalette(made);
    await typeIn('search-field', '>');
    expect(pages()).toEqual(['today', 'time', 'library', 'routines', 'goals', 'catalog']);
  });

  it.each(['guest', 'member'] as const)(
    'offers a %s nothing to make where all is read only',
    async (role) => {
      const made = await paletteWorld();
      await placesIn(made, made.shared);
      made.world.workspace.role = role;
      for (const [id, members] of made.world.members) {
        made.world.members.set(
          id,
          members.map((one) => ({ ...one, role: 'viewer' as const })),
        );
      }
      await made.workspace.load(made.shared);
      const writes = vi.spyOn(made.backend, 'createCard');
      await openPalette(made);
      await typeIn('search-field', '>');
      for (const kind of ['card', 'page', 'journal_entry', 'expense']) {
        await waitFor(() => {
          expect(command(`create-${kind}`)).toHaveTextContent('Read only');
        });
        expect(command(`create-${kind}`)).toHaveAttribute('aria-disabled', 'true');
      }
      const row = command('create-card');
      if (row) await fireEvent.click(row);
      await settle();
      expect(screen.queryByTestId('create-form')).toBeNull();
      // Nor among what the search finds.
      await typeIn('search-field', 'new card');
      await settle();
      expect(command('create-card')).toBeNull();
      expect(writes).not.toHaveBeenCalled();
    },
  );

  it('offers a guest the board they may write in', async () => {
    const made = await paletteWorld();
    made.world.workspace.role = 'guest';
    await made.workspace.load(made.shared);
    await openPalette(made);
    await typeIn('search-field', '>new card');
    await waitFor(() => {
      expect(command('create-card')).not.toHaveAttribute('aria-disabled');
    });
  });

  it('has no command for a kind the workspace has no place for', async () => {
    await openPalette(await loaded());
    await typeIn('search-field', '>');
    expect(command('create-expense')).toBeNull();
    expect(command('create-journal_entry')).toBeNull();
    expect(command('create-card')).not.toBeNull();
  });

  it('asks again after an answer that failed', async () => {
    const made = await loaded();
    const ask = vi.spyOn(made.backend, 'myPermissions').mockRejectedValueOnce(new Error('gone'));
    await openPalette(made);
    await typeIn('search-field', '>new card');
    await waitFor(() => {
      expect(command('create-card')).toHaveTextContent('Could not check');
    });
    await press(field(), 'Enter');
    expect(await screen.findByTestId('create-form')).toBeInTheDocument();
    expect(ask.mock.calls.length).toBeGreaterThan(1);
  });
});

describe('a diary', () => {
  it('is never asked for, listed or written by the commands, in the space it is in', async () => {
    const made = await paletteWorld();
    const diary = await made.backend.diary.createDiary(made.own, { title: 'Secret diary' });
    await placesIn(made, made.own);
    await made.workspace.load(made.own);
    made.router.go({ workspaceId: made.own, diaryId: diary.id });
    const asked = vi.spyOn(made.backend, 'myPermissions');
    const find = vi.spyOn(made.backend.search, 'find');
    // Every call there is of a diary, whatever it does.
    const { diary: calls } = made.backend;
    const members = Object.getOwnPropertyDescriptors(MemoryDiaries.prototype);
    const spies = Object.entries(members)
      .filter(([name, member]) => name !== 'constructor' && typeof member.value === 'function')
      .map(([name]) => vi.spyOn(calls, name as 'createEntry'));
    // The versions of its bodies are behind a getter.
    const versions = vi.spyOn(calls, 'bodyVersions', 'get');
    expect(spies.length).toBeGreaterThan(10);
    await openPalette(made);
    await typeIn('search-field', '>');
    await waitFor(() => {
      expect(command('create-journal_entry')).not.toHaveAttribute('aria-disabled');
    });
    for (const typed of ['>diary', '>다이어리', '>Secret']) {
      await typeIn('search-field', typed);
      for (const option of options()) expect(option).not.toHaveTextContent(/diary|다이어리/i);
    }
    await typeIn('search-field', '>new journal entry');
    await press(field(), 'Enter');
    await screen.findByTestId('create-form');
    expect(screen.getByTestId('create-target')).not.toHaveTextContent('Secret diary');
    expect(screen.getByTestId('create-target')).toHaveTextContent('Lab log');
    expect(asked).not.toHaveBeenCalledWith(diary.id);
    expect(find).not.toHaveBeenCalled();
    for (const spy of [...spies, versions]) expect(spy).not.toHaveBeenCalled();
  });
});

describe('what was opened last', () => {
  it('is of the workspace shown alone, and cleared of it alone', async () => {
    const made = await paletteWorld();
    const here = await made.backend.wiki.createWiki(made.shared, {
      title: 'Team handbook',
      visibility: 'private',
    });
    const there = await made.backend.wiki.createWiki(made.own, {
      title: 'Private plans',
      visibility: 'private',
    });
    await made.workspace.load(made.shared);
    const me = made.workspace.me?.id ?? '';
    const other = '01930000-0000-7000-8000-000000000777';
    rememberRecent(me, made.shared, { id: here.id, kind: 'container' });
    rememberRecent(me, made.own, { id: there.id, kind: 'container' });
    rememberRecent(other, made.shared, { id: here.id, kind: 'container' });

    await openPalette(made);
    expect(await screen.findByTestId('search-recent')).toHaveTextContent('Team handbook');
    expect(document.body).not.toHaveTextContent('Private plans');

    await fireEvent.click(screen.getByTestId('search-clear-recent'));
    expect(screen.queryByTestId('search-recent')).toBeNull();
    expect(screen.queryByTestId('search-clear-recent')).toBeNull();
    expect(field()).toHaveFocus();
    expect(recentPlaces(me, made.shared)).toEqual([]);
    // The other workspace's, and another reader's on this browser, are theirs.
    expect(recentPlaces(me, made.own)).toHaveLength(1);
    expect(recentPlaces(other, made.shared)).toHaveLength(1);
  });

  it('goes with the workspace when it is left, with the search open', async () => {
    const made = await paletteWorld();
    const here = await made.backend.wiki.createWiki(made.shared, {
      title: 'Team handbook',
      visibility: 'private',
    });
    await made.workspace.load(made.shared);
    const me = made.workspace.me?.id ?? '';
    rememberRecent(me, made.shared, { id: here.id, kind: 'container' });
    await openPalette(made);
    await screen.findByTestId('search-recent');

    await made.workspace.enter(made.own);
    await waitFor(() => {
      expect(screen.queryByTestId('search-dialog')).toBeNull();
    });
    await reopen();
    await settle();
    expect(screen.queryByTestId('search-recent')).toBeNull();
    expect(document.body).not.toHaveTextContent('Team handbook');
  });

  it('is not shown in the workspace gone to by an answer that comes late', async () => {
    const made = await loaded();
    const me = made.workspace.me?.id ?? '';
    const [board] = made.workspace.sidebar.flatMap((entry) => entry.containers);
    const [card] = await made.backend.cards(board?.id ?? '');
    if (!card) throw new Error('the seed has no card');
    rememberRecent(me, made.shared, { id: card.id, kind: 'card' });
    const { references } = made.backend;
    const resolve = references.resolve.bind(references);
    let answer: () => void = () => undefined;
    const late = new Promise<void>((resolved) => {
      answer = resolved;
    });
    const held = vi.fn();
    vi.spyOn(references, 'resolve').mockImplementation(async (workspaceId, ids) => {
      const found = await resolve(workspaceId, ids);
      if (ids.includes(card.id)) {
        held(found);
        await late;
      }
      return found;
    });
    await openPalette(made);
    await waitFor(() => {
      expect(held).toHaveBeenCalledWith([expect.objectContaining({ title: card.title })]);
    });
    await made.workspace.enter(made.own);
    await reopen();
    answer();
    await settle();
    expect(screen.queryByTestId('search-recent')).toBeNull();
    expect(document.body).not.toHaveTextContent(card.title);
  });

  it('is cleared by its command', async () => {
    const made = await loaded();
    const me = made.workspace.me?.id ?? '';
    const board = made.workspace.containers.find((one) => one.kind === 'board' && !one.isTemplate);
    rememberRecent(me, made.shared, { id: board?.id ?? '', kind: 'container' });
    await openPalette(made);
    await screen.findByTestId('search-recent');
    await typeIn('search-field', '>clear recent');
    await press(field(), 'Enter');
    expect(command('clear-recent')).toBeNull();
    expect(recentPlaces(me, made.shared)).toEqual([]);
    await typeIn('search-field', '');
    await settle();
    expect(screen.queryByTestId('search-recent')).toBeNull();
  });

  it('is none where the browser keeps nothing, and the search opens all the same', async () => {
    const made = await loaded();
    const refuse = (): never => {
      throw new DOMException('denied', 'SecurityError');
    };
    const spies = [
      vi.spyOn(Storage.prototype, 'getItem').mockImplementation(refuse),
      vi.spyOn(Storage.prototype, 'setItem').mockImplementation(refuse),
      vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(refuse),
    ];
    try {
      await openPalette(made);
      await settle();
      expect(options().length).toBeGreaterThan(0);
      expect(screen.queryByTestId('search-recent')).toBeNull();
      await typeIn('search-field', '>theme dark');
      expect(chosen()).toHaveAttribute('data-command', 'theme-dark');
    } finally {
      for (const spy of spies) spy.mockRestore();
    }
  });
});

describe('a workspace that locks', () => {
  it('closes the shortcuts the search opened', async () => {
    const made = await loaded();
    await openPalette(made);
    await typeIn('search-field', '>shortcuts');
    await press(field(), 'Enter');
    await screen.findByTestId('shortcuts-dialog', {}, { timeout: 5000 });
    flushSync(() => {
      made.workspace.entered = 'password';
      made.workspace.info = undefined;
    });
    await waitFor(() => {
      expect(screen.queryByTestId('shortcuts-dialog')).toBeNull();
    });
  });

  it('closes the commands, and the form with what was typed in it', async () => {
    const made = await loaded();
    await openPalette(made);
    await typeIn('search-field', '>new card');
    await waitFor(() => {
      expect(command('create-card')).not.toHaveAttribute('aria-disabled');
    });
    await press(field(), 'Enter');
    await screen.findByTestId('create-form');
    await typeIn('create-title', 'Not for others');
    flushSync(() => {
      made.workspace.entered = 'password';
      made.workspace.info = undefined;
    });
    await waitFor(() => {
      expect(screen.queryByTestId('search-dialog')).toBeNull();
    });
    expect(screen.queryByDisplayValue('Not for others')).toBeNull();
  });
});
