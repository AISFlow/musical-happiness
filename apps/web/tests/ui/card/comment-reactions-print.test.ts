/**
 * The reactions to a comment, on paper (CommentReactions.svelte): the same whether the reader
 * may react or not, without the button that adds one (`data-print-hide`).
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, expect, it } from 'vitest';

import CommentReactions from '$lib/features/card/CommentReactions.svelte';
import type { ThreadReactions } from '$lib/state/comment-thread.svelte.ts';

afterEach(cleanup);

const reactionsFor = (canReact: boolean, userIds: readonly string[]) =>
  ({
    workspace: { locale: 'en', me: { id: 'u1' }, userName: () => 'Somebody' },
    canReact,
    reactionsOf: () => (userIds.length > 0 ? [{ emoji: '👍', userIds }] : []),
    toggleReaction: () => Promise.resolve(),
  }) as unknown as ThreadReactions;

const isPrinted = (element: Element) => element.closest('[data-print-hide]') === null;

it.each([
  ['who may react, without the button that adds one', true, ['👍']],
  ['who may not', false, []],
])('are printed for %s', (_, canReact, pressed) => {
  render(CommentReactions, { reactions: reactionsFor(canReact, ['u1', 'u2']), blockId: 'c1' });
  const all = screen.getByTestId('reactions');
  const thumbs = [...all.querySelectorAll('[data-reaction="👍"]')].filter(isPrinted);
  expect(thumbs.map((thumb) => thumb.textContent.trim())).toEqual(['👍 2']);
  const buttons = [...all.querySelectorAll('button')].filter(isPrinted);
  expect(buttons.map((button) => button.dataset.reaction)).toEqual(pressed);
  expect(all.querySelectorAll('[data-action="react"]')).toHaveLength(canReact ? 1 : 0);
});

it('leave nothing on paper where there is only the button that adds one', () => {
  render(CommentReactions, { reactions: reactionsFor(true, []), blockId: 'c1' });
  expect(isPrinted(screen.getByTestId('reactions'))).toBe(false);
});
