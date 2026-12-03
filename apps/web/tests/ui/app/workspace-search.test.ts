/**
 * The search of the workspace before the server has said whether it searches
 * bodies: it opens and goes by titles, and once the server says it does, what
 * was typed meanwhile is asked for.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

import WorkspaceSearch from '../../../src/app/WorkspaceSearch.svelte';
import { Router } from '../../../src/app/router.svelte.ts';

import { loadTemplates, openFirstBoard, setup } from '../../state/support.ts';

beforeAll(() => {
  // jsdom lays nothing out: the chosen row is scrolled to in a browser alone.
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(() => {
  cleanup();
});

describe('the search of the workspace while the server has not said', () => {
  it('goes by titles, then asks for what was typed once bodies are searched', async () => {
    const { workspace } = await openFirstBoard(setup(await loadTemplates()));
    let answer: (on: boolean) => void = () => undefined;
    vi.spyOn(workspace.backend.search, 'enabled').mockReturnValue(
      new Promise<boolean>((resolve) => {
        answer = resolve;
      }),
    );
    const find = vi.spyOn(workspace.backend.search, 'find').mockResolvedValue([
      {
        kind: 'card',
        id: '01930000-0000-7000-8000-000000000901',
        containerId: '01930000-0000-7000-8000-000000000902',
        containerKind: 'board',
        containerTitle: 'Somewhere',
        title: 'Narwhal plan',
        snippet: [{ text: 'a narwhal of a body', matched: false }],
      },
    ]);

    render(WorkspaceSearch, { workspace, router: new Router('') });
    await fireEvent.click(await screen.findByTestId('open-search'));
    const field = await screen.findByTestId('search-field', {}, { timeout: 5000 });
    expect(screen.queryByTestId('search-kinds')).toBeNull();
    await fireEvent.input(field, { target: { value: 'narwhal' } });
    await waitFor(() => {
      expect(screen.getByTestId('search-said')).toHaveTextContent('Nothing found.');
    });
    expect(find).not.toHaveBeenCalled();

    answer(true);
    expect(await screen.findByText(/a narwhal of a body/)).toBeInTheDocument();
    expect(find).toHaveBeenCalledOnce();
    expect(screen.getByTestId('search-kinds')).toBeInTheDocument();
  });
});
