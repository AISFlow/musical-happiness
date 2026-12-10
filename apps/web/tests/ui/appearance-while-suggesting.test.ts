/**
 * A cover and an icon are no part of a body, and no suggestion could hold their change:
 * while a body is suggested in, its card's or page's icon is shown but offers no change,
 * nothing of it is written, and where the change was offered the reader is told to switch
 * to Edit for it. Back in Edit mode, it is changed again.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { createRawSnippet, tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import CardTitle from '$lib/features/card/CardTitle.svelte';
import { InlineReviewBridge } from '$lib/features/card/inline-review-bridge.svelte.ts';
import PageView from '$lib/features/wiki/PageView.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { PageStore } from '$lib/state/page.svelte.ts';
import { suggestingIn } from '$lib/state/suggesting.svelte.ts';
import { WikiStore } from '$lib/state/wiki.svelte.ts';

import { openFirstBoard, settle, setup } from '../state/support.ts';

afterEach(() => {
  cleanup();
  suggestingIn.clear();
});

const noBody = createRawSnippet<[PageStore]>(() => ({ render: () => '<div></div>' }));

describe('a body suggested in', () => {
  it('is said to be while its review suggests, and no longer once that is undone', () => {
    const bridge = new InlineReviewBridge();
    expect(bridge.showSuggesting('block-1')).toBeUndefined();
    expect(suggestingIn.has('block-1')).toBe(false);
    bridge.mode = 'suggest';
    expect(bridge.showSuggesting(undefined)).toBeUndefined();
    const undo = bridge.showSuggesting('block-1');
    expect(suggestingIn.has('block-1')).toBe(true);
    undo?.();
    expect(suggestingIn.has('block-1')).toBe(false);
  });

  it('leaves the card icon as it is, and offers no new one', async () => {
    const { board } = await openFirstBoard();
    const [withIcon, without] = board.cards;
    if (!withIcon || !without) throw new Error('two cards');
    await board.setCardIcon(withIcon.id, '🧪');
    await settle();
    const iconOf = () => board.cards.find((card) => card.id === withIcon.id);
    const setIcon = vi.spyOn(board, 'setCardIcon');
    suggestingIn.add(withIcon.id);
    suggestingIn.add(without.id);

    render(CardTitle, { props: { board, card: iconOf() ?? withIcon } });
    const shown = screen.getByTestId('card-icon');
    expect(shown.tagName).toBe('SPAN');
    await fireEvent.click(shown);
    cleanup();
    render(CardTitle, { props: { board, card: without } });
    expect(screen.queryByTestId('card-add-icon')).toBeNull();
    expect(screen.getByTestId('appearance-suggesting-note')).toHaveTextContent(
      m.appearance_suggesting_note(),
    );
    expect(setIcon).not.toHaveBeenCalled();

    suggestingIn.delete(without.id);
    await tick();
    expect(screen.queryByTestId('appearance-suggesting-note')).toBeNull();
    await fireEvent.click(screen.getByTestId('card-add-icon'));
    expect(setIcon).toHaveBeenCalledTimes(1);
  });

  it('leaves the page icon as it is, and offers no new one', async () => {
    const { workspace, backend, world } = setup();
    await workspace.load();
    const wiki = await backend.wiki.createWiki(world.workspace.id, {
      title: 'Handbook',
      visibility: 'open',
    });
    await workspace.load();
    const store = new WikiStore(workspace, wiki.id);
    await store.load();
    const stop = workspace.activateContainer(store);
    try {
      const made = await backend.wiki.createPage(wiki.id, { title: 'Architecture' });
      await settle();
      const opened = store.showPage(made.id);
      await waitFor(() => {
        expect(store.page(made.id)).toBeDefined();
      });
      const page = store.page(made.id);
      if (!opened || !page) throw new Error('the page');
      const patched = vi.spyOn(backend.wiki, 'patchPage');
      suggestingIn.add(page.id);

      render(PageView, { props: { wiki: store, store: opened, page, body: noBody } });
      expect(screen.queryByTestId('page-add-icon')).toBeNull();
      expect(screen.getByTestId('appearance-suggesting-note')).toBeTruthy();
      expect(patched).not.toHaveBeenCalled();
      suggestingIn.delete(page.id);
      await tick();
      expect(screen.getByTestId('page-add-icon')).toBeTruthy();
    } finally {
      stop();
      store.close();
    }
  });
});
