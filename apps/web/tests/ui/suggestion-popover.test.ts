/**
 * The popover of a suggestion is a dialog: the focus goes into it when it opens, Escape
 * closes it without reaching what is behind, and the focus goes back where it was.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import SuggestionPopover from '$lib/features/card/inline-review/SuggestionPopover.svelte';

const SUGGESTION = {
  id: '01930000-0000-7000-8000-00000000d001',
  kind: 'replace' as const,
  authorId: '01930000-0000-7000-8000-00000000c001',
  createdAt: '2026-12-09T00:00:00.000Z',
  insertedText: 'Monday',
  deletedText: 'Friday',
  from: 1,
  to: 13,
};

afterEach(() => {
  cleanup();
  document.body.replaceChildren();
});

describe('the popover of a suggestion', () => {
  it('takes the focus in, closes on Escape alone, and gives the focus back', async () => {
    const before = document.createElement('button');
    document.body.append(before);
    before.focus();
    const outside = vi.fn();
    document.body.addEventListener('keydown', outside);
    const onClose = vi.fn();
    const { unmount } = render(SuggestionPopover, {
      props: {
        suggestion: SUGGESTION,
        anchorRect: undefined,
        canEdit: true,
        resolveUser: () => 'Alice',
        onAccept: () => undefined,
        onReject: () => undefined,
        onClose,
      },
    });
    await tick();
    await tick();
    expect(document.activeElement).toBe(screen.getByTestId('suggestion-accept-btn'));

    await fireEvent.keyDown(screen.getByTestId('suggestion-accept-btn'), { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(outside).not.toHaveBeenCalled();

    unmount();
    expect(document.activeElement).toBe(before);
  });
});
