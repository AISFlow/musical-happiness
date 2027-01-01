<!-- The end of a list of the trash: that it is being read, that it could not be, or more of it. -->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { DavTrash, Trash } from '$lib/state/trash.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  let { trash }: { trash: Trash | DavTrash } = $props();
</script>

{#if trash.status === 'loading'}
  <p class="py-2 text-center text-muted-foreground" role="status">{m.app_loading()}</p>
{:else if trash.status === 'failed'}
  <div class="grid justify-items-center gap-2 py-4 text-center">
    <p role="alert">{m.shell_trash_failed()}</p>
    <Button variant="outline" class="roomy:min-h-touch" onclick={() => void trash.retry()}>
      {m.app_retry()}
    </Button>
  </div>
{:else if trash.hasMore}
  <div class="flex justify-center py-2">
    <Button variant="ghost" class="roomy:min-h-touch" onclick={() => void trash.more()}>
      {m.shell_trash_more()}
    </Button>
  </div>
{/if}
