<!--
  SaaS operator compliance console host (`/admin`): loaded inside its own
  `LazyChunk` so non-administrators never download operator UI or API code.
-->
<script lang="ts">
  import { onMount } from 'svelte';

  import OperatorAdminPage from '$lib/features/operator-admin/OperatorAdminPage.svelte';
  import OperatorLoadingSkeleton from '$lib/features/operator-admin/OperatorLoadingSkeleton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { passkeysSupported } from '$lib/logic/webauthn.ts';
  import { confirmPassword } from '$lib/state/account.ts';
  import { isSignedOut, type OperatorAdminApi } from '$lib/state/backend.ts';
  import type { Security } from '$lib/state/security.ts';
  import type { Workspace } from '$lib/state/workspace.svelte.ts';
  import { OperatorAdminStore } from '$lib/state/operator-admin.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  import NotFound from './NotFound.svelte';
  import type { Router } from './router.svelte.ts';

  interface Props {
    workspace: Workspace;
    loadApi: () => Promise<OperatorAdminApi>;
    /** Passkeys and the step-up (`Account.security`): a passkey steps up as the password does. */
    security?: (() => Promise<Security>) | undefined;
    router: Router;
    onPoliciesUpdated: () => void;
  }

  let { workspace, loadApi, security, router, onPoliciesUpdated }: Props = $props();

  /** The account has a passkey, and this browser uses them: it is offered beside the password. */
  let passkeyOffered = $state(false);

  let store = $state.raw<OperatorAdminStore | undefined>(undefined);
  let loadFailed = $state(false);
  let alive = true;

  async function mountStore(): Promise<void> {
    loadFailed = false;
    try {
      const api = await loadApi();
      if (!alive) return;
      const made = new OperatorAdminStore(api, {
        report: (action, error) => {
          workspace.report(action, error);
        },
        onPoliciesUpdated,
        onSecretModulesSwitched: () => {
          void workspace.reloadWorkspaces();
        },
      });
      store = made;
      await made.load();
    } catch {
      if (alive) loadFailed = true;
    }
  }

  onMount(() => {
    void mountStore();
    if (security && passkeysSupported()) {
      security()
        .then((calls) => calls.stepUpState())
        .then(
          (state) => {
            if (alive) passkeyOffered = state.passkey;
          },
          () => undefined,
        );
    }
    return () => {
      alive = false;
    };
  });

  async function confirmStepUp(password: string): Promise<void> {
    await steppedUp(() => confirmPassword(workspace, password));
  }

  async function stepUpWithPasskey(): Promise<void> {
    if (!security) return;
    const calls = await security();
    await steppedUp(() => calls.stepUpWithPasskey());
  }

  /** Steps up with `step`, and reads again what the console was refused. */
  async function steppedUp(step: () => Promise<void>): Promise<void> {
    try {
      await step();
    } catch (error) {
      if (isSignedOut(error)) {
        workspace.report('load', error);
        return;
      }
      throw error;
    }
    await store?.afterStepUpConfirmed();
  }
</script>

{#if store?.status === 'forbidden'}
  <main class="grid min-h-[calc(100dvh-var(--safe-top))] pb-(--safe-bottom)">
    <NotFound {router} />
  </main>
{:else if store}
  <OperatorAdminPage
    {store}
    username={workspace.me?.username ?? ''}
    hasPassword={workspace.me?.hasPassword}
    locale={workspace.locale}
    timeZone={workspace.regional.timeZone}
    homeHref={router.href({})}
    onGoHome={() => {
      router.go({});
    }}
    onConfirmPassword={confirmStepUp}
    onPasskey={passkeyOffered ? stepUpWithPasskey : undefined}
  />
{:else if loadFailed}
  <main
    class="grid min-h-[calc(100dvh-var(--safe-top))] place-items-center p-4 pb-[calc(1rem+var(--safe-bottom))]"
  >
    <div class="text-center">
      <p class="text-muted-foreground" role="alert">{m.operator_load_failed()}</p>
      <Button class="mt-4 roomy:min-h-touch" onclick={() => void mountStore()}>
        {m.operator_retry()}
      </Button>
    </div>
  </main>
{:else}
  <OperatorLoadingSkeleton fullPage />
{/if}
