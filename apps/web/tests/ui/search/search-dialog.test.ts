/**
 * The dialog of the search as one list: the places to go to at once, then
 * what was found, the arrows going through both and around, Enter going to
 * the row chosen, and what is said when neither has anything.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

import type { SearchPlace } from '$lib/features/search/search-rows.ts';
import { SearchSession } from '$lib/features/search/search-session.svelte.ts';
import SearchDialog from '$lib/features/search/SearchDialog.svelte';
import type { SearchHit } from '$lib/state/content-search.ts';

beforeAll(() => {
  // jsdom lays nothing out: the chosen row is scrolled to in a browser alone.
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(() => {
  cleanup();
});

const hit = (id: string): SearchHit => ({
  id,
  kind: 'card',
  containerId: 'b',
  containerKind: 'board',
  title: `Card ${id}`,
  snippet: [],
});

const place = (id: string, section: SearchPlace['section'], go = vi.fn()): SearchPlace => ({
  id,
  section,
  title: `Board ${id}`,
  mark: { kind: 'container', icon: '', containerKind: 'board' },
  href: `#${id}`,
  go,
});

async function shown(places: SearchPlace[], hits: SearchHit[], searches = true) {
  const onGo = vi.fn();
  const session = new SearchSession({
    find: () => Promise.resolve(hits),
    searches: () => searches,
  });
  render(SearchDialog, {
    props: {
      open: true,
      session,
      containerOf: () => 'Board',
      hrefOf: (one: SearchHit) => `#hit-${one.id}`,
      onGo,
      returnTo: () => undefined,
      locale: 'en',
      places,
    },
  });
  const field = await screen.findByTestId('search-field');
  return { field, onGo, session };
}

const chosen = (): Element | null => document.querySelector('[aria-selected="true"]');

describe('the one list of the search', () => {
  it('goes by the arrows from the places into the hits and around, and Enter goes to the row chosen', async () => {
    const goPlan = vi.fn();
    const { field, onGo } = await shown(
      [place('plan', 'jumps', goPlan), place('far', 'more')],
      [hit('1'), hit('2')],
    );
    await fireEvent.input(field, { target: { value: 'plan' } });
    await waitFor(() => {
      expect(document.querySelectorAll('[data-search-hit]')).toHaveLength(2);
    });
    const rows = screen.getAllByRole('option');
    expect(rows.map((row) => row.textContent.trim().split('\n')[0])).toEqual([
      'Board plan',
      'Board far',
      expect.stringContaining('Card 1'),
      expect.stringContaining('Card 2'),
    ]);
    expect(chosen()).toBe(rows[0]);
    expect(field).toHaveAttribute('aria-activedescendant', rows[0]?.id);
    expect(screen.getByRole('group', { name: 'Jump to' })).toBeInTheDocument();
    expect(screen.getByRole('group', { name: 'More boards' })).toBeInTheDocument();
    expect(screen.getByRole('group', { name: 'Content & cards' })).toBeInTheDocument();

    await fireEvent.keyDown(field, { key: 'ArrowDown' });
    await fireEvent.keyDown(field, { key: 'ArrowDown' });
    expect(chosen()).toBe(rows[2]);
    expect(field).toHaveAttribute('aria-activedescendant', rows[2]?.id);
    await fireEvent.keyDown(field, { key: 'ArrowDown' });
    await fireEvent.keyDown(field, { key: 'ArrowDown' });
    expect(chosen()).toBe(rows[0]);
    await fireEvent.keyDown(field, { key: 'ArrowUp' });
    expect(chosen()).toBe(rows[3]);
    await fireEvent.keyDown(field, { key: 'Enter' });
    expect(onGo).toHaveBeenCalledWith(hit('2'));
    expect(goPlan).not.toHaveBeenCalled();
  });

  it('goes to a place by Enter at once, without waiting for the hits', async () => {
    const goPlan = vi.fn();
    const { field, onGo } = await shown([place('plan', 'jumps', goPlan)], [hit('1')]);
    await fireEvent.input(field, { target: { value: 'plan' } });
    await fireEvent.keyDown(field, { key: 'Enter' });
    expect(goPlan).toHaveBeenCalledOnce();
    expect(onGo).not.toHaveBeenCalled();
  });

  it('says it found nothing only when neither places nor hits are there', async () => {
    const { field } = await shown([], []);
    await fireEvent.input(field, { target: { value: 'nothing' } });
    await waitFor(() => {
      expect(screen.getAllByText('Nothing found.').length).toBeGreaterThan(0);
    });
    cleanup();
    const again = await shown([place('plan', 'jumps')], []);
    await fireEvent.input(again.field, { target: { value: 'plan' } });
    await waitFor(() => {
      expect(screen.getByTestId('search-said')).toHaveTextContent('Found: 1');
    });
    expect(screen.queryAllByText('Nothing found.')).toEqual([]);
  });

  it('where bodies are not searched, has no kinds and says it goes by titles', async () => {
    await shown([place('plan', 'jumps')], [hit('1')], false);
    expect(screen.queryByTestId('search-kinds')).toBeNull();
    expect(screen.getByTestId('search-hint')).toHaveTextContent(
      'Type a title to go to a board, wiki, course, trip or diary.',
    );
    expect(screen.getByTestId('search-field')).toHaveAttribute(
      'placeholder',
      'Go to a board, wiki, course or trip…',
    );
  });
});
