<!--
  The buttons of a row of the trash: "Restore" and, where the trash lets the reader delete
  for good (`canPurge`), the one for that, which is asked about once more in their place.
  One row of a list asks at a time (`confirming`, its identifier). The focus, lost with the
  button pressed, goes to "Cancel" as it is asked, and back to the bin once it is cancelled.
-->
<script lang="ts">
  import RotateCcwIcon from '@lucide/svelte/icons/rotate-ccw';
  import Trash2Icon from '@lucide/svelte/icons/trash-2';
  import { tick } from 'svelte';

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

  let bin = $state<HTMLElement | null>(null);
  let cancel = $state<HTMLElement | null>(null);

  async function ask(): Promise<void> {
    confirming = id;
    await tick();
    cancel?.focus();
  }

  async function takeBack(): Promise<void> {
    confirming = undefined;
    await tick();
    bin?.focus();
  }
</script>

{#if confirming === id && canPurge}
  <!-- Named, for what "Cancel" cancels to be said with it as it gets the focus. -->
  <div
    class="flex items-center gap-2"
    role="group"
    aria-label={m.shell_trash_purge_named({ title: name })}
  >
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
      bind:ref={cancel}
      variant="ghost"
      size="sm"
      class="roomy:min-h-touch"
      onclick={() => void takeBack()}
    >
      {m.shared_cancel()}
    </Button>
  </div>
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
      bind:ref={bin}
      variant="ghost"
      size="sm"
      class="roomy:min-h-touch"
      aria-label={m.shell_trash_purge_named({ title: name })}
      data-purge
      disabled={trash.purging.includes(id)}
      onclick={() => void ask()}
    >
      <Trash2Icon class="size-4" aria-hidden="true" />
    </Button>
  {/if}
{/if}
