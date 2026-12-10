/**
 * The popover of a suggestion is a dialog: opened from the rail, the focus goes into it and
 * back where it was; opened by a press in the text, the caret stays where it is, so what is
 * typed goes on into the text. Escape closes it without reaching what is behind.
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

/** A field that has the focus, as the text or the rail's button has when the popover opens. */
function focusedField(): HTMLElement {
  const field = document.createElement('button');
  document.body.append(field);
  field.focus();
  return field;
}

function opened(takesFocus: boolean, onClose = vi.fn()) {
  return render(SuggestionPopover, {
    props: {
      suggestion: SUGGESTION,
      anchorRect: undefined,
      takesFocus,
      canEdit: true,
      resolveUser: () => 'Alice',
      onAccept: () => undefined,
      onReject: () => undefined,
      onClose,
    },
  });
}

describe('the popover of a suggestion', () => {
  it('opened from the rail, takes the focus in, closes on Escape alone, and gives it back', async () => {
    const before = focusedField();
    const outside = vi.fn();
    document.body.addEventListener('keydown', outside);
    const onClose = vi.fn();
    const { unmount } = opened(true, onClose);
    await tick();
    await tick();
    expect(document.activeElement).toBe(screen.getByTestId('suggestion-accept-btn'));

    await fireEvent.keyDown(screen.getByTestId('suggestion-accept-btn'), { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(outside).not.toHaveBeenCalled();

    unmount();
    expect(document.activeElement).toBe(before);
  });

  it('opened by a press in the text, leaves the focus there, and Escape still closes it first', async () => {
    const text = focusedField();
    const outside = vi.fn();
    document.body.addEventListener('keydown', outside);
    const onClose = vi.fn();
    opened(false, onClose);
    await tick();
    await tick();
    expect(document.activeElement).toBe(text);

    await fireEvent.keyDown(text, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(outside).not.toHaveBeenCalled();
  });
});
