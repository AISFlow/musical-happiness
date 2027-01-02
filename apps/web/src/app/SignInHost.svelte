<!--
  The sign-in page, fetched once nobody is signed in: signing in, by a password or a
  passkey, and making an account. What follows a sign-in is `sign-in-flow.ts`.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const signInPageChunk = new LazyChunk(() => import('$lib/features/account/SignInPage.svelte'));
</script>

<script lang="ts">
  import type { Account, JoinWaitlistRequest, Registration } from '$lib/state/backend.ts';

  import { resendLink } from './backend.ts';
  import LazyView from './LazyView.svelte';
  import { currentLocale } from './locale.ts';
  import type { Router } from './router.svelte.ts';
  import {
    completePasskeySignIn,
    completePasswordSignIn,
    type SignInFlowContext,
  } from './sign-in-flow.ts';
  import type { signInWays } from './sign-in-organizations.ts';

  interface Props {
    account: Account;
    router: Router;
    ways: ReturnType<typeof signInWays>;
    /** The days left to an account that its reader has just asked to be deleted. */
    leavingDays: number | undefined;
    /** What the flow reads of the app, as it is when the reader signs in. */
    flow: () => SignInFlowContext;
    /** An account was made here, for `email`, and is there to be signed in to at once. */
    onRegistered: (email: string) => void;
  }

  let { account, router, ways, leavingDays, flow, onRegistered }: Props = $props();
</script>

<LazyView chunk={signInPageChunk} fullPage>
  {#snippet children(SignInPage)}
    <SignInPage
      {leavingDays}
      onSignIn={(email: string, password: string) =>
        completePasswordSignIn(flow(), email, password)}
      onPasskeySignIn={() => completePasskeySignIn(flow())}
      onRegister={async (registration: Registration) => {
        const made = await account.register(registration, currentLocale());
        if (made === 'made') onRegistered(registration.email);
        return made;
      }}
      onResend={resendLink}
      onJoinWaitlist={account.joinWaitlist
        ? (request: JoinWaitlistRequest) =>
            account.joinWaitlist?.(request) ?? Promise.reject(new Error('Waitlist unavailable'))
        : undefined}
      forgotHref={`${router.href({}).replace(/\/$/, '')}/forgot-password`}
      {...ways}
    />
  {/snippet}
</LazyView>
