/**
 * The commands of the search (⌘K) a reader is offered: only what they may do, as
 * the workspace, its boards and their answers say. The commands themselves are
 * in `command-palette.test.ts`.
 */
import { cleanup, fireEvent, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

import { forgetRecentPlaces } from '../../../src/app/recent-places.ts';
import { parseRoute } from '../../../src/app/route-path.ts';
import { BackendError } from '$lib/state/backend.ts';

import { settle } from '../../state/support.ts';
import {
  command,
  field,
  openPalette,
  paletteWorld,
  placesIn,
  press,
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

async function loaded(): Promise<PaletteWorld> {
  const made = await paletteWorld();
  await made.workspace.load(made.shared);
  return made;
}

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
    const kinds = rows().map((row) => parseRoute(row.getAttribute('href') ?? '', '').kind);
    expect(pages().map((page, at) => [page, kinds[at]])).toEqual([
      ['today', 'todayHub'],
      ['learning-today', 'learningToday'],
      ['reviews-today', 'reviewsToday'],
      ['my-work', 'my-work'],
      ['time', 'meTime'],
      ['library', 'library'],
      ['graph', 'graph'],
      ['routines', 'routines'],
      ['goals', 'goals'],
      ['reader', 'reader'],
      ['catalog', 'catalog'],
      ['migrate', 'migrate'],
    ]);
  });

  it.each([
    [
      'member',
      'today learning-today reviews-today my-work time library graph routines goals reader catalog migrate',
    ],
    // As the app has them for one invited to a board or two.
    ['guest', 'today learning-today reviews-today my-work time graph'],
  ] as const)('goes for a %s to the pages the app has for them', async (role, there) => {
    const made = await paletteWorld();
    withEveryPage(made);
    made.world.workspace.role = role;
    await made.workspace.load(made.shared);
    await openPalette(made);
    await typeIn('search-field', '>');
    expect(pages().join(' ')).toBe(there);
  });

  it('has no page for what the server has not', async () => {
    const made = await paletteWorld();
    Object.assign(made.backend, { course: undefined, migrations: undefined });
    await made.workspace.load(made.shared);
    await openPalette(made);
    await typeIn('search-field', '>');
    expect(pages().filter((page) => /-today$|migrate/.test(page))).toEqual([]);
  });

  it('leaves out of the own space the pages of a team', async () => {
    const made = await paletteWorld();
    withEveryPage(made);
    await made.workspace.load(made.own);
    await openPalette(made);
    await typeIn('search-field', '>');
    expect(pages().join(' ')).toBe(
      'today learning-today reviews-today my-work time library routines goals catalog migrate',
    );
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

  it.each([404, 403] as const)(
    'looks past a board that answers %i, to the next',
    async (status) => {
      const made = await loaded();
      const [gone] = made.workspace.sidebar.flatMap((entry) => entry.containers);
      const permissions = made.backend.myPermissions.bind(made.backend);
      vi.spyOn(made.backend, 'myPermissions').mockImplementation((id) =>
        id === gone?.id ? Promise.reject(new BackendError(status)) : permissions(id),
      );
      await openPalette(made);
      await typeIn('search-field', '>new card');
      await waitFor(() => {
        expect(command('create-card')).not.toHaveAttribute('aria-disabled');
      });
      await press(field(), 'Enter');
      await screen.findByTestId('create-form');
      const target = screen.getByTestId<HTMLSelectElement>('create-target');
      expect(target.value).not.toBe(gone?.id);
      expect(target.value).not.toBe('');
    },
  );

  it.each([
    ['the connection', new BackendError(0)],
    ['the server', new BackendError(503)],
    [
      'the account, on every board alike',
      new BackendError(403, { reason: 'processing_suspended' }),
    ],
  ])('could not check where the refusal is of %s, not of a board', async (_, refused) => {
    const made = await loaded();
    const ask = vi.spyOn(made.backend, 'myPermissions').mockRejectedValue(refused);
    await openPalette(made);
    await typeIn('search-field', '>new card');
    await waitFor(() => {
      expect(command('create-card')).toHaveTextContent('Could not check');
    });
    expect(ask).toHaveBeenCalledOnce();
  });

  it('is asked of no board after the search closes', async () => {
    const made = await loaded();
    const boards = made.workspace.containers.filter((one) => one.kind === 'board');
    expect(boards.length).toBeGreaterThan(2);
    for (const { id } of boards) {
      const members = made.world.members.get(id) ?? [];
      made.world.members.set(
        id,
        members.map((one) => ({ ...one, role: 'viewer' as const })),
      );
    }
    const permissions = made.backend.myPermissions.bind(made.backend);
    let answer: () => void = () => undefined;
    const answered = new Promise<void>((resolve) => {
      answer = resolve;
    });
    const ask = vi.spyOn(made.backend, 'myPermissions').mockImplementation(async (id) => {
      await answered;
      return permissions(id);
    });
    await openPalette(made);
    await typeIn('search-field', '>');
    expect(ask).toHaveBeenCalledOnce();
    await press(field(), 'Escape');
    await waitFor(() => {
      expect(screen.queryByTestId('search-dialog')).toBeNull();
    });
    answer();
    await settle();
    expect(ask).toHaveBeenCalledOnce();
  });

  it('is asked for the kinds the words find alone', async () => {
    const made = await paletteWorld();
    await placesIn(made, made.shared);
    await made.workspace.load(made.shared);
    const ask = vi.spyOn(made.backend, 'myPermissions');
    await openPalette(made);
    await typeIn('search-field', '>theme dark');
    await settle();
    expect(ask).not.toHaveBeenCalled();
    await typeIn('search-field', '>wiki page');
    await waitFor(() => {
      expect(command('create-page')).not.toHaveAttribute('aria-disabled');
    });
    expect(ask).toHaveBeenCalledOnce();
  });
});
