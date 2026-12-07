import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';

import FsrsReviewSession from '$lib/features/fsrs/FsrsReviewSession.svelte';
import { FsrsStore } from '$lib/state/fsrs.svelte.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';

describe('FsrsReviewSession keyboard ergonomics, interval previews, and source jump', () => {
  it('supports Space reveal, 1-4 rating shortcuts, input-focus guard, and clean unavailable source notice', async () => {
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const workspace = new Workspace({ backend, locale: () => 'en-US' });
    const wsList = await backend.workspaces();
    const wsId = wsList[0]?.id ?? '';
    const store = new FsrsStore(workspace);

    const wiki = await backend.wiki.createWiki(wsId, {
      title: 'Calculus Wiki',
      visibility: 'private',
    });
    const page = await backend.wiki.createPage(wiki.id, { title: 'Euler Formula' });

    const created = await store.create(wsId, {
      cardKind: 'cloze',
      front: 'Identity: {{c1::$e^{i\\pi}+1=0$::formula}}',
      back: 'Derived from $e^{ix} = \\cos x + i\\sin x$',
      source: {
        kind: 'wiki',
        containerId: wiki.id,
        targetId: page.id,
        sectionAnchor: 'Proof',
        quote: 'Set $x = \\pi$',
      },
    });
    expect(created).toBeDefined();
    await store.load(wsId, { dueOnly: true });

    const jumped = vi.fn();
    const closed = vi.fn();
    render(FsrsReviewSession, {
      props: {
        store,
        workspaceId: wsId,
        locale: 'en-US',
        initialQueue: store.cards,
        onJumpSource: jumped,
        onClose: closed,
      },
    });

    // Blank is masked before reveal; pressing 3 before reveal does nothing.
    expect(screen.getByTestId('fsrs-cloze-blank')).toHaveTextContent('[formula]');
    await fireEvent.keyDown(window, { key: '3' });
    expect(screen.getByTestId('fsrs-reveal-button')).toBeVisible();

    // Typing Space inside an input element must NOT reveal the card.
    const strayInput = document.createElement('input');
    document.body.append(strayInput);
    strayInput.focus();
    await fireEvent.keyDown(strayInput, { key: ' ', code: 'Space' });
    expect(screen.getByTestId('fsrs-reveal-button')).toBeVisible();
    strayInput.remove();

    // 1-click source jump works while target exists.
    await fireEvent.click(screen.getByTestId('fsrs-source-jump-chip'));
    await waitFor(() => {
      expect(jumped).toHaveBeenCalledTimes(1);
    });
    expect(jumped.mock.calls[0]?.[0]).toMatchObject({
      available: true,
      sourceKind: 'wiki',
      containerId: wiki.id,
      targetId: page.id,
      sectionAnchor: 'Proof',
    });

    // Deleting the linked wiki page causes clean unavailable notice without leaking content.
    await backend.wiki.deletePage(wiki.id, page.id);
    await fireEvent.click(screen.getByTestId('fsrs-source-jump-chip'));
    expect(await screen.findByTestId('fsrs-source-unavailable')).toBeVisible();

    // Pressing Space reveals answer & all 4 backend-computed interval preview buttons.
    await fireEvent.keyDown(window, { key: ' ', code: 'Space' });
    expect(await screen.findByTestId('fsrs-cloze-revealed')).toBeVisible();
    expect(screen.getByTestId('fsrs-interval-again')).toHaveTextContent('10m');
    expect(screen.getByTestId('fsrs-interval-hard')).toHaveTextContent('12h');
    expect(screen.getByTestId('fsrs-interval-good')).toHaveTextContent('2d');
    expect(screen.getByTestId('fsrs-interval-easy')).toHaveTextContent('6d');

    // Pressing '3' submits Good rating and completes the 1-card session.
    await fireEvent.keyDown(window, { key: '3' });
    expect(await screen.findByTestId('fsrs-review-complete')).toBeVisible();
  });
});
