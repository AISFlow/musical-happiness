/**
 * Signing in again after a session ended: what was the account's before is left only
 * when the server says another account signed in, never when the account cannot be
 * read.
 */
import { describe, expect, it, vi } from 'vitest';

import type { Account } from '$lib/state/backend.ts';
import { signedInHere, VIEW_READER } from '$lib/state/view-looks.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import type { Router } from '../../src/app/router.svelte.ts';
import { completePasswordSignIn, type SignInFlowContext } from '../../src/app/sign-in-flow.ts';

/** A page signed out of `before`'s session, whose next read of the account is `me`. */
function signedOut(me: () => Promise<{ id: string }>) {
  const leaveAccount = vi.fn();
  const restart = vi.fn();
  const ctx: SignInFlowContext = {
    account: { signIn: vi.fn(async () => undefined) } as unknown as Account,
    workspace: { me: { id: 'before' }, backend: { me } } as unknown as Workspace,
    router: { restart, route: { kind: 'board' } } as unknown as Router,
    registered: undefined,
    clearRegistered: vi.fn(),
    leaveAccount,
    followsLanguage: () => false,
  };
  return { ctx, leaveAccount, restart };
}

describe('signing in again after a session ended', () => {
  it('leaves nothing when the account signed in cannot be read, and says so', async () => {
    const unread = new Error('the account could not be read');
    const { ctx, leaveAccount, restart } = signedOut(() => Promise.reject(unread));
    const answer = await completePasswordSignIn(ctx, 'a@example.com', 'pw').then(
      () => 'signed in',
      (error: unknown) => error,
    );
    expect(leaveAccount).not.toHaveBeenCalled();
    expect(restart).not.toHaveBeenCalled();
    expect(answer).toBe(unread);
  });

  it('leaves what was the account before once another account is read', async () => {
    const { ctx, leaveAccount, restart } = signedOut(async () => ({ id: 'another' }));
    await completePasswordSignIn(ctx, 'b@example.com', 'pw');
    expect(leaveAccount).toHaveBeenCalledOnce();
    expect(restart).toHaveBeenCalledWith({});
  });
});

it('notes the reader who signs in where another tab has signed them out, once the server has let them in', async () => {
  const { ctx } = signedOut(() => Promise.reject(new Error('not asked for')));
  const load = vi.fn(async () => {
    signedInHere({ id: 'back' });
  });
  ctx.workspace = { me: undefined, load } as unknown as Workspace;
  const told = { key: VIEW_READER, oldValue: 'back', newValue: null, storageArea: localStorage };
  window.dispatchEvent(new StorageEvent('storage', told));
  const signIn = vi.fn(async () => undefined).mockRejectedValueOnce(new Error('no'));
  ctx.account = { signIn } as unknown as Account;
  await expect(completePasswordSignIn(ctx, 'a@example.com', 'pw')).rejects.toThrow('no');
  await load(); // an account read before, as by a page that loads slowly
  expect(localStorage.getItem(VIEW_READER)).toBeNull();
  await completePasswordSignIn(ctx, 'a@example.com', 'pw');
  expect(localStorage.getItem(VIEW_READER)).toBe('back');
});
