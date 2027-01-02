<!--
  The page of an invitation (`/invite/<token>`), fetched as one is opened: for a reader
  signed in, or one who signs in or makes an account there.
-->
<script lang="ts" module>
  import { LazyChunk } from '$lib/chunk-reload.svelte.ts';

  const invitePageChunk = new LazyChunk(() => import('$lib/features/account/InvitePage.svelte'));
</script>

<script lang="ts">
  import { viewing } from '$lib/components/file-viewer/viewing.svelte.ts';
  import { userDisplayName } from '$lib/logic/users.ts';
  import type { AcceptedInvitation, Account, NewAccount } from '$lib/state/backend.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';

  import { acceptedRoute } from './accepted-route.ts';
  import { resendLink } from './backend.ts';
  import { forgetUnscoped } from './last-workspace.ts';
  import LazyView from './LazyView.svelte';
  import { currentLocale } from './locale.ts';
  import type { Router } from './router.svelte.ts';
  import type { signInWays } from './sign-in-organizations.ts';

  interface Props {
    workspace: Workspace;
    account: Account;
    router: Router;
    token: string;
    ways: ReturnType<typeof signInWays>;
    onSso: (orgId: string) => Promise<void>;
  }

  let { workspace, account, router, token, ways, onSso }: Props = $props();

  const signedInAs = $derived(workspace.status === 'ready' ? workspace.me : undefined);
</script>

<LazyView chunk={invitePageChunk} fullPage>
  {#snippet children(InvitePage)}
    <InvitePage
      {token}
      signedInAs={signedInAs && userDisplayName(signedInAs)}
      preview={(asked: string) => account.previewInvitation(asked)}
      accept={(asked: string, made?: NewAccount) =>
        account.acceptInvitation(asked, made, currentLocale())}
      onResend={resendLink}
      onSignIn={async (login: string, password: string) => {
        await account.signIn(login, password);
        forgetUnscoped();
        viewing.forget();
      }}
      {onSso}
      onJoined={(accepted: AcceptedInvitation) => {
        viewing.forget();
        router.restart(acceptedRoute(accepted), { replace: true });
      }}
      onSessionEnded={() => {
        location.reload();
      }}
      homeHref={router.href({})}
      legalOf={ways.legalOf}
      optionsOf={ways.optionsOf}
      forgotHref={`${router.href({}).replace(/\/$/, '')}/forgot-password`}
    />
  {/snippet}
</LazyView>
