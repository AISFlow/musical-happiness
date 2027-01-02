<!-- The page while the app starts; where its workspaces could not be read, that, and trying again. -->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';

  /** `onRetry` is there once the start has failed. */
  let { onRetry }: { onRetry?: () => void } = $props();
</script>

<main
  class="grid min-h-[calc(100dvh-var(--safe-top))] place-items-center p-4 pb-[calc(1rem+var(--safe-bottom))]"
>
  <div class="text-center">
    {#if onRetry}
      <p class="text-lg font-medium" role="alert">{m.app_load_failed()}</p>
      <Button class="mt-4 roomy:min-h-touch" onclick={onRetry}>
        {m.app_retry()}
      </Button>
    {:else}
      <p class="text-2xl font-semibold tracking-tight" translate="no">{m.app_name()}</p>
      <p class="mt-2 text-muted-foreground" role="status">{m.app_loading()}</p>
    {/if}
  </div>
</main>
