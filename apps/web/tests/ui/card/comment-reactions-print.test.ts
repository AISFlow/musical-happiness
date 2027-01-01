/**
 * The reactions to a comment, on paper (CommentReactions.svelte): who may react has buttons,
 * which are not printed (`data-print-hide`); who may not reads them, on paper as well.
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { afterEach, expect, it } from 'vitest';

import CommentReactions from '$lib/features/card/CommentReactions.svelte';
import type { ThreadReactions } from '$lib/state/comment-thread.svelte.ts';

afterEach(cleanup);

const reactionsFor = (canReact: boolean) =>
  ({
    workspace: { locale: 'en', me: { id: 'u1' }, userName: () => 'Somebody' },
    canReact,
    reactionsOf: () => [{ emoji: '👍', userIds: ['u1', 'u2'] }],
    toggleReaction: () => Promise.resolve(),
  }) as unknown as ThreadReactions;

it.each([
  ['buttons, kept off paper', true, 2],
  ['something to read, and printed', false, 0],
])('are %s', (_, canReact, buttons) => {
  render(CommentReactions, { reactions: reactionsFor(canReact), blockId: 'c1' });
  const all = screen.getByTestId('reactions');
  expect(all.querySelectorAll('button')).toHaveLength(buttons);
  const thumbs = all.querySelector('[data-reaction="👍"]');
  expect(thumbs).toHaveTextContent('👍 2');
  expect(thumbs?.closest('[data-print-hide]')).toBe(canReact ? all : null);
});
