/** Why a card is not sent: what the server would refuse of it, and nothing of what is not sent. */
import { expect, it } from 'vitest';

import { draftProblem, type CardDraft } from '$lib/features/fsrs/card-draft.ts';

const problem = (draft: Partial<CardDraft>) =>
  draftProblem({ cardKind: 'cloze', clozeIndex: 2, ...draft });

it('asks a front for the deletion of its card, however it is numbered, and only a front', () => {
  for (const front of ['{{C2::France}}', '{{c02::France}}'])
    expect(problem({ front })).toBeUndefined();
  expect(problem({ front: '{{c1::France}}' })).toContain('{{c2::…}}');
  expect(problem({ front: '  ' })).toContain('Enter the front');
  for (const draft of [{ back: '' }, { tags: ['geo'] }]) expect(problem(draft)).toBeUndefined();
  expect(problem({ cardKind: 'qa', back: ' ' })).toContain('require a back');
});

it('counts characters as the server does, and takes line breaks but no other control', () => {
  expect(problem({ back: '😀'.repeat(10_000) })).toBeUndefined();
  expect(problem({ back: 'x'.repeat(10_001) })).toContain('at most 10000 characters');
  expect(problem({ back: 'a\n\r\tb' })).toBeUndefined();
  expect(problem({ back: 'a\u0007b' })).toContain('control characters');
  const twenty = Array.from({ length: 20 }, (_, at) => String(at).padEnd(64, 'x'));
  expect(problem({ tags: twenty })).toBeUndefined();
  expect(problem({ tags: [...twenty, 'y'] })).toContain('at most 20 tags');
  expect(problem({ tags: ['x'.repeat(65)] })).toContain('64 characters each');
});
