/**
 * Post-authentication workspace load flow for `SignInPage` in `App.svelte`,
 * extracted so `App.svelte` stays concise and under 500 lines. Welcome boards
 * are created idempotently on the server (`workspaces.welcomed_at`).
 */
import { BackendError, type Account, type AccountSettings } from '$lib/state/backend.ts';
import { signingInHere } from '$lib/state/view-looks.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { restorableWorkspace } from './address.svelte.ts';
import { workspaceIdOf, type Router } from './router.svelte.ts';

export interface SignInFlowContext {
  account: Account | undefined;
  workspace: Workspace | undefined;
  router: Router;
  /** The address of the account just made on this page. */
  registered: { email: string } | undefined;
  clearRegistered(): void;
  leaveAccount(): void;
  followsLanguage(settings: AccountSettings): boolean;
}

export async function completePasswordSignIn(
  ctx: SignInFlowContext,
  email: string,
  password: string,
): Promise<void> {
  await ctx.account?.signIn(email, password);
  await afterSignIn(ctx, email);
}

/** Signs in with a passkey of this device: what follows is as after a password's. */
export async function completePasskeySignIn(ctx: SignInFlowContext): Promise<void> {
  await ctx.account?.signInWithPasskey();
  await afterSignIn(ctx, undefined);
}

/**
 * The page after the session began: the workspace of the address loaded, or the
 * page again for another account. `email` is the address signed in with, which
 * tells an account just made here (no passkey's sign-in is one).
 *
 * After a session that ended, the account signed in is read before anything of the
 * one before is left: only another account read leaves it (its drafts with it). An
 * account that cannot be read is no other one: the read's error is thrown for the
 * sign-in page to say, and nothing is left.
 */
async function afterSignIn(ctx: SignInFlowContext, email: string | undefined): Promise<void> {
  const { workspace, router } = ctx;
  const before = workspace?.me;
  if (workspace && before) {
    const now = await workspace.backend.me();
    if (now.id === before.id) location.reload();
    else {
      ctx.leaveAccount();
      router.restart({});
    }
    return;
  }
  if (router.route.kind === 'unknown') router.go({}, { replace: true });
  const isNew =
    email !== undefined &&
    email.trim().toLowerCase() === ctx.registered?.email.trim().toLowerCase();
  signingInHere();
  await workspace?.load(
    workspaceIdOf(router.route),
    isNew ? undefined : (settings) => ctx.followsLanguage(settings),
    () => restorableWorkspace(router, workspace),
  );
  if (workspace?.status === 'signedOut') {
    throw new BackendError(401, {
      reason: 'session_not_kept',
      detail: 'the session was not kept',
    });
  }
  if (ctx.registered && workspace?.status === 'ready') {
    ctx.clearRegistered();
  }
  if (workspace?.status === 'ready') ctx.followsLanguage(workspace.settings);
}
