<!--
  "Sign in with a passkey" under the sign-in form: the browser asks which passkey
  of this device to use, and the page goes on as after a password's sign-in. It
  names no account: a passkey the server does not take is refused alike for every
  account, and nobody else's. Shown only where the server takes passkeys
  (`LoginOptions.passkeys`) and this browser makes them; elsewhere the form is the
  only way, as before. Its words are the sign-in page's own (`problems.ts`): the
  page reaches none of the signed-in app's.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { passkeysSupported, refusalOf } from '$lib/logic/webauthn.ts';
  import type { LoginOptions } from '$lib/state/account-types.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { problemOf } from './problems.ts';

  interface Props {
    /** What the server says of itself, once read. */
    options: Promise<LoginOptions | undefined> | undefined;
    /** The form is busy signing in. */
    disabled: boolean;
    onSignIn: () => Promise<void>;
  }

  let { options, disabled, onSignIn }: Props = $props();

  const supported = passkeysSupported();
  let working = $state(false);
  let problem = $state('');

  /** What a refusal says: the browser's prompt closed, a passkey the server did not take, or as a sign-in's. */
  function said(error: unknown): string {
    if (refusalOf(error) !== undefined) return m.account_passkey_declined();
    if (isBackendError(error) && error.reason === 'passkey_refused') {
      return m.account_passkey_refused();
    }
    return problemOf(error);
  }

  async function signIn(): Promise<void> {
    if (working) return;
    working = true;
    problem = '';
    try {
      await onSignIn();
    } catch (error) {
      problem = said(error);
    } finally {
      working = false;
    }
  }
</script>

{#if supported}
  {#await options then read}
    {#if read?.passkeys}
      <Button
        type="button"
        variant="outline"
        class="roomy:min-h-touch"
        disabled={disabled || working}
        onclick={() => void signIn()}
        data-testid="passkey-sign-in"
      >
        {working ? m.account_working() : m.account_passkey_sign_in()}
      </Button>
      <p class="text-sm text-destructive empty:hidden" role="alert" data-testid="passkey-problem">
        {problem}
      </p>
    {/if}
  {/await}
{/if}
