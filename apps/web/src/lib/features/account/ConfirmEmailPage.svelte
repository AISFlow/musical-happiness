<!--
  The page the link mailed to an account's new address (`/confirm-email#<token>`)
  or an organization's academic address (`/confirm-email?edu=1#<token>`) opens.
  Opening it changes nothing, so that a mail scanner or a preview that opens the
  link does not consume the token: the button does, whoever holds the link and
  whether or not this browser is signed in, and the page says what came of it.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { nameWindow } from '$lib/layout/window-title.svelte.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import { Button } from '$lib/ui/button/index.js';

  import { problemOf } from './problems.ts';

  interface Props {
    /** The token of the link; empty for a link without one. */
    token: string;
    /** Whether this page confirms an account email change or an EDU plan upgrade. */
    mode?: 'email' | 'edu';
    /** Confirms the email change or EDU verification by the token. */
    confirm: (token: string) => Promise<void>;
    homeHref: string;
  }

  let { token, mode = 'email', confirm, homeHref }: Props = $props();
  const isEdu = $derived(mode === 'edu');
  nameWindow(() => [isEdu ? m.confirm_edu_title() : m.confirm_email_title()]);

  /** The confirmation, once the button asked for it. */
  let confirming = $state.raw<Promise<void>>();

  /** Whether the link itself changes nothing, and not the request that failed. */
  function linkRefused(error: unknown): boolean {
    return isBackendError(error) && error.errors.some((entry) => entry.pointer === '/token');
  }

  function eduTerminalReason(error: unknown): string | undefined {
    if (!isEdu || !isBackendError(error)) return undefined;
    if (error.reason === 'edu_not_eligible') return m.confirm_edu_not_eligible();
    if (error.reason === 'edu_limit_reached') return m.confirm_edu_limit();
    return undefined;
  }
</script>

<main
  class="grid min-h-[calc(100dvh-var(--safe-top))] place-items-center p-4 pb-[calc(1rem+var(--safe-bottom))]"
>
  <div class="grid w-full max-w-sm gap-4" data-testid="confirm-email">
    <div class="text-center">
      <p class="text-2xl font-semibold tracking-tight" translate="no">{m.app_name()}</p>
      <h1 class="mt-2 text-lg font-medium">
        {isEdu ? m.confirm_edu_title() : m.confirm_email_title()}
      </h1>
    </div>
    {#snippet button()}
      <Button
        class="roomy:min-h-touch"
        data-testid="confirm-email-submit"
        onclick={() => (confirming = confirm(token))}
      >
        {isEdu ? m.confirm_edu_submit() : m.confirm_email_submit()}
      </Button>
    {/snippet}
    {#if !token}
      <p role="alert">{isEdu ? m.confirm_edu_invalid() : m.confirm_email_invalid()}</p>
    {:else if !confirming}
      <p>{isEdu ? m.confirm_edu_lead() : m.confirm_email_lead()}</p>
      {@render button()}
    {:else}
      {#await confirming}
        <p role="status">{isEdu ? m.confirm_edu_working() : m.confirm_email_working()}</p>
      {:then}
        <p role="status" data-testid="confirm-email-done">
          {isEdu ? m.confirm_edu_done() : m.confirm_email_done()}
        </p>
      {:catch error}
        {#if linkRefused(error)}
          <p role="alert">{isEdu ? m.confirm_edu_invalid() : m.confirm_email_invalid()}</p>
        {:else if eduTerminalReason(error)}
          <p role="alert">{eduTerminalReason(error)}</p>
        {:else}
          <!-- The request failed, not the link: it may be asked again. -->
          <p role="alert">{problemOf(error)}</p>
          {@render button()}
        {/if}
      {/await}
    {/if}
    <a href={homeHref} class="text-center text-sm underline underline-offset-4">
      {m.confirm_email_go()}
    </a>
  </div>
</main>
