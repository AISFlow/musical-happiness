<!--
  The signing secret of a webhook endpoint, the once it is made: to be copied
  to the receiver now, as nothing shows it again. It stays until the
  administrator says it is stored. A copy the browser refused is told under it.
  It takes the focus as it is shown, on its field, which reads out its name and
  that it is shown this once.
-->
<script lang="ts">
  import CopyButton from '$lib/components/copy-button/CopyButton.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  interface Props {
    /** The endpoint's address, to say whose secret it is. */
    url: string;
    secret: string;
    ondone: () => void;
    /** Its field, for whoever puts the focus back on it. */
    field?: HTMLInputElement | null;
  }

  let { url, secret, ondone, field = $bindable(null) }: Props = $props();

  const uid = $props.id();
  /** The last copy was refused by the browser: said until the next goes through. */
  let failed = $state(false);
</script>

<div
  class="flex flex-col gap-2 rounded-md border border-primary/40 px-3 py-2"
  data-testid="org-webhook-secret"
>
  <label for="{uid}-secret" class="text-sm font-medium">{m.org_webhooks_secret_title()}</label>
  <p class="truncate text-xs text-muted-foreground" translate="no">{url}</p>
  <Input
    id="{uid}-secret"
    bind:ref={field}
    readonly
    value={secret}
    spellcheck={false}
    aria-describedby="{uid}-once"
    class="font-mono text-base md:text-sm"
    data-testid="org-webhook-secret-value"
    {@attach (node: HTMLElement) => {
      node.focus();
    }}
  />
  <p id="{uid}-once" class="text-xs text-muted-foreground">{m.org_webhooks_secret_once()}</p>
  <div class="flex flex-wrap gap-2">
    <CopyButton
      size="sm"
      text={secret}
      label={m.org_webhooks_copy()}
      testId="org-webhook-secret-copy"
      onCopied={() => {
        failed = false;
      }}
      onFailed={() => {
        failed = true;
      }}
    />
    <Button size="sm" variant="outline" class="roomy:min-h-touch" onclick={ondone}>
      {m.org_webhooks_secret_done()}
    </Button>
  </div>
  <p role="alert" class="text-xs text-destructive empty:hidden">
    {failed ? m.org_webhooks_copy_failed() : ''}
  </p>
</div>
