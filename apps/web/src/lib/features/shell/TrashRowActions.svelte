<!--
  The buttons of a row of the trash: "Restore" and, where the trash lets the reader delete
  for good (`canPurge`), the one for that, which is asked about once more in their place.
  One row of a list asks at a time (`confirming`, its identifier).
-->
<script lang="ts">
  import RotateCcwIcon from '@lucide/svelte/icons/rotate-ccw';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { DavTrash, Trash } from '$lib/state/trash.svelte.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    trash: Trash | DavTrash;
    id: string;
    /** What the row is called, for the names of its buttons. */
    name: string;
    canPurge: boolean;
    confirming: string | undefined;
    onRestore: () => void;
  }

  let { trash, id, name, canPurge, confirming = $bindable(), onRestore }: Props = $props();
</script>

{#if confirming === id && canPurge}
  <Button
    variant="destructive"
    size="sm"
    class="roomy:min-h-touch"
    data-confirm-purge
    disabled={trash.purging.includes(id)}
    onclick={() => {
      confirming = undefined;
      void trash.purge(id);
    }}
  >
    {m.shell_trash_purge_confirm()}
  </Button>
  <Button
    variant="ghost"
    size="sm"
    class="roomy:min-h-touch"
    onclick={() => {
      confirming = undefined;
    }}
  >
    {m.shared_cancel()}
  </Button>
{:else}
  <Button
    variant="outline"
    size="sm"
    class="roomy:min-h-touch"
    aria-label={m.shell_trash_restore_named({ title: name })}
    data-restore
    disabled={trash.restoring.includes(id) || trash.purging.includes(id)}
    onclick={onRestore}
  >
    <RotateCcwIcon aria-hidden="true" />
    {m.shell_trash_restore()}
  </Button>
  {#if canPurge}
    <Button
      variant="ghost"
      size="sm"
      class="roomy:min-h-touch"
      aria-label={m.shell_trash_purge_named({ title: name })}
      data-purge
      disabled={trash.purging.includes(id)}
      onclick={() => {
        confirming = id;
      }}
    >
      <Trash2Icon class="size-4" aria-hidden="true" />
    </Button>
  {/if}
{/if}
