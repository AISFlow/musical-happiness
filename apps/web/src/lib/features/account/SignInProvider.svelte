<!--
  Above the sign-in form: the button that starts a sign-in through the
  organization's provider, once the server has said it has one. Where what the
  server says of itself could not be read, that is said, with "Try again": the
  people of an organization that signs in through its provider alone would find
  no way in otherwise, and none is offered that the server has not said it takes.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { LoginOptions } from '$lib/state/account-types.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    /** What the server says of itself, once read; undefined where it could not be. */
    options: Promise<LoginOptions | undefined>;
    /** The form is busy signing in. */
    disabled: boolean;
    /** Starts a sign-in through the organization's provider; absent, none is offered. */
    onStart: ((orgId: string) => void) | undefined;
    /** Reads what the server says of itself again. */
    onRetry: () => void;
  }

  let { options, disabled, onStart, onRetry }: Props = $props();
</script>

{#await options then read}
  {#if read === undefined}
    <p class="text-center text-sm text-destructive" role="alert" data-testid="sign-in-unread">
      {m.account_options_unread()}
    </p>
    <Button type="button" variant="outline" class="roomy:min-h-touch" {disabled} onclick={onRetry}>
      {m.app_retry()}
    </Button>
  {:else if onStart && read.organization?.oidc}
    {@const found = read.organization}
    <Button
      type="button"
      onclick={() => {
        onStart(found.id);
      }}
      {disabled}
      variant="outline"
      class="roomy:min-h-touch"
      data-testid="oidc-continue"
    >
      {found.name
        ? m.account_oidc_continue({ name: found.name })
        : m.account_oidc_continue_unnamed()}
    </Button>
    <p class="text-center text-sm text-muted-foreground">{m.account_oidc_or()}</p>
  {/if}
{/await}
