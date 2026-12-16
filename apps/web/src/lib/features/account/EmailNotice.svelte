<!--
  One notice for the reader's own space: mail that resets the password goes to
  the account's address, so a work or school address is better changed to a
  personal one in Settings. An account without an address (one made through
  single sign-on) is told to add one. It stands at the foot of the pane, takes
  no focus, offers a direct shortcut to email settings (`onOpenSettings`),
  closes for this visit (`onClose`), or dismisses for good (`onDismiss`).
-->
<script lang="ts">
  import MailIcon from '@lucide/svelte/icons/mail';
  import XIcon from '@lucide/svelte/icons/x';

  import IconButton from '$lib/components/icon-button/IconButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    /** Whether the account has an address. */
    hasAddress: boolean;
    /** Closes the notice permanently (`다시 보지 않기` / `Don't show again`). */
    onDismiss: () => void;
    /** Closes the notice for this visit only; falls back to `onDismiss` when omitted. */
    onClose?: (() => void) | undefined;
    /** Opens Account Settings directly to the email change section. */
    onOpenSettings?: (() => void) | undefined;
  }

  let { hasAddress, onDismiss, onClose, onOpenSettings }: Props = $props();
</script>

<section
  class="grid w-full max-w-md gap-2.5 rounded-lg border bg-popover p-3 text-popover-foreground shadow-lg"
  aria-label={m.email_change_title()}
  data-testid="email-notice"
>
  <div class="flex items-start gap-2.5">
    <MailIcon class="mt-0.5 size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
    <p class="min-w-0 flex-1 text-sm leading-relaxed">
      {hasAddress ? m.email_notice_text() : m.email_notice_none()}
    </p>
    <IconButton
      label={m.ui_close()}
      data-testid="email-notice-close"
      class="-mt-1 -mr-1 shrink-0"
      onclick={() => {
        (onClose ?? onDismiss)();
      }}
    >
      <XIcon aria-hidden="true" />
    </IconButton>
  </div>
  <div class="flex flex-wrap items-center justify-end gap-1.5">
    <Button
      type="button"
      variant="ghost"
      size="sm"
      class="roomy:min-h-touch"
      data-testid="email-notice-dismiss"
      onclick={onDismiss}
    >
      {m.password_notice_dismiss()}
    </Button>
    {#if onOpenSettings}
      <Button
        type="button"
        variant="outline"
        size="sm"
        class="roomy:min-h-touch"
        data-testid="email-notice-settings"
        onclick={onOpenSettings}
      >
        {m.email_notice_open_settings()}
      </Button>
    {/if}
  </div>
</section>
